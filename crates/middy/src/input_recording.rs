//! In-memory capture with the same records used by file archives and replay.
use super::{checked_deadline, Core, Input};
use crate::archive::RecordingSources;
use crate::archive::{Record, RecordingReport};
use crate::live::Item;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A capture, including clock/source declarations and any receive diagnostics.
/// `Input::record` accepts up to 65,536 records and 8 MiB including declarations.
/// Iteration yields the retained records, then returns an error if the capture
/// is incomplete. Use `records` to access the retained prefix directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    pub records: Vec<Record>,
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
    /// Record for elapsed time, closing input and preserving diagnostics in the
    /// result. Setup errors return Err; receive failures become discontinuities.
    /// The duration starts after opening. Closing drains already accepted packets.
    ///
    /// ```no_run
    /// use middy::midi::{Input, Output};
    /// use std::time::Duration;
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let mut input = Input::new();
    /// let ports = input.ports()?;
    /// let [port] = ports.as_slice() else { return Err("select one input".into()) };
    /// Output::new().send(input.connect(port)?.record(Duration::from_secs(10))?)?;
    /// # Ok(())
    /// # }
    /// ```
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
    stopping: bool,
}
impl Attachment {
    pub(super) fn record(&self, item: &Item) {
        if !self.stopping {
            self.sources
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .record(&self.recorder, item);
        }
    }
}
impl Core {
    pub(super) fn attach_recording<'a>(
        &mut self,
        recorder: Arc<crate::archive::Recorder>,
        delivery: impl IntoIterator<Item = &'a Item>,
        delivery_failure: Option<&crate::midi::Error>,
    ) -> crate::midi::Result<()> {
        if self.closed {
            return Err(crate::midi::Error::Closed);
        }
        if self.recording.is_some() {
            return Err(super::invalid("recording is already active").into());
        }
        let clock = self.clock.as_ref().expect("opened clock");
        let attachment = Attachment {
            sources: Arc::new(Mutex::new(RecordingSources::new(
                self.stream.clone().expect("opened stream"),
                clock.identity(),
            ))),
            recorder: recorder.clone(),
            stopping: false,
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
        Ok(())
    }
    pub(super) fn record_item(&mut self, item: &Item) {
        if let Some(attachment) = &self.recording {
            attachment.record(item);
        }
    }
    pub(super) fn stop_recording_admission(&mut self) -> Option<Arc<crate::archive::Recorder>> {
        let attachment = self.recording.as_ref()?;
        if attachment.stopping {
            return Some(attachment.recorder.clone());
        }
        let recorder = attachment.recorder.clone();
        // Establish the boundary under the decode lock, including admitted ingress.
        let packets = {
            let mut state = self.queue.state.lock().unwrap_or_else(|p| p.into_inner());
            state.bytes = 0;
            std::mem::take(&mut state.packets)
        };
        for packet in packets {
            self.decode(packet);
        }
        let reported_loss = if self.all_diagnostics.is_some() {
            let mut state = self.all_queue.0.lock().unwrap_or_else(|p| p.into_inner());
            state.recording = None;
            if let Some(error) = &state.failure {
                recorder.fail(error.to_string());
            }
            state.reported_loss
        } else {
            self.reported_loss
        };
        let lost = self.dropped_packets().saturating_sub(reported_loss);
        if lost != 0 && self.all_diagnostics.is_some() {
            recorder.fail("known input loss at recording/close boundary".into());
        } else if lost != 0 {
            let decoder = self.decoder.as_mut().expect("decoded recording");
            let item = decoder
                .skip_lost_packets(lost, "known input loss at recording/close boundary".into());
            self.expected = self.expected.saturating_add(lost);
            self.accept_item(item);
            self.reported_loss = self.reported_loss.saturating_add(lost);
        }
        if let Some(error) = self.worker_failure() {
            recorder.fail(error.to_string());
        }
        let attachment = self.recording.as_mut().expect("attached recorder");
        if self.all_diagnostics.as_ref().is_some_and(|d| d.pending())
            || self
                .decoder
                .as_ref()
                .is_some_and(crate::live::Decoder::pending)
        {
            recorder.fail("recording ended with an unfinished message".into());
        }
        attachment.stopping = true;
        Some(recorder)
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
        core.recording = Some(Attachment {
            sources: Arc::new(Mutex::new(RecordingSources::new("retry".into(), "retry"))),
            recorder,
            stopping: false,
        });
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
