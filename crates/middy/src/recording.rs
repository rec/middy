//! Bounded asynchronous archive recording. Native callbacks only admit owned records.
use crate::{
    archive::{self, Record},
    file_io::invalid,
};
use std::io::{self, Write};
use std::sync::{
    mpsc::{self, RecvTimeoutError, TrySendError},
    Arc, Condvar, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingReport {
    pub complete: bool,
    pub records: u64,
    pub gap_records: u64,
    pub failure: Option<String>,
    pub pressure: Option<crate::metrics::Pressure>,
}
struct Admission {
    captured: Option<Vec<Record>>,
    diagnostic_failure: Option<String>,
    used: usize,
    records: usize,
    stopping: bool,
    finalizing: bool,
    failure: Option<String>,
    result: Option<RecordingReport>,
    pressure: Option<crate::metrics::Pressure>,
}
impl Admission {
    fn set_failure(&mut self, reason: String) {
        if self.failure.is_some() {
            return;
        }
        if let Some(records) = &mut self.captured {
            if let Some(stream) = records.iter().find_map(|r| match r {
                Record::Stream { id, .. } => Some(id.clone()),
                _ => None,
            }) {
                records.push(Record::Discontinuity {
                    stream,
                    reason: reason.clone(),
                });
            }
        }
        self.failure = Some(reason);
    }
}
struct Shared {
    state: Mutex<Admission>,
    changed: Condvar,
}
pub struct Recorder {
    shared: Arc<Shared>,
    sender: Option<mpsc::SyncSender<(Record, usize)>>,
    record_limit: usize,
    byte_limit: usize,
    payload_limit: usize,
    best_effort: bool,
}
impl Recorder {
    /// Capture with default total retention limits.
    pub fn memory(descriptors: Vec<Record>, collect_metrics: bool) -> io::Result<Self> {
        let options = crate::RecordingOptions::default();
        Self::memory_with_limits(
            descriptors,
            options.payload_limit,
            options.record_limit,
            options.byte_limit,
            collect_metrics,
        )
    }
    pub fn memory_with_limits(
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
        let mut used = 0usize;
        for descriptor in &descriptors {
            let size = archive::payload_size(descriptor)?;
            if size > payload_limit
                || size > byte_limit.saturating_sub(used)
                || descriptors.len() > record_limit
            {
                return Err(invalid(0, "recording descriptors exceed memory limits"));
            }
            used += size;
        }
        let records = descriptors.len();
        Ok(Self {
            shared: Arc::new(Shared {
                state: Mutex::new(Admission {
                    captured: Some(descriptors),
                    diagnostic_failure: None,
                    used,
                    records,
                    stopping: false,
                    finalizing: false,
                    failure: None,
                    result: None,
                    pressure: collect_metrics.then(crate::metrics::Pressure::default),
                }),
                changed: Condvar::new(),
            }),
            sender: None,
            record_limit,
            byte_limit,
            payload_limit,
            best_effort: true,
        })
    }
    /// Owned memory records after stopping; None for file or active recorders.
    pub fn records(&self) -> Option<Vec<Record>> {
        let s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        s.result.as_ref()?;
        s.captured.clone()
    }
    pub(crate) fn is_memory(&self) -> bool {
        self.sender.is_none()
    }
    pub fn new(
        writer: impl Write + Send + 'static,
        descriptors: Vec<Record>,
        limits: impl Into<archive::Limits>,
        record_limit: usize,
        byte_limit: usize,
        best_effort: bool,
        collect_metrics: bool,
    ) -> io::Result<Self> {
        let limits = limits.into().validate()?;
        if record_limit == 0 || byte_limit == 0 {
            return Err(invalid(0, "recording limits must be positive"));
        }
        let mut writer = archive::Writer::new(writer, limits)?;
        for d in &descriptors {
            if !matches!(d, Record::Clock(_) | Record::Stream { .. }) {
                return Err(invalid(
                    0,
                    "recording descriptors must be clocks or streams",
                ));
            }
            writer.write(d)?;
        }
        let (sender, receiver) = mpsc::sync_channel::<(Record, usize)>(record_limit);
        let shared = Arc::new(Shared {
            state: Mutex::new(Admission {
                captured: None,
                diagnostic_failure: None,
                used: 0,
                records: 0,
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
                let mut count = descriptors.len() as u64;
                let mut gaps = 0;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    loop {
                        match receiver.recv_timeout(Duration::from_millis(20)) {
                            Ok((record, size)) => {
                                let gap = matches!(record, Record::Gap { .. });
                                let result = writer.write(&record);
                                let mut s = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                                s.used -= size;
                                s.records -= 1;
                                if let Err(e) = result {
                                    s.failure.get_or_insert_with(|| e.to_string());
                                    break;
                                }
                                count += 1;
                                gaps += u64::from(gap);
                            }
                            Err(RecvTimeoutError::Timeout) => {
                                let s = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                                if s.stopping || s.failure.is_some() {
                                    break;
                                }
                            }
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    let failure = {
                        let mut s = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                        s.finalizing = true;
                        s.failure.clone()
                    };
                    let complete = failure.is_none();
                    writer.finish(complete, failure.as_deref().unwrap_or(""))
                }))
                .unwrap_or_else(|_| Err(io::Error::other("recording writer panicked")));
                let mut s = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                if let Err(e) = result {
                    s.failure.get_or_insert_with(|| e.to_string());
                }
                s.result = Some(RecordingReport {
                    complete: s.failure.is_none(),
                    records: count,
                    gap_records: gaps,
                    failure: s.failure.clone(),
                    pressure: s.pressure.clone(),
                });
                worker.changed.notify_all();
            })?;
        Ok(Self {
            shared,
            sender: Some(sender),
            record_limit,
            byte_limit,
            payload_limit: limits.payload_limit,
            best_effort,
        })
    }
    pub fn record(&self, record: Record) -> bool {
        match &record {
            Record::Gap { reason, .. } if !self.best_effort => {
                self.fail(reason.clone());
                return false;
            }
            Record::Discontinuity { reason, .. } if self.sender.is_some() => {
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
            s.set_failure(reason.into());
            if let Some(p) = &mut s.pressure {
                p.capacity_rejections += 1;
            }
            self.shared.changed.notify_all();
            return false;
        }
        s.used += size;
        s.records += 1;
        if self.is_memory() {
            if let Record::Gap { reason, .. } | Record::Discontinuity { reason, .. } = &record {
                s.diagnostic_failure.get_or_insert_with(|| reason.clone());
            }
            s.captured.as_mut().unwrap().push(record);
            let (records, bytes) = (s.records, s.used);
            if let Some(p) = &mut s.pressure {
                p.accepted_records += 1;
                p.peak_reserved_records = records;
                p.peak_reserved_bytes = bytes;
            }
            return true;
        }
        match self
            .sender
            .as_ref()
            .expect("file recorder")
            .try_send((record, size))
        {
            Ok(()) => {
                let (records, bytes) = (s.records, s.used);
                if let Some(p) = &mut s.pressure {
                    p.accepted_records += 1;
                    p.peak_reserved_records = p.peak_reserved_records.max(records);
                    p.peak_reserved_bytes = p.peak_reserved_bytes.max(bytes);
                }
                true
            }
            Err(TrySendError::Full(_)) => {
                s.used -= size;
                s.records -= 1;
                s.failure = Some("recording queue is full".into());
                if let Some(p) = &mut s.pressure {
                    p.capacity_rejections += 1;
                }
                false
            }
            Err(TrySendError::Disconnected(_)) => {
                s.used -= size;
                s.records -= 1;
                s.failure = Some("recording writer stopped".into());
                false
            }
        }
    }
    pub fn fail(&self, reason: String) {
        let mut s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        if !s.finalizing && s.result.is_none() {
            s.set_failure(reason);
        }
        self.shared.changed.notify_all();
    }
    pub fn take_records(&self) -> Option<Vec<Record>> {
        let mut s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        s.result.as_ref()?;
        s.captured.take()
    }
    pub fn failure(&self) -> Option<String> {
        let s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        s.failure.clone().or_else(|| s.diagnostic_failure.clone())
    }
    pub fn pressure(&self) -> Option<crate::metrics::Pressure> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pressure
            .clone()
    }
    pub fn stop(&self, timeout: Duration) -> io::Result<RecordingReport> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| invalid(0, "timeout overflow"))?;
        let mut s = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        s.stopping = true;
        if s.result.is_none() && self.sender.is_none() {
            let captured = s.captured.as_ref().expect("memory recorder");
            let records = captured.len() as u64;
            let gap_records = captured
                .iter()
                .filter(|r| matches!(r, Record::Gap { .. }))
                .count() as u64;
            let failure = s.failure.clone().or_else(|| s.diagnostic_failure.clone());
            s.result = Some(RecordingReport {
                complete: failure.is_none(),
                records,
                gap_records,
                failure,
                pressure: s.pressure.clone(),
            });
        }
        loop {
            if let Some(r) = &s.result {
                return Ok(r.clone());
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "recording writer did not stop; resources remain owned by its thread",
                ));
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
