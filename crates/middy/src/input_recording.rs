//! In-memory capture with the same records used by file archives and replay.
use super::{Core, Input};
use crate::archive::Record;
use crate::live::{DiagnosticKind, Item};
use crate::messages::Message;
use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A capture, including clock/source declarations and any receive diagnostics.
/// Retained records grow with capture size; receive-queue limits do not bound this
/// application-owned memory. Pass the capture to `Output::send` or `file_io::write`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    pub records: Vec<Record>,
}
impl IntoIterator for Recording {
    type Item = io::Result<Record>;
    type IntoIter = std::iter::Map<std::vec::IntoIter<Record>, fn(Record) -> io::Result<Record>>;
    fn into_iter(self) -> Self::IntoIter {
        self.records.into_iter().map(Ok)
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
    /// Output::new().send(Input::new().record(Duration::from_secs(10))?)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn record(mut self, duration: Duration) -> crate::midi::Result<Recording> {
        if self.closed() {
            return Err(crate::midi::Error::Closed);
        }
        if self.callback_mode {
            return Err(super::invalid("recording is unavailable in callback mode").into());
        }
        Instant::now()
            .checked_add(duration)
            .ok_or_else(|| super::invalid("recording duration exceeds clock range"))?;
        let recorder = self.start(
            None::<&Path>,
            &super::RecordingOptions {
                record_limit: 65_536,
                ..Default::default()
            },
        )?;
        let deadline = Instant::now()
            .checked_add(duration)
            .ok_or_else(|| super::invalid("recording duration exceeds clock range"))?;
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
        })
    }
}
pub(super) struct Attachment {
    sources: std::collections::BTreeMap<String, Option<crate::events::PortInfo>>,
    pub recorder: Arc<crate::archive::Recorder>,
    stopping: bool,
    clocks: BTreeSet<String>,
}
impl Core {
    pub(super) fn attach_recording(
        &mut self,
        recorder: Arc<crate::archive::Recorder>,
    ) -> crate::midi::Result<()> {
        if self.closed {
            return Err(crate::midi::Error::Closed);
        }
        if self.recording.is_some() {
            return Err(super::invalid("recording is already active").into());
        }
        let clock = self.clock.as_ref().expect("opened clock");
        self.recording = Some(Attachment {
            sources: std::collections::BTreeMap::from([(
                self.stream.clone().expect("opened stream"),
                None,
            )]),
            recorder: recorder.clone(),
            stopping: false,
            clocks: BTreeSet::from([clock.identity().into()]),
        });
        if recorder.is_memory() {
            let pending: Vec<_> = self
                .pending
                .iter()
                .filter_map(|r| r.as_ref().ok())
                .cloned()
                .collect();
            for item in pending {
                self.record_item(&item);
            }
        }
        Ok(())
    }
    pub(super) fn record_item(&mut self, item: &Item) {
        let Some(attachment) = &mut self.recording else {
            return;
        };
        if attachment.stopping {
            return;
        }
        let (stream, port) = match item {
            Item::Message(message) => (message.stream().unwrap_or_default(), message.port()),
            Item::Diagnostic(diagnostic) => (diagnostic.stream.as_str(), None),
        };
        if !attachment.sources.contains_key(stream) {
            if !attachment.recorder.record(Record::Stream {
                id: stream.into(),
                label: port.map_or("", |p| p.name.as_str()).into(),
                clock_identity: None,
            }) {
                return;
            }
            attachment.sources.insert(stream.into(), None);
        }
        if let Some(port) = port {
            if attachment.sources.get(stream).and_then(|p| p.as_ref()) != Some(port) {
                match crate::archive::port_record(stream, port) {
                    Ok(record) => {
                        attachment.recorder.record(record);
                    }
                    Err(error) => attachment.recorder.fail(error.to_string()),
                }
                attachment.sources.insert(stream.into(), Some(port.clone()));
            }
        }
        let record = match item {
            Item::Message(message) => {
                if let Some(timestamp) = message.timestamp() {
                    if !attachment.clocks.contains(timestamp.clock.identity()) {
                        if !attachment
                            .recorder
                            .record(Record::Clock(timestamp.clock.clone()))
                        {
                            return;
                        }
                        attachment.clocks.insert(timestamp.clock.identity().into());
                    }
                }
                Record::Event(message.clone())
            }
            Item::Diagnostic(diagnostic) => {
                if diagnostic.kind == DiagnosticKind::ClockChange {
                    Record::Discontinuity {
                        stream: diagnostic.stream.clone(),
                        reason: diagnostic.reason.clone(),
                    }
                } else {
                    Record::Gap {
                        stream: diagnostic.stream.clone(),
                        lost: diagnostic.lost,
                        reason: diagnostic.reason.clone(),
                    }
                }
            }
        };
        attachment.recorder.record(record);
    }
    pub(super) fn stop_recording_admission(&mut self) -> Option<Arc<crate::archive::Recorder>> {
        let attachment = self.recording.as_ref()?;
        if attachment.stopping {
            return Some(attachment.recorder.clone());
        }
        // Establish the boundary under the decode lock, including admitted ingress.
        let packets = {
            let mut state = self.queue.state.lock().unwrap_or_else(|p| p.into_inner());
            state.bytes = 0;
            std::mem::take(&mut state.packets)
        };
        for packet in packets {
            self.decode(packet);
        }
        let items = {
            let mut queue = self.all_queue.0.lock().unwrap_or_else(|p| p.into_inner());
            queue.bytes = 0;
            std::mem::take(&mut queue.items)
        };
        for item in items {
            if let crate::transport::all::AllItem::Decoded(item) = item {
                self.accept_item(item);
            }
        }
        let lost = self.dropped_packets().saturating_sub(self.reported_loss);
        if lost != 0 && self.all_diagnostics.is_some() {
            self.recording
                .as_ref()
                .expect("attached recorder")
                .recorder
                .fail("known input loss at recording/close boundary".into());
        } else if lost != 0 {
            let decoder = self.decoder.as_mut().expect("decoded recording");
            let item = decoder.loss(lost, "known input loss at recording/close boundary".into());
            self.expected = self.expected.saturating_add(lost);
            decoder.begin_at(self.expected);
            self.accept_item(item);
            self.reported_loss = self.reported_loss.saturating_add(lost);
        }
        let attachment = self.recording.as_mut().expect("attached recorder");
        if self.all_diagnostics.as_ref().is_some_and(|d| d.pending())
            || self
                .decoder
                .as_ref()
                .is_some_and(crate::live::Decoder::pending)
        {
            attachment
                .recorder
                .fail("recording ended with an unfinished message".into());
        }
        attachment.stopping = true;
        Some(attachment.recorder.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        events,
        live::Decoder,
        messages::{AnyMessage, NoteOn},
        midi,
        transport::Encoding,
    };
    use std::io::Write;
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
        core.decoder = Some(Decoder::new("retry".into(), Encoding::Bytes, 1024).unwrap());
        core.recording = Some(Attachment {
            sources: std::collections::BTreeMap::from([("retry".into(), None)]),
            recorder,
            stopping: false,
            clocks: BTreeSet::from(["retry".into()]),
        });
        let mut input = Input::decoded(core);
        assert!(
            matches!(input.stop(Duration::from_millis(1)), Err(midi::Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut)
        );
        assert!(input.recording_report().is_none());
        assert!(input.close().is_err());
        assert!(input.closed());
        assert!(input.recording_report().is_none());
        gate.0.lock().unwrap().released = true;
        gate.1.notify_all();
        let report = input.stop(Duration::from_secs(1)).unwrap();
        assert!(report.complete);
        assert_eq!(input.recording_report(), Some(report));
        input.close().unwrap();
    }
}
