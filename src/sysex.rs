//! Public Python values for opaque SysEx dump capture.
use pyo3::prelude::*;

#[doc = sysex_doc!(DumpReport)]
#[pyclass(frozen, module = "middy.sysex")]
pub(crate) struct DumpReport {
    pub(crate) value: middy::sysex::DumpReport,
}
#[pymethods]
impl DumpReport {
    #[getter]
    #[doc = sysex_doc!(DumpReport.model)]
    fn model(&self) -> Option<&str> {
        self.value.model.as_deref()
    }
    #[getter]
    #[doc = sysex_doc!(DumpReport.scope)]
    fn scope(&self) -> &str {
        &self.value.scope
    }
    #[getter]
    #[doc = sysex_doc!(DumpReport.status)]
    fn status(&self) -> &str {
        self.value.status
    }
    #[getter]
    #[doc = sysex_doc!(DumpReport.complete)]
    fn complete(&self) -> bool {
        self.value.complete
    }
    #[getter]
    #[doc = sysex_doc!(DumpReport.requests_sent)]
    fn requests_sent(&self) -> usize {
        self.value.requests_sent
    }
    #[getter]
    #[doc = sysex_doc!(DumpReport.uncertain_send)]
    fn uncertain_send(&self) -> bool {
        self.value.uncertain_send
    }
    #[getter]
    #[doc = sysex_doc!(DumpReport.ignored_events)]
    fn ignored_events(&self) -> usize {
        self.value.ignored_events
    }
    #[getter]
    #[doc = sysex_doc!(DumpReport.wire_bytes)]
    fn wire_bytes(&self) -> usize {
        self.value.wire_bytes
    }
    #[getter]
    #[doc = sysex_doc!(DumpReport.reason)]
    fn reason(&self) -> Option<&str> {
        self.value.reason.as_deref()
    }
    #[getter]
    #[doc = sysex_doc!(DumpReport.messages)]
    fn messages(&self, py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
        self.value
            .messages
            .iter()
            .map(|m| crate::messages::to_python(py, middy::messages::AnyMessage::SysEx(m.clone())))
            .collect()
    }
}
#[pyfunction]
#[doc = sysex_doc!(models)]
fn models() -> Vec<&'static str> {
    middy::sysex::models()
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<DumpReport>()?;
    module.add_function(wrap_pyfunction!(models, module)?)
}
