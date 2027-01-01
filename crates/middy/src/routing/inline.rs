//! A single forwarding session owns the callback only until its first
//! unsupported item. The ordinary driver then owns the rest of the stream.
use super::{events, InlineSend, Router, ROUTING_POLL};
use crate::{drivers::Receiver, messages::AnyMessage, midi};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

pub(super) fn enabled() -> bool {
    #[cfg(all(feature = "routing-trace", target_os = "macos"))]
    if crate::routing_trace::tracing() {
        return false;
    }
    std::env::var_os("MIDDY_DISABLE_INLINE_FORWARD").as_deref() != Some(std::ffi::OsStr::new("1"))
}

#[derive(Default)]
#[doc(hidden)]
pub struct InlineInbox {
    state: Mutex<Slot>,
    changed: Condvar,
}

#[derive(Default)]
struct Slot {
    closed: bool,
    session: Option<Session>,
    release: Option<Box<dyn FnOnce() + Send>>,
}

struct Session {
    router: Router,
    send: InlineSend,
    cancel: events::Cancellation,
    deadline: Option<Instant>,
    submitted_error: Option<midi::Error>,
}

impl InlineInbox {
    #[doc(hidden)]
    pub fn active(&self) -> bool {
        let slot = self.state.lock().unwrap_or_else(|e| e.into_inner());
        !slot.closed && slot.session.is_some()
    }

    pub(crate) fn on_exit(&self, release: impl FnOnce() + Send + 'static) {
        self.state.lock().unwrap().release = Some(Box::new(release));
    }

    pub(crate) fn stop(&self) {
        let mut slot = self.state.lock().unwrap_or_else(|e| e.into_inner());
        slot.closed = true;
        self.changed.notify_one();
    }

    // Called after the complete packet has passed ordinary admission checks.
    // False leaves this item and the unread tail in their original queue.
    pub(crate) fn offer(&self, item: &events::InputItem) -> bool {
        let mut slot = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if slot.closed {
            return false;
        }
        let (consumed, keep) = slot
            .session
            .as_mut()
            .map_or((false, false), |s| s.offer(item));
        if !keep {
            slot.closed = true;
            self.changed.notify_one();
        }
        consumed
    }
}

impl Session {
    fn offer(&mut self, item: &events::InputItem) -> (bool, bool) {
        if self.cancel.cancelled() || self.deadline.is_some_and(|d| Instant::now() >= d) {
            return (false, false);
        }
        let events::InputItem::Message(payload) = item else {
            return (false, false);
        };
        if !matches!(payload.as_ref(), events::Payload::Message(m) if !matches!(m, AnyMessage::SysEx(_)))
        {
            return (false, false);
        }
        if self.router.feed(item).is_err() {
            return (true, false);
        }
        let Some(next) = self.router.peek() else {
            return (true, true);
        };
        let id = next.id;
        match (self.send)(next) {
            // The delivery stays at the head. Only the ordinary driver may
            // submit it now. An error instead consumes the driver's send slot.
            None => (true, false),
            Some(Err(error)) => {
                self.submitted_error = Some(error);
                (true, false)
            }
            Some(Ok(())) => {
                self.router.confirm(id).expect("single forwarding consumer");
                self.router.report.inline_count += 1;
                let stats = &mut self.router.report.batch_stats;
                stats.0 += 1;
                stats.1 = 1;
                stats.2 = 1;
                (true, true)
            }
        }
    }
}

// Neither the inbox nor the native callback may retain an output after
// forward_to returns, even if a monitor check unwinds.
struct Lease<'a>(&'a InlineInbox);
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut slot = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        slot.closed = true;
        slot.session.take();
        if let Some(release) = slot.release.take() {
            release();
        }
    }
}

pub(super) fn prefix(
    router: &mut Router,
    receiver: &impl Receiver,
    send: Option<InlineSend>,
    duration: Option<Duration>,
    cancel: &events::Cancellation,
) -> midi::Result<Option<midi::Error>> {
    let Some(send) = send else {
        return Ok(None);
    };
    if router.routes.len() != 1
        || router.peek().is_some()
        || receiver.follows_ports()
        || !super::routing_ready(router, receiver, cancel)?
    {
        return Ok(None);
    }
    let Some(inbox) = receiver.inline_inbox() else {
        return Ok(None);
    };
    let _lease = Lease(inbox);
    let deadline = duration.and_then(|d| Instant::now().checked_add(d));
    let mut slot = inbox.state.lock().unwrap();
    if slot.closed {
        return Ok(None);
    }
    slot.session = Some(Session {
        router: router.clone(),
        send,
        cancel: cancel.clone(),
        deadline,
        submitted_error: None,
    });
    let mut health = Ok(());
    while !slot.closed && !cancel.cancelled() {
        let wait = deadline.map_or(ROUTING_POLL, |d| {
            d.saturating_duration_since(Instant::now())
                .min(ROUTING_POLL)
        });
        if wait.is_zero() {
            break;
        }
        slot = inbox
            .changed
            .wait_timeout(slot, wait)
            .unwrap_or_else(|e| e.into_inner())
            .0;
        if !slot.closed {
            drop(slot);
            health = receiver.check();
            slot = inbox.state.lock().unwrap_or_else(|e| e.into_inner());
            if health.is_err() {
                break;
            }
        }
    }
    let session = slot.session.take().expect("active forwarding session");
    *router = session.router;
    if session.submitted_error.is_none() {
        if let Err(error) = health {
            if !crate::drivers::input_loss(&error) {
                return Err(error);
            }
            router.stop(&error.to_string());
        }
    }
    Ok(session.submitted_error)
}
