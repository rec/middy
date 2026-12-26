//! Python inspection reports. Parsing and aggregation stay in the Rust toolkit.
use crate::files::{limit, os_error, Stream};
use middy::inspection;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use std::collections::BTreeMap;

#[doc = inspection_doc!(Report)]
#[pyclass(frozen, module = "middy.inspection")]
struct Report {
    value: inspection::Report,
}

#[pymethods]
impl Report {
    #[getter]
    #[doc = inspection_doc!(Report.note_state)]
    fn note_state(&self) -> crate::notes::Report {
        crate::notes::Report {
            value: self.value.note_state(),
        }
    }
    #[getter]
    #[doc = inspection_doc!(Report.source_counts)]
    fn source_counts(&self) -> BTreeMap<String, u64> {
        self.value.source_counts().clone()
    }
    #[getter]
    #[doc = inspection_doc!(Report.timing_segments)]
    fn timing_segments(&self) -> Vec<TimingSegment> {
        self.value
            .timing_segments()
            .iter()
            .map(|v| TimingSegment { value: v.clone() })
            .collect()
    }
    #[getter]
    #[doc = inspection_doc!(Report.timing_diagnostics)]
    fn timing_diagnostics(&self) -> Vec<TimingDiagnostic> {
        self.value
            .timing_diagnostics()
            .iter()
            .map(|v| TimingDiagnostic { value: v.clone() })
            .collect()
    }
    #[getter]
    #[doc = inspection_doc!(Report.timestamp_regressions)]
    fn timestamp_regressions(&self) -> u64 {
        self.value.timestamp_regressions()
    }
    #[getter]
    #[doc = inspection_doc!(Report.omitted_segments)]
    fn omitted_segments(&self) -> u64 {
        self.value.omitted_segments()
    }
    #[getter]
    #[doc = inspection_doc!(Report.omitted_diagnostics)]
    fn omitted_diagnostics(&self) -> u64 {
        self.value.omitted_diagnostics()
    }
    #[getter]
    #[doc = inspection_doc!(Report.complete)]
    fn complete(&self) -> bool {
        self.value.complete()
    }
    #[getter]
    #[doc = inspection_doc!(Report.failure)]
    fn failure(&self) -> Option<&str> {
        self.value.failure().as_deref()
    }
    #[getter]
    #[doc = inspection_doc!(Report.records)]
    fn records(&self) -> u64 {
        self.value.records()
    }
    #[getter]
    #[doc = inspection_doc!(Report.message_counts)]
    fn message_counts(&self) -> BTreeMap<&str, u64> {
        self.value.message_counts().clone()
    }
    #[getter]
    #[doc = inspection_doc!(Report.clocks)]
    fn clocks(&self) -> Vec<crate::packets::Clock> {
        self.value
            .clocks()
            .iter()
            .map(|c| crate::packets::Clock { value: c.clone() })
            .collect()
    }
    #[getter]
    #[doc = inspection_doc!(Report.streams)]
    fn streams(&self, py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
        self.value
            .streams()
            .iter()
            .map(|r| crate::archive::to_python(py, r.clone()))
            .collect()
    }
    #[getter]
    #[doc = inspection_doc!(Report.smf_header)]
    fn smf_header(&self) -> Option<crate::files::Header> {
        self.value
            .smf_header()
            .clone()
            .map(|value| crate::files::Header { value })
    }
    #[getter]
    #[doc = inspection_doc!(Report.track_records)]
    fn track_records(&self) -> BTreeMap<u16, u64> {
        self.value.track_records().clone()
    }
    #[getter]
    #[doc = inspection_doc!(Report.gap_records)]
    fn gap_records(&self) -> u64 {
        self.value.gap_records()
    }
    #[getter]
    #[doc = inspection_doc!(Report.lost_events)]
    fn lost_events(&self) -> u128 {
        self.value.lost_events()
    }
    #[getter]
    #[doc = inspection_doc!(Report.discontinuities)]
    fn discontinuities(&self) -> u64 {
        self.value.discontinuities()
    }
    #[getter]
    #[doc = inspection_doc!(Report.untimed_events)]
    fn untimed_events(&self) -> u64 {
        self.value.untimed_events()
    }
    #[getter]
    #[doc = inspection_doc!(Report.opaque_records)]
    fn opaque_records(&self) -> u64 {
        self.value.opaque_records()
    }
    fn __repr__(&self) -> String {
        format!(
            "Report(records={}, complete={}, failure={:?})",
            self.value.records(),
            self.value.complete(),
            self.value.failure()
        )
    }
}

