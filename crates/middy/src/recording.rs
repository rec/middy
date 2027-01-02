//! Bounded asynchronous archive recording. Native callbacks only admit owned records.
use crate::live::{DiagnosticKind, Item};
use crate::messages::Message;
use crate::{
    archive::{self, Record},
    files::invalid,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex, TryLockError};
use std::thread;
use std::time::{Duration, Instant};
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = archive_doc!(RecordingReport)]
pub struct RecordingReport {
    #[doc = archive_doc!(RecordingReport.complete)]
    pub complete: bool,
    #[doc = archive_doc!(RecordingReport.records)]
    pub records: u64,
    #[doc = archive_doc!(RecordingReport.gap_records)]
    pub gap_records: u64,
    #[doc = archive_doc!(RecordingReport.failure)]
    pub failure: Option<String>,
    #[doc = archive_doc!(RecordingReport.pressure)]
    pub pressure: Option<crate::metrics::Pressure>,
}
struct Admission {
    pending: VecDeque<(Record, usize)>,
    captured: Option<Vec<Record>>,
    validator: Option<archive::Writer<io::Sink>>,
    diagnostic_failure: Option<String>,
    used: usize,
    records: usize,
    memory_gaps: u64,
    stopping: bool,
    finalizing: bool,
    failure: Option<String>,
    result: Option<RecordingReport>,
    pressure: Option<crate::metrics::Pressure>,
}
struct Shared {
    state: Mutex<Admission>,
    changed: Condvar,
}
#[doc = archive_doc!(Recorder)]
pub struct Recorder {
    shared: Arc<Shared>,
    memory: bool,
    record_limit: usize,
    byte_limit: usize,
    payload_limit: usize,
    best_effort: bool,
}
impl Recorder {
    /// Capture with default total retention limits.
    pub fn memory(descriptors: Vec<Record>, collect_metrics: bool) -> io::Result<Self> {
        let options = crate::RecordingOptions::default();
        Self::memory_with(
            descriptors,
            options.payload_limit,
            options.record_limit,
            options.byte_limit,
            collect_metrics,
        )
    }
    #[doc = archive_doc!(memory_with)]
    pub fn memory_with(
        descriptors: Vec<Record>,
        payload_limit: usize,
        record_limit: usize,
        byte_limit: usize,
        collect_metrics: bool,
    ) -> io::Result<Self> {
        if payload_limit == 0 || record_limit == 0 || byte_limit == 0 {
            return Err(invalid(0, "recording limits must be positive"));
        }
        if descriptors
            .iter()
            .any(|r| !matches!(r, Record::Clock(_) | Record::Stream { .. }))
        {
            return Err(invalid(
                0,
                "recording descriptors must be clocks or streams",
            ));
        }
        let mut validator = archive::Writer::validator(payload_limit)?;
        let mut used = 0usize;
        for descriptor in &descriptors {
            let size = archive::payload_size(descriptor)?;
            if size > payload_limit
                || size > byte_limit.saturating_sub(used)
                || descriptors.len() > record_limit
            {
                return Err(invalid(0, "recording descriptors exceed memory limits"));
            }
            validator.write(descriptor)?;
            used += size;
        }
        let records = descriptors.len();
        Ok(Self {
            shared: Arc::new(Shared {
                state: Mutex::new(Admission {
                    pending: VecDeque::new(),
                    captured: Some(descriptors),
                    validator: Some(validator),
                    diagnostic_failure: None,
                    used,
                    records,
                    memory_gaps: 0,
                    stopping: false,
                    finalizing: false,
                    failure: None,
                    result: None,
                    pressure: collect_metrics.then(crate::metrics::Pressure::default),
                }),
                changed: Condvar::new(),
            }),
            memory: true,
            record_limit,
            byte_limit,
            payload_limit,
            best_effort: true,
        })
    }
    #[doc = archive_doc!(Recorder.records)]
    pub fn records(&self) -> Option<Vec<Record>> {
        let s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        s.result.as_ref()?;
        s.captured.clone()
    }
    pub(crate) fn is_memory(&self) -> bool {
        self.memory
    }
    #[doc = archive_doc!(Recorder.create)]
    pub fn create(
        path: impl AsRef<std::path::Path>,
        descriptors: Vec<Record>,
        options: &crate::RecordingOptions,
    ) -> io::Result<Self> {
        let limits = archive::Limits {
            payload_limit: options.payload_limit,
            descriptor_limit: options.descriptor_limit,
        };
        Self::begin(
            io::sink(),
            &descriptors,
            limits,
            options.record_limit,
            options.byte_limit,
        )?;
        Self::new(
            crate::files::open_output(path, options.overwrite)?,
            descriptors,
            limits,
            options.record_limit,
            options.byte_limit,
            options.best_effort,
            options.metrics,
        )
    }

