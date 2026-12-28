//! In-memory capture with the same records used by file archives and replay.
use super::{checked_deadline, AllQueue, Core, Input, Queue};
use crate::archive::RecordingSources;
use crate::archive::{Record, RecordingReport};
use crate::live::Item;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = midi_doc!(Recording)]
pub struct Recording {
    #[doc = midi_doc!(Recording.records)]
    pub records: Vec<Record>,
    #[doc = midi_doc!(report)]
    pub report: RecordingReport,
}
impl IntoIterator for Recording {
    type Item = io::Result<Record>;
    type IntoIter = std::iter::Chain<
        std::iter::Map<std::vec::IntoIter<Record>, fn(Record) -> Self::Item>,
        std::option::IntoIter<Self::Item>,
    >;
    fn into_iter(self) -> Self::IntoIter {
        let failure = (!self.report.complete).then(|| {
            let reason = self
                .report
                .failure
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown reason");
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("incomplete capture: {reason}"),
            ))
        });
        self.records
            .into_iter()
            .map(Ok as fn(Record) -> _)
            .chain(failure)
    }
}
impl Input {
    #[doc = midi_doc!(Input.record)]
    pub fn record(mut self, duration: Duration) -> crate::midi::Result<Recording> {
        if self.callback_mode {
            return Err(super::invalid("recording is unavailable in callback mode").into());
        }
        checked_deadline(duration, "recording duration")?;
        let recorder = self.attach_recorder(
            None,
            &super::RecordingOptions {
                record_limit: 65_536,
                ..Default::default()
            },
        )?;
        let deadline = checked_deadline(duration, "recording duration")?;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match self.receive(Some(remaining), None) {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(error) => {
                    recorder.fail(error.to_string());
                    break;
                }
            }
        }
        if let Err(error) = self.close() {
            recorder.fail(error.to_string());
        }
        Ok(Recording {
            records: recorder.take_records().expect("stopped memory recording"),
            report: self
                .recording_report()
                .expect("stopped memory recording report"),
        })
    }
}
#[derive(Clone)]
pub(super) struct Attachment {
    sources: Arc<Mutex<RecordingSources>>,
    pub recorder: Arc<crate::archive::Recorder>,
    pub session: Arc<Session>,
}
impl Attachment {
    pub(super) fn record(&self, item: &Item) {
        if !self.session.sealed() {
            self.sources
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .record(&self.recorder, item);
        }
    }

    pub(super) fn fail(&self, reason: String) {
        if !self.session.sealed() {
            self.recorder.fail(reason);
        }
    }
}

pub(super) enum Boundary {
    Waiting,
    Ready { remaining: usize, lost: u64 },
}

enum Endpoint {
    Single(Arc<Queue>, Option<crate::transport::InputDiagnostics>),
    All(
        Weak<(Mutex<AllQueue>, Condvar)>,
        crate::transport::all::AllDiagnostics,
    ),
}

pub(super) struct Session {
    endpoint: Endpoint,
    recorder: Arc<crate::archive::Recorder>,
    started: AtomicBool,
    sealed: Mutex<bool>,
    changed: Condvar,
    report: OnceLock<RecordingReport>,
}

impl Session {
    pub(super) fn report(&self) -> Option<&RecordingReport> {
        self.report.get()
    }

