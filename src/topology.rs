//! Frozen Python discovery observations, independent of native client startup.
use crate::packets::Encoding;
use middy::topology;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

#[doc = topology_doc!(Endpoint)]
#[pyclass(frozen, module = "middy.topology")]
struct Endpoint {
    value: topology::Endpoint,
}
#[pymethods]
impl Endpoint {
    #[staticmethod]
    #[doc = topology_doc!(Endpoint.from_port)]
    fn from_port(port: &crate::ports::Port) -> PyResult<Self> {
        Self::new(
            format!("{:?}", port.backend.native()),
            port.backend.native().encoding().into(),
            if port.input { "input" } else { "output" }.into(),
            port.backend_id,
            port.name.clone(),
        )
    }

    #[new]
    #[pyo3(signature=(*,backend,encoding,direction,backend_id,name))]
    fn new(
        backend: String,
        encoding: Encoding,
        direction: String,
        backend_id: u64,
        name: String,
    ) -> PyResult<Self> {
        Ok(Self {
            value: topology::Endpoint::new(backend, encoding.native(), direction, backend_id, name)
                .map_err(error)?,
        })
    }
    #[getter]
    #[doc = topology_doc!(Endpoint.backend)]
    fn backend(&self) -> &str {
        self.value.backend()
    }
    #[getter]
    #[doc = topology_doc!(Endpoint.encoding)]
    fn encoding(&self) -> Encoding {
        self.value.encoding().into()
    }
    #[getter]
    #[doc = topology_doc!(Endpoint.direction)]
    fn direction(&self) -> &str {
        self.value.direction()
    }
    #[getter]
    #[doc = topology_doc!(Endpoint.backend_id)]
    fn backend_id(&self) -> u64 {
        self.value.backend_id()
    }
    #[getter]
    #[doc = topology_doc!(Endpoint.name)]
    fn name(&self) -> &str {
        self.value.name()
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| self.value == v.value)
    }
    fn __hash__(&self) -> u64 {
        crate::tuning::hash(&self.value)
    }
}
#[doc = topology_doc!(PortCount)]
#[pyclass(frozen, module = "middy.topology")]
struct PortCount {
    value: topology::PortCount,
}
#[pymethods]
impl PortCount {
    #[getter]
    #[doc = topology_doc!(PortCount.endpoint)]
    fn endpoint(&self) -> Endpoint {
        Endpoint {
            value: self.value.endpoint.clone(),
        }
    }
    #[getter]
    #[doc = topology_doc!(PortCount.count)]
    fn count(&self) -> usize {
        self.value.count
    }
}
#[doc = topology_doc!(Change)]
#[pyclass(frozen, module = "middy.topology")]
struct Change {
    value: topology::Change,
}
#[pymethods]
impl Change {
    #[getter]
    #[doc = topology_doc!(Change.kind)]
    fn kind(&self) -> &str {
        self.value.kind
    }
    #[getter]
    #[doc = topology_doc!(Change.endpoint)]
    fn endpoint(&self) -> Endpoint {
        Endpoint {
            value: self.value.endpoint.clone(),
        }
    }
    #[getter]
    #[doc = topology_doc!(Change.count)]
    fn count(&self) -> usize {
        self.value.count
    }
}
#[doc = topology_doc!(Delta)]
#[pyclass(frozen, module = "middy.topology")]
struct Delta {
    value: topology::Delta,
}
#[pymethods]
impl Delta {
    #[getter]
    #[doc = topology_doc!(Delta.generation)]
    fn generation(&self) -> u64 {
        self.value.generation
    }
    #[getter]
    #[doc = topology_doc!(Delta.added)]
    fn added(&self) -> usize {
        self.value.added
    }
    #[getter]
    #[doc = topology_doc!(Delta.removed)]
    fn removed(&self) -> usize {
        self.value.removed
    }
    #[getter]
    #[doc = topology_doc!(Delta.changes)]
    fn changes(&self) -> Vec<Change> {
        self.value
            .changes
            .iter()
            .map(|v| Change { value: v.clone() })
            .collect()
    }
    #[getter]
    #[doc = topology_doc!(Delta.omitted_changes)]
    fn omitted_changes(&self) -> usize {
        self.value.omitted_changes
    }
}
#[doc = topology_doc!(Report)]
#[pyclass(frozen, module = "middy.topology")]
pub(crate) struct Report {
    pub(crate) value: topology::Report,
}
#[pymethods]
impl Report {
    #[getter]
    #[doc = topology_doc!(Report.generation)]
    fn generation(&self) -> u64 {
        self.value.generation
    }
    #[getter]
    #[doc = topology_doc!(Report.port_count)]
    fn port_count(&self) -> usize {
        self.value.port_count
    }
    #[getter]
    #[doc = topology_doc!(Report.ports)]
    fn ports(&self) -> Vec<PortCount> {
        self.value
            .ports
            .iter()
            .map(|v| PortCount { value: v.clone() })
            .collect()
    }
    #[getter]
    #[doc = topology_doc!(Report.last)]
    fn last(&self) -> Option<Delta> {
        self.value.last.clone().map(|value| Delta { value })
    }
    #[getter]
    #[doc = topology_doc!(Report.history)]
    fn history(&self) -> Vec<Delta> {
        self.value
            .history
            .iter()
            .map(|v| Delta { value: v.clone() })
            .collect()
    }
    #[getter]
    #[doc = topology_doc!(Report.omitted_history)]
    fn omitted_history(&self) -> u64 {
        self.value.omitted_history
    }
    #[getter]
    #[doc = topology_doc!(Report.stopped)]
    fn stopped(&self) -> bool {
        self.value.stopped
    }
    #[getter]
    #[doc = topology_doc!(Report.reason)]
    fn reason(&self) -> Option<&str> {
        self.value.reason.as_deref()
    }
}
#[doc = topology_doc!(Tracker)]
#[pyclass(module = "middy.topology")]
struct Tracker {
    value: topology::Tracker,
}
#[pymethods]
impl Tracker {
    #[new]
    #[pyo3(signature=(*,port_limit=256,detail_limit=128,history_limit=128))]
    fn new(
        #[pyo3(from_py_with=crate::files::limit)] port_limit: usize,
        #[pyo3(from_py_with=crate::files::limit)] detail_limit: usize,
        #[pyo3(from_py_with=crate::files::limit)] history_limit: usize,
    ) -> PyResult<Self> {
        Ok(Self {
            value: topology::Tracker::new(port_limit, detail_limit, history_limit)
                .map_err(error)?,
        })
    }
    #[doc = topology_doc!(Tracker.observe)]
    fn observe(&mut self, ports: Vec<PyRef<'_, Endpoint>>) -> PyResult<Report> {
        Ok(Report {
            value: self
                .value
                .observe(ports.iter().map(|p| p.value.clone()).collect())
                .map_err(error)?,
        })
    }
    #[doc = topology_doc!(Tracker.stop)]
    fn stop(&mut self, reason: &str) {
        self.value.stop(reason);
    }
    #[doc = topology_doc!(Tracker.snapshot)]
    fn snapshot(&self) -> Report {
        Report {
            value: self.value.snapshot(),
        }
    }
}
pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Endpoint>()?;
    module.add_class::<PortCount>()?;
    module.add_class::<Change>()?;
    module.add_class::<Delta>()?;
    module.add_class::<Report>()?;
    module.add_class::<Tracker>()
}
fn error(e: std::io::Error) -> PyErr {
    PyValueError::new_err(e.to_string())
}