    fn begin<W: Write>(
        writer: W,
        descriptors: &[Record],
        limits: archive::Limits,
        record_limit: usize,
        byte_limit: usize,
    ) -> io::Result<(archive::Writer<W>, usize)> {
        if record_limit == 0 || byte_limit == 0 {
            return Err(invalid(0, "recording limits must be positive"));
        }
        let reason_limit = limits.trailer_reason_limit()?;
        let mut writer = archive::Writer::new(writer, limits)?;
        for d in descriptors {
            if !matches!(d, Record::Clock(_) | Record::Stream { .. }) {
                return Err(invalid(
                    0,
                    "recording descriptors must be clocks or streams",
                ));
            }
            writer.write(d)?;
        }
        Ok((writer, reason_limit))
    }

    #[doc = archive_doc!(Recorder.new)]
    pub fn new(
        writer: impl Write + Send + 'static,
        descriptors: Vec<Record>,
        limits: impl Into<archive::Limits>,
        record_limit: usize,
        byte_limit: usize,
        best_effort: bool,
        collect_metrics: bool,
    ) -> io::Result<Self> {
        let limits = limits.into();
        let (mut writer, reason_limit) =
            Self::begin(writer, &descriptors, limits, record_limit, byte_limit)?;
        let shared = Arc::new(Shared {
            state: Mutex::new(Admission {
                pending: VecDeque::new(),
                captured: None,
                validator: None,
                diagnostic_failure: None,
                used: 0,
                records: 0,
                memory_gaps: 0,
                stopping: false,
                finalizing: false,
                failure: None,
                result: None,
                pressure: collect_metrics.then(crate::metrics::Pressure::default),
            }),
            changed: Condvar::new(),
        });
        let worker = Arc::clone(&shared);
        thread::Builder::new()
            .name("middy recording".into())
            .spawn(move || {
                let mut gaps = 0;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    loop {
                        // Test emptiness and the end of admission under the same lock.
                        // Reservations include the record currently being written.
                        let (record, size) = {
                            let s = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                            let mut s = worker
                                .changed
                                .wait_while(s, |s| {
                                    s.pending.is_empty() && !s.stopping && s.failure.is_none()
                                })
                                .unwrap_or_else(|p| p.into_inner());
                            let Some(item) = s.pending.pop_front() else {
                                break;
                            };
                            item
                        };
                        let result = writer.write(&record);
                        let mut s = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                        s.used -= size;
                        s.records -= 1;
                        if let Err(e) = result {
                            s.failure.get_or_insert_with(|| e.to_string());
                            break;
                        }
                        gaps += u64::from(matches!(record, Record::Gap { .. }));
                    }
                    let failure = {
                        let mut s = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                        s.finalizing = true;
                        s.failure.as_deref().map(|reason| {
                            let mut end = reason.len().min(reason_limit);
                            while !reason.is_char_boundary(end) {
                                end -= 1;
                            }
                            reason[..end].to_owned()
                        })
                    };
                    let complete = failure.is_none();
                    writer.finish(complete, failure.as_deref().unwrap_or(""))
                }))
                .unwrap_or_else(|_| Err(io::Error::other("recording writer panicked")));
                let mut s = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                s.pending.clear();
                s.used = 0;
                s.records = 0;
                if let Err(e) = result {
                    let reason = e.to_string();
                    if let Some(first) = &mut s.failure {
                        if *first != reason {
                            first.push_str(". Recorder finalization also failed with ");
                            first.push_str(&reason);
                        }
                    } else {
                        s.failure = Some(reason);
                    }
                }
                s.result = Some(RecordingReport {
                    complete: s.failure.is_none(),
                    records: writer.records_written(),
                    gap_records: gaps,
                    failure: s.failure.clone(),
                    pressure: s.pressure.clone(),
                });
                worker.changed.notify_all();
            })?;
        Ok(Self {
            shared,
            memory: false,
            record_limit,
            byte_limit,
            payload_limit: limits.payload_limit,
            best_effort,
        })
    }
    #[doc = archive_doc!(Recorder.record)]
    pub fn record(&self, record: Record) -> bool {
        match &record {
            Record::Gap { reason, .. } if !self.best_effort => {
                self.fail(reason.clone());
                return false;
            }
            Record::Discontinuity { reason, .. } if !self.memory => {
                self.fail(reason.clone());
                return false;
            }
            _ => {}
        }

        let size = match archive::payload_size(&record) {
            Ok(n) => n,
            Err(e) => {
                self.fail(e.to_string());
                return false;
            }
        };
        let mut s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        if s.stopping || s.failure.is_some() || s.result.is_some() {
            return false;
        }
        if size > self.payload_limit
            || size > self.byte_limit.saturating_sub(s.used)
            || s.records >= self.record_limit
        {
            let reason = if self.is_memory() {
                "memory recording limit exceeded"
            } else {
                "recording queue or payload limit exceeded"
            };
            self.set_failure(&mut s, reason.into());
            if let Some(p) = &mut s.pressure {
                p.capacity_rejections += 1;
            }
            self.shared.changed.notify_all();
            return false;
        }
        if let Some(Err(error)) = s.validator.as_mut().map(|writer| writer.write(&record)) {
            self.set_failure(&mut s, error.to_string());
            return false;
        }
        s.used += size;
        s.records += 1;
        if self.is_memory() {
            s.memory_gaps += u64::from(matches!(record, Record::Gap { .. }));
            if let Record::Gap { reason, .. } | Record::Discontinuity { reason, .. } = &record {
                s.diagnostic_failure.get_or_insert_with(|| reason.clone());
            }
            s.captured.as_mut().unwrap().push(record);
        } else {
            // Allocate only for admitted records, never for a caller-supplied ceiling.
            s.pending.push_back((record, size));
            self.shared.changed.notify_one();
        }
        let (records, bytes) = (s.records, s.used);
        if let Some(p) = &mut s.pressure {
            p.accepted_records += 1;
            p.peak_reserved_records = p.peak_reserved_records.max(records);
            p.peak_reserved_bytes = p.peak_reserved_bytes.max(bytes);
        }
        true
    }
    #[doc = archive_doc!(Recorder.fail)]
    pub fn fail(&self, reason: String) {
        let mut s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        if !s.finalizing && s.result.is_none() {
            self.set_failure(&mut s, reason);
        }
        self.shared.changed.notify_all();
    }

    fn set_failure(&self, state: &mut Admission, reason: String) {
        if state.failure.is_some() {
            return;
        }
        let reason = state.failure.insert(reason);
        if state.records >= self.record_limit {
            return;
        }
        let Some(records) = &mut state.captured else {
            return;
        };
        let Some(stream) = records.iter().find_map(|record| match record {
            Record::Stream { id, .. } => Some(id),
            _ => None,
        }) else {
            return;
        };
        let size = archive::discontinuity_payload_size(stream, reason);
        if size > self.payload_limit
            || size > self.byte_limit.saturating_sub(state.used)
            || u32::try_from(size).is_err()
        {
            return;
        }
        records.push(Record::Discontinuity {
            stream: stream.clone(),
            reason: reason.clone(),
        });
        state.used += size;
        state.records += 1;
        if let Some(pressure) = &mut state.pressure {
            pressure.peak_reserved_records = pressure.peak_reserved_records.max(state.records);
            pressure.peak_reserved_bytes = pressure.peak_reserved_bytes.max(state.used);
        }
    }
    #[doc = archive_doc!(Recorder.take_records)]
    pub fn take_records(&self) -> Option<Vec<Record>> {
        let mut s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        s.result.as_ref()?;
        s.captured.take()
    }
    #[doc = archive_doc!(Recorder.failure)]
    pub fn failure(&self) -> Option<String> {
        let s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        s.failure.clone().or_else(|| s.diagnostic_failure.clone())
    }
    #[doc = archive_doc!(Recorder.pressure)]
    pub fn pressure(&self) -> Option<crate::metrics::Pressure> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pressure
            .clone()
    }
    #[doc = archive_doc!(Recorder.stop)]
    pub fn stop(&self, timeout: Duration) -> io::Result<RecordingReport> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| invalid(0, "timeout overflow"))?;
        self.stop_until(deadline)
    }

    pub(crate) fn stop_until(&self, deadline: Instant) -> io::Result<RecordingReport> {
        let timed_out = || {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "recording writer did not stop; resources remain owned by its thread",
            )
        };
        let mut s = match self.shared.state.try_lock() {
            Ok(state) => state,
            Err(TryLockError::Poisoned(state)) => state.into_inner(),
            Err(TryLockError::WouldBlock) if Instant::now() >= deadline => {
                return Err(timed_out());
            }
            Err(TryLockError::WouldBlock) => {
                self.shared.state.lock().unwrap_or_else(|p| p.into_inner())
            }
        };
        s.stopping = true;
        self.shared.changed.notify_all();
        if s.result.is_none() && self.memory {
            s.validator = None;
            let failure = s.failure.clone().or_else(|| s.diagnostic_failure.clone());
            s.result = Some(RecordingReport {
                complete: failure.is_none(),
                records: s.records as u64,
                gap_records: s.memory_gaps,
                failure,
                pressure: s.pressure.clone(),
            });
        }
        loop {
            if let Some(r) = &s.result {
                return Ok(r.clone());
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(timed_out());
            };
            s = self
                .shared
                .changed
                .wait_timeout(s, remaining)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        let mut s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        if !s.finalizing && s.result.is_none() {
            s.failure.get_or_insert("recording was abandoned".into());
            s.stopping = true;
            self.shared.changed.notify_all();
        }
    }
}

