use std::cell::Cell;
use std::mem;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, ThreadId};
use std::time::Duration;

use super::{Error, Result};

type Operation<T> = Box<dyn FnOnce(&mut T) + Send>;
type ShortOperation<T> = fn(&mut T, &[u8]) -> Result<()>;

enum Command<T> {
    General(Operation<T>),
    Short {
        bytes: [u8; 3],
        len: usize,
        operation: ShortOperation<T>,
        reply: ShortReplySender,
    },
}

pub(super) struct Worker<T> {
    sender: SyncSender<Command<T>>,
    owner: ThreadId,
    short_reply: Arc<ReplySlot>,
}

impl<T: 'static> Worker<T> {
    pub fn spawn(
        make: impl FnOnce() -> T + Send + 'static,
        initialize: impl FnOnce(&mut T) -> Result<()> + Send + 'static,
    ) -> Result<Self> {
        Self::spawn_counted(make, initialize, true)
    }
    pub fn spawn_subprocess(
        make: impl FnOnce() -> T + Send + 'static,
        initialize: impl FnOnce(&mut T) -> Result<()> + Send + 'static,
    ) -> Result<Self> {
        Self::spawn_counted(make, initialize, false)
    }
    fn spawn_counted(
        make: impl FnOnce() -> T + Send + 'static,
        initialize: impl FnOnce(&mut T) -> Result<()> + Send + 'static,
        counted: bool,
    ) -> Result<Self> {
        if IN_CALLBACK.get() {
            return Err(Error::CallbackThread);
        }
        if counted && CLIENTS.fetch_add(1, Ordering::AcqRel) >= CLIENT_LIMIT {
            CLIENTS.fetch_sub(1, Ordering::AcqRel);
            return Err(Error::Resource(
                "native client capacity exhausted (32)".into(),
            ));
        }
        let permit = Permit(counted);
        let (sender, receiver) = mpsc::sync_channel::<Command<T>>(1);
        let (ready, startup) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("middy native client".into())
            .spawn(move || {
                let _permit = permit;
                // T need not be Send: construction, use and destruction stay here.
                let mut state = make();
                let result = initialize(&mut state);
                let initialized = result.is_ok();
                let _ = ready.send(result);
                if initialized {
                    while let Ok(command) = receiver.recv() {
                        match command {
                            Command::General(operation) => operation(&mut state),
                            Command::Short {
                                bytes,
                                len,
                                operation,
                                reply,
                            } => reply.send(operation(&mut state, &bytes[..len])),
                        }
                    }
                }
            })
            .map_err(|error| Error::Worker(error.to_string()))?;
        let owner = thread.thread().id();
        // Dropping the JoinHandle detaches. Dropping a client must not join a
        // native driver call that may never return. The last sender closes the
        // queue; native state is then destroyed on its owning thread.
        drop(thread);
        startup.recv().map_err(|_| Error::Closed)??;
        Ok(Self {
            sender,
            owner,
            short_reply: Arc::new(ReplySlot::default()),
        })
    }

    pub fn call<R: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut T) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        self.submit(operation)?.recv().map_err(|_| Error::Closed)?
    }

    pub fn submit<R: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut T) -> Result<R> + Send + 'static,
    ) -> Result<mpsc::Receiver<Result<R>>> {
        self.check_caller()?;
        let (reply, result) = mpsc::sync_channel(1);
        let command = Box::new(move |state: &mut T| {
            let _ = reply.send(operation(state));
        });
        self.enqueue(Command::General(command))?;
        Ok(result)
    }

    pub fn submit_short(&self, bytes: &[u8], operation: ShortOperation<T>) -> Result<SendReply> {
        self.check_caller()?;
        let len = bytes.len();
        let mut inline = [0; 3];
        inline[..len].copy_from_slice(bytes);
        let (reply, receiver) = if self.short_reply.claim() {
            (
                ShortReplySender::Cached(CachedReplySender(Some(Arc::clone(&self.short_reply)))),
                ShortReplyReceiver::Cached(CachedReply(
                    Arc::clone(&self.short_reply),
                    Cell::new(false),
                )),
            )
        } else {
            // A concurrent sender can still queue behind an active send.
            let (sender, receiver) = mpsc::sync_channel(1);
            (
                ShortReplySender::Channel(sender),
                ShortReplyReceiver::Channel(receiver),
            )
        };
        self.enqueue(Command::Short {
            bytes: inline,
            len,
            operation,
            reply,
        })?;
        Ok(SendReply(receiver))
    }

    pub(super) fn check_caller(&self) -> Result<()> {
        if IN_CALLBACK.get() || thread::current().id() == self.owner {
            Err(Error::CallbackThread)
        } else {
            Ok(())
        }
    }

    fn enqueue(&self, command: Command<T>) -> Result<()> {
        self.sender.try_send(command).map_err(|error| match error {
            TrySendError::Full(_) => Error::Busy,
            TrySendError::Disconnected(_) => Error::Closed,
        })
    }
}

