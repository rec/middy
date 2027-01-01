use crate::live::Item;
use crate::transport::{Backend, Error, Result};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};

pub(super) struct Execution {
    mode: Mode,
}

enum Mode {
    Inline(Box<dyn FnMut(Item) + Send>),
    Worker {
        sender: SyncSender<Item>,
        thread: JoinHandle<()>,
    },
}

const QUEUE_CAPACITY: usize = 4096;

impl Execution {
    pub(super) fn new(
        backend: Backend,
        force_worker: bool,
        mut process: impl FnMut(Item) + Send + 'static,
    ) -> Result<Self> {
        match backend {
            Backend::CoreMidi | Backend::AlsaSeq if !force_worker => {
                return Ok(Self {
                    mode: Mode::Inline(Box::new(process)),
                });
            }
            Backend::CoreMidi | Backend::AlsaSeq | Backend::WinMm => {}
            _ => {
                return Err(Error::Capability(format!(
                    "Benchmark callback routing does not support {backend:?}"
                )));
            }
        }

        let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        let thread = thread::Builder::new()
            .name("middy benchmark routing".into())
            .spawn(move || {
                for item in receiver {
                    process(item);
                }
            })
            .map_err(|error| Error::Worker(format!("Could not start benchmark worker: {error}")))?;
        Ok(Self {
            mode: Mode::Worker { sender, thread },
        })
    }

    pub(super) fn submit(&mut self, item: Item) -> Result<()> {
        match &mut self.mode {
            Mode::Inline(process) => {
                process(item);
                Ok(())
            }
            Mode::Worker { sender, .. } => sender.try_send(item).map_err(|error| match error {
                TrySendError::Full(_) => Error::Busy,
                TrySendError::Disconnected(_) => Error::Closed,
            }),
        }
    }

    pub(super) fn finish(self) -> Result<()> {
        if let Mode::Worker { sender, thread } = self.mode {
            drop(sender);
            thread
                .join()
                .map_err(|_| Error::Worker("Benchmark routing worker panicked".into()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{Diagnostic, DiagnosticKind};

    fn item(packet: u64) -> Item {
        Item::Diagnostic(Diagnostic {
            stream: "benchmark".into(),
            packet,
            kind: DiagnosticKind::Malformed,
            lost: 0,
            reason: "test".into(),
        })
    }

    #[test]
    fn supported_backends_run_on_the_selected_thread() {
        let caller = thread::current().id();
        for (backend, force_worker, inline) in [
            (Backend::CoreMidi, false, true),
            (Backend::CoreMidi, true, false),
            (Backend::AlsaSeq, false, true),
            (Backend::AlsaSeq, true, false),
            (Backend::WinMm, false, false),
            (Backend::WinMm, true, false),
        ] {
            let (sender, receiver) = mpsc::channel();
            let mut execution = Execution::new(backend, force_worker, move |_| {
                sender.send(thread::current().id()).unwrap();
            })
            .unwrap();
            execution.submit(item(0)).unwrap();
            execution.submit(item(1)).unwrap();
            execution.finish().unwrap();
            let first = receiver.recv().unwrap();
            assert_eq!(receiver.recv().unwrap(), first);
            assert_eq!(first == caller, inline, "{backend:?}, force={force_worker}");
        }
    }

    #[test]
    fn unsupported_backends_cannot_be_forced_onto_the_worker() {
        for backend in [
            Backend::AlsaRaw,
            Backend::AlsaRawUmp,
            Backend::AlsaSeqUmp,
            Backend::CoreMidiUmp,
            Backend::WindowsMidiServices,
        ] {
            for force_worker in [false, true] {
                assert!(matches!(
                    Execution::new(backend, force_worker, |_| {}),
                    Err(Error::Capability(_))
                ));
            }
        }
    }

    #[test]
    fn full_queue_rejects_submission_and_finish_drains_accepted_items_in_order() {
        let (started, entered) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let (processed, received) = mpsc::channel();
        let mut execution = Execution::new(Backend::WinMm, false, move |item| {
            if item == self::item(0) {
                started.send(()).unwrap();
                released.recv().unwrap();
            }
            processed.send(item).unwrap();
        })
        .unwrap();
        execution.submit(item(0)).unwrap();
        entered.recv().unwrap();
        for packet in 1..=QUEUE_CAPACITY as u64 {
            execution.submit(item(packet)).unwrap();
        }
        let overflow = execution.submit(item(QUEUE_CAPACITY as u64 + 1));
        release.send(()).unwrap();
        assert_eq!(overflow, Err(Error::Busy));
        execution.finish().unwrap();
        assert!(received
            .into_iter()
            .eq((0..=QUEUE_CAPACITY as u64).map(item)));
    }

    #[test]
    fn finish_reports_a_panicked_worker() {
        let mut execution =
            Execution::new(Backend::WinMm, false, |_| panic!("benchmark test panic")).unwrap();
        execution.submit(item(0)).unwrap();
        assert_eq!(
            execution.finish(),
            Err(Error::Worker("Benchmark routing worker panicked".into()))
        );
    }
}