    pub(super) fn sealed(&self) -> bool {
        *self.sealed.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn seal(&self) {
        *self.sealed.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.changed.notify_all();
    }

    pub(super) fn request_cutoff(&self) {
        if self.sealed() || self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        match &self.endpoint {
            Endpoint::Single(queue, diagnostics) => {
                queue.state.lock().unwrap_or_else(|p| p.into_inner()).cutoff =
                    Some(Boundary::Waiting);
                let queue = Arc::clone(queue);
                let complete = move |lost: u64| {
                    let mut state = queue.state.lock().unwrap_or_else(|p| p.into_inner());
                    if !state.closed {
                        state.cutoff = Some(Boundary::Ready {
                            remaining: state.packets.len(),
                            lost: lost.saturating_add(state.lost),
                        });
                        queue.changed.notify_all();
                    }
                };
                if let Some(diagnostics) = diagnostics {
                    diagnostics.recording_cutoff(complete);
                } else {
                    complete(0);
                }
            }
            Endpoint::All(queue, diagnostics) => {
                let queue = queue.clone();
                let failure = diagnostics.worker_failure();
                diagnostics.recording_cutoff(move |lost, pending| {
                    let Some(queue) = queue.upgrade() else {
                        return;
                    };
                    let mut state = queue.0.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(attachment) = state.recording.take() {
                        if let Some(error) = &state.failure {
                            attachment.fail(error.to_string());
                        }
                        if lost > state.reported_loss {
                            attachment.fail("known input loss at recording/close boundary".into());
                        }
                        if let Some(error) = failure {
                            attachment.fail(error.to_string());
                        }
                        if pending {
                            attachment.fail("recording ended with an unfinished message".into());
                        }
                        attachment.session.seal();
                    }
                });
            }
        }
    }

    pub(super) fn finish(&self, deadline: Instant) -> io::Result<RecordingReport> {
        if let Some(report) = self.report() {
            return Ok(report.clone());
        }
        let mut sealed = self.sealed.lock().unwrap_or_else(|p| p.into_inner());
        while !*sealed {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out draining recording input",
                ));
            };
            sealed = self
                .changed
                .wait_timeout(sealed, remaining)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        drop(sealed);
        let report = self.recorder.stop_until(deadline)?;
        self.report.get_or_init(|| report.clone());
        Ok(report)
    }
}
impl Core {
    pub(super) fn attach_recording<'a>(
        &mut self,
        recorder: Arc<crate::archive::Recorder>,
        delivery: impl IntoIterator<Item = &'a Item>,
        delivery_failure: Option<&crate::midi::Error>,
    ) -> crate::midi::Result<Arc<Session>> {
        if self.closed {
            return Err(crate::midi::Error::Closed);
        }
        if self.active_recording() {
            return Err(super::invalid("recording is already active").into());
        }
        let clock = self.clock.as_ref().expect("opened clock");
        let endpoint = self.all_diagnostics.as_ref().map_or_else(
            || {
                Endpoint::Single(
                    Arc::clone(&self.queue),
                    self.connection
                        .as_ref()
                        .map(crate::transport::InputConnection::diagnostics),
                )
            },
            |diagnostics| Endpoint::All(Arc::downgrade(&self.all_queue), diagnostics.clone()),
        );
        let session = Arc::new(Session {
            endpoint,
            recorder: Arc::clone(&recorder),
            started: AtomicBool::new(false),
            sealed: Mutex::new(false),
            changed: Condvar::new(),
            report: OnceLock::new(),
        });
        let attachment = Attachment {
            sources: Arc::new(Mutex::new(RecordingSources::new(
                self.stream.clone().expect("opened stream"),
                clock.identity(),
            ))),
            recorder: recorder.clone(),
            session: Arc::clone(&session),
        };
        if recorder.is_memory() {
            for item in delivery {
                attachment.record(item);
            }
            if let Some(error) = delivery_failure {
                recorder.fail(error.to_string());
            } else {
                for item in self.pending.iter().filter_map(|r| r.as_ref().ok()) {
                    attachment.record(item);
                }
                if self.event_overflow {
                    recorder.fail(super::event_overflow().to_string());
                }
            }
        }
        if self.all_diagnostics.is_some() {
            let mut queue = self.all_queue.0.lock().unwrap_or_else(|p| p.into_inner());
            if recorder.is_memory() {
                for item in &queue.items {
                    if let crate::transport::all::AllItem::Decoded(item) = item {
                        attachment.record(item);
                    }
                }
                if queue.receive_overflow {
                    recorder.fail(super::event_overflow().to_string());
                }
            }
            if let Some(error) = &queue.failure {
                recorder.fail(error.to_string());
            }
            queue.recording = Some(attachment.clone());
        }
        if let Some(error) = self.worker_failure() {
            recorder.fail(error.to_string());
        }
        self.recording = Some(attachment);
        Ok(session)
    }

    pub(super) fn active_recording(&self) -> bool {
        self.recording
            .as_ref()
            .is_some_and(|a| a.session.report().is_none())
    }

    pub(super) fn release_completed_recording(&mut self) {
        if !self.active_recording() {
            self.recording = None;
        }
    }
    pub(super) fn record_item(&mut self, item: &Item) {
        if let Some(attachment) = &self.recording {
            attachment.record(item);
        }
    }
    pub(super) fn finish_boundary(&mut self, lost: u64) {
        let lost = lost.saturating_sub(self.reported_loss);
        if lost != 0 {
            let decoder = self.decoder.as_mut().expect("decoded recording");
            let item = decoder
                .skip_lost_packets(lost, "known input loss at recording/close boundary".into());
            self.expected = self.expected.saturating_add(lost);
            self.accept_item(item);
            self.reported_loss = self.reported_loss.saturating_add(lost);
        }
        let attachment = self.recording.as_ref().expect("attached recorder");
        if self
            .decoder
            .as_ref()
            .is_some_and(crate::live::Decoder::pending)
        {
            attachment.fail("recording ended with an unfinished message".into());
        }
        if let Some(error) = self.worker_failure() {
            attachment.fail(error.to_string());
        }
        attachment.session.seal();
    }

    pub(super) fn seal_closed_recording(&self) {
        if let Some(attachment) = &self.recording {
            attachment.session.seal();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        events,
        live::Decoder,
        messages::{AnyMessage, Message, NoteOn},
        midi,
        transport::Encoding,
    };
    use std::io::{self, Write};
    use std::sync::{mpsc, Condvar, Mutex};

    #[test]
    fn stopping_recorder_survives_timeout_and_close_until_final_report_is_available() {
        struct Gate {
            active: bool,
            released: bool,
        }
        struct Writer {
            gate: Arc<(Mutex<Gate>, Condvar)>,
            entered: mpsc::SyncSender<()>,
        }
        impl Write for Writer {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                let (lock, changed) = &*self.gate;
                let mut gate = lock.lock().unwrap();
                if gate.active && !gate.released {
                    let _ = self.entered.try_send(());
                    while !gate.released {
                        gate = changed.wait(gate).unwrap();
                    }
                }
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let clock =
            events::Clock::new("retry".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
        let gate = Arc::new((
            Mutex::new(Gate {
                active: false,
                released: false,
            }),
            Condvar::new(),
        ));
        let (entered, waiting) = mpsc::sync_channel(1);
        let recorder = Arc::new(
            crate::archive::Recorder::new(
                Writer {
                    gate: gate.clone(),
                    entered,
                },
                vec![
                    Record::Clock(clock.clone()),
                    Record::Stream {
                        id: "retry".into(),
                        label: String::new(),
                        clock_identity: Some(clock.identity().into()),
                    },
                ],
                1024,
                128,
                8192,
                false,
                false,
            )
            .unwrap(),
        );
        gate.0.lock().unwrap().active = true;
        let message = events::Payload::Message(AnyMessage::NoteOn(
            NoteOn::new(60).unwrap().with_channel(1).unwrap(),
        ))
        .with_stream("retry")
        .unwrap();
        assert!(recorder.record(Record::Event(Box::new(message))));
        waiting.recv_timeout(Duration::from_secs(1)).unwrap();
        let mut core = Core::new();
        core.stream = Some("retry".into());
        core.clock = Some(clock);
        core.decoder = Some(Decoder::new("retry".into(), Encoding::Midi1Bytes, 1024).unwrap());
        core.attach_recording(recorder, [], None).unwrap();
        let mut input = Input::decoded(core);
        assert!(
            matches!(input.stop_recording(Duration::from_millis(1)), Err(midi::Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut)
        );
        assert!(input.recording_report().is_none());
        assert!(input.close().is_err());
        assert!(input.closed());
        assert!(input.recording_report().is_none());
        gate.0.lock().unwrap().released = true;
        gate.1.notify_all();
        let report = input.stop_recording(Duration::from_secs(1)).unwrap();
        assert!(report.complete);
        assert_eq!(input.recording_report(), Some(report));
        input.close().unwrap();
    }
}