/// A pending send on the native owner thread.
pub struct SendReply(ShortReplyReceiver);

impl SendReply {
    pub(super) fn channel(reply: mpsc::Receiver<Result<()>>) -> Self {
        Self(ShortReplyReceiver::Channel(reply))
    }

    /// Wait for backend acceptance or the driver error.
    pub fn recv(self) -> Result<()> {
        match self.0 {
            ShortReplyReceiver::Cached(reply) => reply.wait(None).expect("no timeout"),
            ShortReplyReceiver::Channel(reply) => reply.recv().unwrap_or(Err(Error::Closed)),
        }
    }

    /// Wait up to `timeout`. A timeout leaves the reply available for `recv`.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Result<()>> {
        match &self.0 {
            ShortReplyReceiver::Cached(reply) => reply.wait(Some(timeout)),
            ShortReplyReceiver::Channel(reply) => match reply.recv_timeout(timeout) {
                Ok(result) => Some(result),
                Err(RecvTimeoutError::Disconnected) => Some(Err(Error::Closed)),
                Err(RecvTimeoutError::Timeout) => None,
            },
        }
    }
}

enum ShortReplyReceiver {
    Cached(CachedReply),
    Channel(mpsc::Receiver<Result<()>>),
}

enum ShortReplySender {
    Cached(CachedReplySender),
    Channel(SyncSender<Result<()>>),
}

impl ShortReplySender {
    fn send(self, result: Result<()>) {
        match self {
            Self::Cached(mut sender) => sender.0.take().unwrap().publish(result),
            Self::Channel(sender) => {
                let _ = sender.send(result);
            }
        }
    }
}

struct CachedReplySender(Option<Arc<ReplySlot>>);

impl Drop for CachedReplySender {
    fn drop(&mut self) {
        if let Some(slot) = self.0.take() {
            slot.publish(Err(Error::Closed));
        }
    }
}

struct CachedReply(Arc<ReplySlot>, Cell<bool>);

impl CachedReply {
    fn wait(&self, timeout: Option<Duration>) -> Option<Result<()>> {
        if self.1.get() {
            return Some(Err(Error::Closed));
        }
        let value = self.0.wait(timeout)?;
        self.1.set(true);
        Some(value)
    }
}

impl Drop for CachedReply {
    fn drop(&mut self) {
        if self.1.get() {
            return;
        }
        let mut state = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
        *state = if matches!(*state, ReplyState::Pending) {
            ReplyState::Abandoned
        } else {
            ReplyState::Idle
        };
    }
}

#[derive(Default)]
enum ReplyState {
    #[default]
    Idle,
    Pending,
    Ready(Result<()>),
    Abandoned,
}

#[derive(Default)]
struct ReplySlot {
    state: Mutex<ReplyState>,
    ready: Condvar,
}

impl ReplySlot {
    fn claim(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if matches!(*state, ReplyState::Idle) {
            *state = ReplyState::Pending;
            true
        } else {
            false
        }
    }

    fn publish(&self, result: Result<()>) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if matches!(*state, ReplyState::Abandoned) {
            *state = ReplyState::Idle;
        } else {
            *state = ReplyState::Ready(result);
            drop(state);
            self.ready.notify_one();
        }
    }

    fn wait(&self, timeout: Option<Duration>) -> Option<Result<()>> {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let pending = |state: &mut ReplyState| matches!(state, ReplyState::Pending);
        let mut state = if let Some(timeout) = timeout {
            self.ready
                .wait_timeout_while(state, timeout, pending)
                .unwrap_or_else(|p| p.into_inner())
                .0
        } else {
            self.ready
                .wait_while(state, pending)
                .unwrap_or_else(|p| p.into_inner())
        };
        if matches!(*state, ReplyState::Pending) {
            return None;
        }
        let ReplyState::Ready(result) = mem::take(&mut *state) else {
            unreachable!("reply slot is exclusively owned by the sender and receiver");
        };
        Some(result)
    }
}

pub(crate) fn ensure_control_thread() -> Result<()> {
    if IN_CALLBACK.get() {
        Err(Error::CallbackThread)
    } else {
        Ok(())
    }
}
pub(crate) struct CallbackScope(bool);

impl CallbackScope {
    pub fn enter() -> Self {
        Self(IN_CALLBACK.replace(true))
    }
}

impl Drop for CallbackScope {
    fn drop(&mut self) {
        IN_CALLBACK.set(self.0);
    }
}