#[pyfunction]
#[pyo3(signature=(source, *, format, payload_limit=1_048_576, preserve_unknown=false, detail_limit=128))]
#[doc = inspection_doc!(inspect_file)]
fn inspect_file(
    py: Python<'_>,
    source: &Bound<'_, PyAny>,
    format: &str,
    #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
    #[pyo3(from_py_with=crate::ump::boolean)] preserve_unknown: bool,
    #[pyo3(from_py_with=limit)] detail_limit: usize,
) -> PyResult<Report> {
    let format = parse_format(format)?;
    let source = Stream::input(source)?;
    let value = py
        .detach(move || {
            inspection::inspect(
                source,
                format,
                payload_limit,
                preserve_unknown,
                detail_limit,
            )
        })
        .map_err(os_error)?;
    Ok(Report { value })
}

pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    crate::comparison::register(module)?;
    module.add_class::<Report>()?;
    module.add_class::<Observer>()?;
    module.add_class::<Monitor>()?;
    module.add_class::<MonitorEntry>()?;
    module.add_class::<MonitorReport>()?;
    module.add_class::<TimingSegment>()?;
    module.add_class::<TimingDiagnostic>()?;
    module.add_function(wrap_pyfunction!(inspect_file, module)?)
}

#[doc = inspection_doc!(Observer)]
#[pyclass(module = "middy.inspection")]
struct Observer {
    value: inspection::Observer,
}
#[pymethods]
impl Observer {
    #[pyo3(signature=(*,channel,group=None))]
    #[doc = inspection_doc!(Observer.channel_states)]
    fn channel_states(
        &self,
        channel: i64,
        group: Option<i64>,
    ) -> PyResult<Vec<crate::notes::ChannelState>> {
        if !(1..=16).contains(&channel) || group.is_some_and(|v| !(1..=16).contains(&v)) {
            return Err(PyValueError::new_err("channel and group must be 1..16"));
        }
        Ok(self
            .value
            .channel_states(group.map(|v| v as u8), channel as u8)
            .into_iter()
            .map(|value| crate::notes::ChannelState { value })
            .collect())
    }
    #[new]
    #[pyo3(signature=(*,stream,clock,detail_limit=128))]
    fn new(
        stream: String,
        clock: PyRef<'_, crate::packets::Clock>,
        #[pyo3(from_py_with=limit)] detail_limit: usize,
    ) -> PyResult<Self> {
        Ok(Self {
            value: inspection::Observer::new(stream, clock.value.clone(), detail_limit)
                .map_err(|e| PyValueError::new_err(e.to_string()))?,
        })
    }
    #[doc = inspection_doc!(Observer.feed)]
    fn feed(&mut self, item: &Bound<'_, PyAny>) -> PyResult<()> {
        if let Ok(d) = item.extract::<PyRef<'_, crate::live::StreamDiagnostic>>() {
            self.value.feed(&d.value)
        } else {
            self.value
                .feed(&crate::event_values::extract_with_profiles(item)?)
        }
        .map_err(|e| PyValueError::new_err(e.to_string()))
    }
    #[doc = inspection_doc!(Observer.loss_counter_changed)]
    fn loss_counter_changed(&mut self) {
        self.value.loss_counter_changed();
    }
    #[doc = inspection_doc!(Observer.snapshot)]
    fn snapshot(&self) -> Report {
        Report {
            value: self.value.snapshot(),
        }
    }
}

pub fn parse_format(format: &str) -> PyResult<inspection::Format> {
    match format {
        "archive" => Ok(inspection::Format::Archive),
        "smf" => Ok(inspection::Format::Smf),
        "syx" => Ok(inspection::Format::Syx),
        "clip" => Ok(inspection::Format::Clip),
        _ => Err(PyValueError::new_err(
            "format must be archive, smf, syx or clip",
        )),
    }
}

