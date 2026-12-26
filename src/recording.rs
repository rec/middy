//! File and memory recording backed by the shared recorder lifecycle.
use crate::files::{limit, os_error};
use crate::packets::Clock;
use middy::messages::Message;
use middy::{archive as model, archive::Record};
use pyo3::exceptions::{PyTimeoutError, PyValueError};
use pyo3::prelude::*;
use std::path::PathBuf;
use std::time::Duration;
#[doc = archive_doc!(RecordingReport)]
#[pyclass(frozen, module = "middy.archive")]
struct RecordingReport {
    value: model::RecordingReport,
}
#[pymethods]
impl RecordingReport {
    #[getter]
    #[doc = archive_doc!(RecordingReport.pressure)]
    fn pressure(&self) -> Option<crate::metrics::Pressure> {
        self.value
            .pressure
            .clone()
            .map(|value| crate::metrics::Pressure { value })
    }
    #[getter]
    #[doc = archive_doc!(RecordingReport.complete)]
    fn complete(&self) -> bool {
        self.value.complete
    }
    #[getter]
    #[doc = archive_doc!(RecordingReport.gap_records)]
    fn gap_records(&self) -> u64 {
        self.value.gap_records
    }
    #[getter]
    #[doc = archive_doc!(RecordingReport.records)]
    fn records(&self) -> u64 {
        self.value.records
    }
    #[getter]
    #[doc = archive_doc!(RecordingReport.failure)]
    fn failure(&self) -> Option<&str> {
        self.value.failure.as_deref()
    }
}
#[doc = archive_doc!(Recorder)]
#[pyclass(frozen, module = "middy.archive")]
pub struct Recorder {
    pub value: model::Recorder,
    stream: String,
    sources: std::sync::Mutex<model::RecordingSources>,
}
#[pymethods]
impl Recorder {
    #[new]
    #[pyo3(signature=(destination=None,*,clock,stream,label="",best_effort=false,overwrite=false,payload_limit=1_048_576,descriptor_limit=middy::archive::DEFAULT_DESCRIPTOR_LIMIT,record_limit=128,byte_limit=8_388_608,metrics=false))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        destination: Option<PathBuf>,
        clock: PyRef<'_, Clock>,
        stream: String,
        label: &str,
        #[pyo3(from_py_with=crate::ump::boolean)] best_effort: bool,
        #[pyo3(from_py_with=crate::ump::boolean)] overwrite: bool,
        #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
        #[pyo3(from_py_with=limit)] descriptor_limit: usize,
        #[pyo3(from_py_with=limit)] record_limit: usize,
        #[pyo3(from_py_with=crate::units::bytes)] byte_limit: usize,
        #[pyo3(from_py_with=crate::ump::boolean)] metrics: bool,
    ) -> PyResult<Self> {
        crate::callback::check_thread()?;
        if destination.is_none() {
            check_memory_recording_options(best_effort, overwrite, descriptor_limit)?;
        }
        let descriptors = vec![
            Record::Clock(clock.value.clone()),
            Record::Stream {
                id: stream.clone(),
                label: label.into(),
                clock_identity: destination.as_ref().map(|_| clock.value.identity().into()),
            },
        ];
        let label = label.to_owned();
        let value = py
            .detach(move || {
                let Some(destination) = destination else {
                    return model::Recorder::memory_with_limits(
                        descriptors,
                        payload_limit,
                        record_limit,
                        byte_limit,
                        metrics,
                    );
                };
                model::Recorder::create(
                    destination,
                    descriptors,
                    &middy::RecordingOptions {
                        label,
                        best_effort,
                        overwrite,
                        payload_limit,
                        descriptor_limit,
                        record_limit,
                        byte_limit,
                        metrics,
                    },
                )
            })
            .map_err(os_error)?;
        let sources = std::sync::Mutex::new(model::RecordingSources::new(
            stream.clone(),
            clock.value.identity(),
        ));
        Ok(Self {
            value,
            stream,
            sources,
        })
    }
    #[getter]
    #[doc = archive_doc!(Recorder.records)]
    fn records(&self, py: Python<'_>) -> PyResult<Option<Vec<Py<PyAny>>>> {
        python_records(py, self.value.records())
    }
    #[doc = archive_doc!(Recorder.take_records)]
    fn take_records(&self, py: Python<'_>) -> PyResult<Option<Vec<Py<PyAny>>>> {
        python_records(py, self.value.take_records())
    }
    #[getter]
    #[doc = archive_doc!(Recorder.pressure)]
    fn pressure(&self) -> Option<crate::metrics::Pressure> {
        self.value
            .pressure()
            .map(|value| crate::metrics::Pressure { value })
    }
    fn _record_item(&self, record: &Bound<'_, PyAny>) -> PyResult<()> {
        use middy::events::InputItem;
        let item = if let Ok(d) = record.extract::<PyRef<'_, crate::live::StreamDiagnostic>>() {
            InputItem::Diagnostic(d.value.clone())
        } else if let Record::Event(event) = crate::archive::extract(record)? {
            InputItem::Message(event)
        } else {
            return Err(PyValueError::new_err("expected a live event or diagnostic"));
        };
        self.sources
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .record(&self.value, &item);
        Ok(())
    }
    #[doc = archive_doc!(Recorder.record)]
    fn record(&self, record: &Bound<'_, PyAny>) -> PyResult<bool> {
        if let Ok(d) = record.extract::<PyRef<'_, crate::live::StreamDiagnostic>>() {
            if d.value.kind == middy::events::StreamDiagnosticKind::ClockChange {
                return Ok(self.value.record(Record::Discontinuity {
                    stream: d.value.stream.clone(),
                    reason: d.value.reason.clone(),
                }));
            }
            return Ok(self.value.record(Record::Gap {
                stream: d.value.stream.clone(),
                lost: d.value.lost,
                reason: d.value.reason.clone(),
            }));
        }
        let r = crate::archive::extract(record)?;
        if let Record::Event(e) = &r {
            if !e.stream().is_some_and(|s| {
                s == self.stream
                    || s.strip_prefix(&self.stream)
                        .is_some_and(|s| s.starts_with('/'))
            }) {
                return Err(PyValueError::new_err(
                    "recording source differs from event stream",
                ));
            }
        }
        Ok(self.value.record(r))
    }
    #[doc = archive_doc!(Recorder.fail)]
    fn fail(&self, reason: String) {
        self.value.fail(reason);
    }
    #[getter]
    #[doc = archive_doc!(Recorder.failure)]
    fn failure(&self) -> Option<String> {
        self.value.failure()
    }
    #[pyo3(signature=(*,timeout=Duration::from_secs(5)), text_signature="($self, *, timeout=5.0)")]
    #[doc = archive_doc!(Recorder.stop)]
    fn stop(
        &self,
        py: Python<'_>,
        #[pyo3(from_py_with=crate::units::recording_timeout)] timeout: Duration,
    ) -> PyResult<RecordingReport> {
        crate::callback::check_thread()?;
        let result = py.detach(|| self.value.stop(timeout)).map_err(|e| {
            if e.kind() == std::io::ErrorKind::TimedOut {
                PyTimeoutError::new_err(e.to_string())
            } else {
                os_error(e)
            }
        })?;
        Ok(RecordingReport { value: result })
    }
}
#[pyfunction]
pub fn check_memory_recording_options(
    #[pyo3(from_py_with=crate::ump::boolean)] best_effort: bool,
    #[pyo3(from_py_with=crate::ump::boolean)] overwrite: bool,
    #[pyo3(from_py_with=limit)] descriptor_limit: usize,
) -> PyResult<()> {
    middy::RecordingOptions {
        best_effort,
        overwrite,
        descriptor_limit,
        ..Default::default()
    }
    .validate_memory()
    .map_err(|error| PyValueError::new_err(error.to_string()))
}
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Recorder>()?;
    m.add_class::<RecordingReport>()
}
fn python_records(
    py: Python<'_>,
    records: Option<Vec<Record>>,
) -> PyResult<Option<Vec<Py<PyAny>>>> {
    records
        .map(|r| {
            r.into_iter()
                .map(|r| crate::archive::to_python(py, r))
                .collect()
        })
        .transpose()
}