// The Python binding also records live input. Both paths must emit descriptors
// before the first event that uses each stream, port or clock.
#[doc(hidden)]
pub struct RecordingSources {
    sources: BTreeMap<String, Option<crate::events::PortInfo>>,
    clocks: BTreeSet<String>,
}

impl RecordingSources {
    pub fn new(stream: String, clock: &str) -> Self {
        Self {
            sources: BTreeMap::from([(stream, None)]),
            clocks: BTreeSet::from([clock.into()]),
        }
    }

    pub fn record(&mut self, recorder: &Recorder, item: &Item) {
        let (stream, port) = match item {
            Item::Message(message) => (message.stream().unwrap_or_default(), message.port()),
            Item::Diagnostic(diagnostic) => (diagnostic.stream.as_str(), None),
        };
        if !self.sources.contains_key(stream) {
            if !recorder.record(Record::Stream {
                id: stream.into(),
                label: port.map_or("", |p| p.name.as_str()).into(),
                clock_identity: None,
            }) {
                return;
            }
            self.sources.insert(stream.into(), None);
        }
        if let Some(port) = port {
            if self.sources.get(stream).and_then(|p| p.as_ref()) != Some(port) {
                match crate::archive::port_record(stream, port) {
                    Ok(record) => {
                        if !recorder.record(record) {
                            return;
                        }
                    }
                    Err(error) => {
                        recorder.fail(error.to_string());
                        return;
                    }
                }
                self.sources.insert(stream.into(), Some(port.clone()));
            }
        }
        let record = match item {
            Item::Message(message) => {
                if let Some(timestamp) = message.timestamp() {
                    if !self.clocks.contains(timestamp.clock.identity()) {
                        if !recorder.record(Record::Clock(timestamp.clock.clone())) {
                            return;
                        }
                        self.clocks.insert(timestamp.clock.identity().into());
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
        recorder.record(record);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn failed_file_write_releases_queued_records() {
        struct FailingWriter {
            writing: mpsc::Sender<()>,
            fail: mpsc::Receiver<()>,
        }

        impl Write for FailingWriter {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                if data == archive::MAGIC {
                    return Ok(data.len());
                }
                self.writing.send(()).unwrap();
                self.fail.recv_timeout(Duration::from_secs(5)).unwrap();
                Err(io::Error::other("failed to write record"))
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let (writing, writer_entered) = mpsc::channel();
        let (fail_write, fail) = mpsc::channel();
        let recorder = Recorder::new(
            FailingWriter { writing, fail },
            vec![],
            1024,
            2,
            1024,
            false,
            true,
        )
        .unwrap();
        let record = Record::Metadata {
            key: "title".into(),
            data: vec![1],
            stream: None,
            timestamp: None,
        };
        assert!(recorder.record(record.clone()));
        writer_entered.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(recorder.record(record));
        fail_write.send(()).unwrap();

        let report = recorder.stop(Duration::from_secs(5)).unwrap();
        assert!(!report.complete);
        assert!(report.failure.unwrap().contains("failed to write record"));
        assert_eq!(report.records, 0);
        assert_eq!(report.pressure.unwrap().peak_reserved_records, 2);
        let state = recorder.shared.state.lock().unwrap();
        assert!(state.pending.is_empty());
        assert_eq!((state.records, state.used), (0, 0));
    }
}