#[doc = inspection_doc!(TimingSegment)]
#[pyclass(frozen, module = "middy.inspection")]
struct TimingSegment {
    value: middy::inspection::TimingSegment,
}
#[pymethods]
impl TimingSegment {
    #[getter]
    #[doc = inspection_doc!(TimingSegment.source)]
    fn source(&self) -> &str {
        &self.value.source
    }
    #[getter]
    #[doc = inspection_doc!(TimingSegment.clock_identity)]
    fn clock_identity(&self) -> Option<&str> {
        self.value.clock_identity.as_deref()
    }
    #[getter]
    #[doc = inspection_doc!(TimingSegment.number)]
    fn number(&self) -> u64 {
        self.value.number
    }
    #[getter]
    #[doc = inspection_doc!(TimingSegment.events)]
    fn events(&self) -> u64 {
        self.value.events
    }
    #[getter]
    #[doc = inspection_doc!(TimingSegment.untimed)]
    fn untimed(&self) -> u64 {
        self.value.untimed
    }
    #[getter]
    #[doc = inspection_doc!(TimingSegment.first)]
    fn first(&self) -> Option<i128> {
        self.value.first
    }
    #[getter]
    #[doc = inspection_doc!(TimingSegment.last)]
    fn last(&self) -> Option<i128> {
        self.value.last
    }
    #[getter]
    #[doc = inspection_doc!(TimingSegment.minimum)]
    fn minimum(&self) -> Option<i128> {
        self.value.minimum
    }
    #[getter]
    #[doc = inspection_doc!(TimingSegment.maximum)]
    fn maximum(&self) -> Option<i128> {
        self.value.maximum
    }
    #[getter]
    #[doc = inspection_doc!(TimingSegment.regressions)]
    fn regressions(&self) -> u64 {
        self.value.regressions
    }
}
#[doc = inspection_doc!(TimingDiagnostic)]
#[pyclass(frozen, module = "middy.inspection")]
struct TimingDiagnostic {
    value: middy::inspection::TimingDiagnostic,
}
#[pymethods]
impl TimingDiagnostic {
    #[getter]
    #[doc = inspection_doc!(TimingDiagnostic.source)]
    fn source(&self) -> &str {
        &self.value.source
    }
    #[getter]
    #[doc = inspection_doc!(TimingDiagnostic.record)]
    fn record(&self) -> u64 {
        self.value.record
    }
    #[getter]
    #[doc = inspection_doc!(TimingDiagnostic.kind)]
    fn kind(&self) -> &str {
        self.value.kind
    }
}