struct Permit(bool);

impl Drop for Permit {
    fn drop(&mut self) {
        if self.0 {
            CLIENTS.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

thread_local! {
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
}

static CLIENTS: AtomicUsize = AtomicUsize::new(0);
const CLIENT_LIMIT: usize = 32;

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use std::time::Duration;

    struct Local {
        _not_send: Rc<()>,
        owner: ThreadId,
        destroyed: mpsc::Sender<ThreadId>,
    }

    impl Drop for Local {
        fn drop(&mut self) {
            let _ = self.destroyed.send(thread::current().id());
        }
    }

    #[test]
    fn non_send_resources_are_created_used_and_destroyed_on_the_owner() {
        let (destroyed, dropped) = mpsc::channel();
        let worker = Worker::spawn(
            move || Local {
                _not_send: Rc::new(()),
                owner: thread::current().id(),
                destroyed,
            },
            |_| Ok(()),
        )
        .unwrap();
        let owner = worker
            .call(|local| {
                assert_eq!(local.owner, thread::current().id());
                Ok(local.owner)
            })
            .unwrap();
        assert_ne!(owner, thread::current().id());
        drop(worker);
        assert_eq!(dropped.recv_timeout(Duration::from_secs(2)).unwrap(), owner);
    }

    #[test]
    fn callback_control_operations_are_rejected_before_queueing() {
        let worker = Worker::spawn(|| (), |_| Ok(())).unwrap();
        let scope = CallbackScope::enter();
        assert_eq!(worker.call(|_| Ok(())), Err(Error::CallbackThread));
        assert_eq!(
            worker.submit_short(&[0xf8], |_, _| Ok(())).err(),
            Some(Error::CallbackThread)
        );
        drop(scope);
        worker.call(|_| Ok(())).unwrap();
    }

    #[test]
    fn short_sends_preserve_queue_capacity_after_a_reply_is_abandoned() {
        let (entered, running) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let worker = Worker::spawn(move || (entered, blocked, Vec::new()), |_| Ok(())).unwrap();
        let first = worker
            .submit_short(&[0xf8], |(entered, blocked, packets), bytes| {
                entered.send(()).unwrap();
                blocked.recv().unwrap();
                packets.push(bytes.to_vec());
                Ok(())
            })
            .unwrap();
        running.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first.recv_timeout(Duration::ZERO), None);
        drop(first);

        let second = worker
            .submit_short(&[0xb0, 7, 100], |(_, _, packets), bytes| {
                packets.push(bytes.to_vec());
                Err(Error::Native("test driver error".into()))
            })
            .unwrap();
        assert_eq!(
            worker.submit_short(&[0xf8], |_, _| Ok(())).err(),
            Some(Error::Busy)
        );
        release.send(()).unwrap();
        assert_eq!(
            second.recv(),
            Err(Error::Native("test driver error".into()))
        );

        let third = worker
            .submit_short(&[0xc0, 1], |(_, _, packets), bytes| {
                packets.push(bytes.to_vec());
                Ok(())
            })
            .unwrap();
        assert!(matches!(&third.0, ShortReplyReceiver::Cached(_)));
        assert_eq!(third.recv_timeout(Duration::from_secs(2)), Some(Ok(())));
        assert_eq!(third.recv(), Err(Error::Closed));
        assert_eq!(
            worker
                .call(|(_, _, packets)| Ok(mem::take(packets)))
                .unwrap(),
            [vec![0xf8], vec![0xb0, 7, 100], vec![0xc0, 1]]
        );
    }

    #[test]
    fn short_reply_closes_if_the_owner_panics() {
        let worker = Worker::spawn(|| (), |_| Ok(())).unwrap();
        let reply = worker
            .submit_short(&[0xf8], |_, _| panic!("test worker panic"))
            .unwrap();
        assert_eq!(
            reply.recv_timeout(Duration::from_secs(2)),
            Some(Err(Error::Closed))
        );
        assert_eq!(worker.call(|_| Ok(())), Err(Error::Closed));
    }

    #[test]
    fn native_initialization_failure_is_reported_and_destroys_on_owner() {
        let (destroyed, dropped) = mpsc::channel();
        let result = Worker::spawn(
            move || Local {
                _not_send: Rc::new(()),
                owner: thread::current().id(),
                destroyed,
            },
            |_| Err(Error::Capability("test initialization failed".into())),
        );
        assert!(matches!(
            result,
            Err(Error::Capability(message)) if message == "test initialization failed"
        ));
        assert_ne!(
            dropped.recv_timeout(Duration::from_secs(2)).unwrap(),
            thread::current().id()
        );
    }
}