#[doc = inspection_doc!(Monitor)]
#[pyclass(module = "middy.inspection")]
pub(crate) struct Monitor {
    pub(crate) value: inspection::Monitor,
}
#[pymethods]
impl Monitor {
    #[new]
    #[pyo3(signature=(*,stream,clock,encoding=crate::packets::Encoding::Midi1Bytes,types=Vec::new(),channel=None,group=None,detail_limit=128))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        stream: String,
        clock: PyRef<'_, crate::packets::Clock>,
        encoding: crate::packets::Encoding,
        types: Vec<String>,
        channel: Option<u8>,
        group: Option<u8>,
        #[pyo3(from_py_with=limit)] detail_limit: usize,
    ) -> PyResult<Self> {
        let options = inspection::MonitorOptions {
            encoding: encoding.native(),
            types,
            channel,
            group,
            detail_limit,
        };
        Ok(Self {
            value: inspection::Monitor::new(stream, clock.value.clone(), options)
                .map_err(|e| PyValueError::new_err(e.to_string()))?,
        })
    }
    #[doc = inspection_doc!(Monitor.feed)]
    fn feed(&mut self, item: &Bound<'_, PyAny>) -> PyResult<Option<MonitorEntry>> {
        if let Ok(d) = item.extract::<PyRef<'_, crate::live::StreamDiagnostic>>() {
            self.value.feed(&d.value)
        } else {
            self.value
                .feed(&crate::event_values::extract_with_profiles(item)?)
        }
        .map(|v| v.map(|value| MonitorEntry { value }))
        .map_err(|e| PyValueError::new_err(e.to_string()))
    }
    #[doc = inspection_doc!(Monitor.observe_drops)]
    fn observe_drops(&mut self, total: u64) -> Option<MonitorEntry> {
        self.value
            .observe_drops(total)
            .map(|value| MonitorEntry { value })
    }
    #[doc = inspection_doc!(Monitor.snapshot)]
    fn snapshot(&self) -> MonitorReport {
        MonitorReport {
            value: self.value.snapshot(),
        }
    }
}
#[doc = inspection_doc!(MonitorEntry)]
#[pyclass(frozen, module = "middy.inspection")]
pub(crate) struct MonitorEntry {
    pub(crate) value: inspection::MonitorEntry,
}
#[pymethods]
impl MonitorEntry {
    #[getter]
    #[doc = inspection_doc!(MonitorEntry.kind)]
    fn kind(&self) -> &'static str {
        match self.value {
            inspection::MonitorEntry::Message { .. } => "event",
            inspection::MonitorEntry::Diagnostic(_) => "diagnostic",
            inspection::MonitorEntry::LossCounter(_) => "loss_counter",
        }
    }
    #[getter]
    #[doc = inspection_doc!(MonitorEntry.message)]
    fn message(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        match &self.value {
            inspection::MonitorEntry::Message { message, .. } => {
                crate::event_values::to_python(py, *message.clone()).map(Some)
            }
            _ => Ok(None),
        }
    }
    #[getter]
    #[doc = inspection_doc!(MonitorEntry.diagnostic)]
    fn diagnostic(&self) -> Option<crate::live::StreamDiagnostic> {
        match &self.value {
            inspection::MonitorEntry::Diagnostic(value) => Some(crate::live::StreamDiagnostic {
                value: value.clone(),
            }),
            _ => None,
        }
    }
    #[getter]
    #[doc = inspection_doc!(MonitorEntry.transport_drop_total)]
    fn transport_drop_total(&self) -> Option<u64> {
        match self.value {
            inspection::MonitorEntry::LossCounter(total) => Some(total),
            _ => None,
        }
    }
    #[getter]
    #[doc = inspection_doc!(MonitorEntry.observations)]
    fn observations(&self) -> Vec<crate::event_views::Observation> {
        match &self.value {
            inspection::MonitorEntry::Message { observations, .. } => observations
                .iter()
                .map(|value| crate::event_views::Observation {
                    value: value.clone(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }
    #[getter]
    #[doc = inspection_doc!(MonitorEntry.note_state)]
    fn note_state(&self) -> Vec<crate::notes::ChannelState> {
        match &self.value {
            inspection::MonitorEntry::Message { note_state, .. } => note_state
                .iter()
                .map(|value| crate::notes::ChannelState {
                    value: value.clone(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }
    fn __repr__(&self) -> String {
        format!("MonitorEntry(kind={:?})", self.kind())
    }
}
#[doc = inspection_doc!(MonitorReport)]
#[pyclass(frozen, module = "middy.inspection")]
pub(crate) struct MonitorReport {
    pub(crate) value: inspection::MonitorReport,
}
#[pymethods]
impl MonitorReport {
    #[getter]
    #[doc = inspection_doc!(MonitorReport.inspection)]
    fn inspection(&self) -> Report {
        Report {
            value: self.value.inspection.clone(),
        }
    }
    #[getter]
    #[doc = inspection_doc!(MonitorReport.filtered)]
    fn filtered(&self) -> u64 {
        self.value.filtered
    }
    #[getter]
    #[doc = inspection_doc!(MonitorReport.diagnostics)]
    fn diagnostics(&self) -> u64 {
        self.value.diagnostics
    }
    #[getter]
    #[doc = inspection_doc!(MonitorReport.transport_drops)]
    fn transport_drops(&self) -> u64 {
        self.value.transport_drops
    }
    #[getter]
    #[doc = inspection_doc!(MonitorReport.interrupted)]
    fn interrupted(&self) -> bool {
        self.value.interrupted
    }
    #[getter]
    #[doc = inspection_doc!(MonitorReport.delivery)]
    fn delivery(&self) -> Option<crate::metrics::DeliveryReport> {
        self.value
            .delivery
            .clone()
            .map(|value| crate::metrics::DeliveryReport { value })
    }
    fn __repr__(&self) -> String {
        format!("MonitorReport(records={}, filtered={}, diagnostics={}, transport_drops={}, interrupted={})",
            self.value.inspection.records(), self.value.filtered, self.value.diagnostics,
            self.value.transport_drops, self.value.interrupted)
    }
}
