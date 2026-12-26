use middy::transport;
use pyo3::prelude::*;

use crate::packets::Backend;

#[doc = midi_doc!(ScanStatus)]
#[pyclass(frozen, module = "middy.midi", get_all)]
pub struct ScanStatus {
    #[doc = midi_doc!(ScanStatus.backend)]
    backend: Backend,
    #[doc = midi_doc!(ScanStatus.input)]
    input: bool,
    #[doc = midi_doc!(ScanStatus.worker_program)]
    worker_program: Option<std::path::PathBuf>,
    #[doc = midi_doc!(ScanStatus.worker_args)]
    worker_args: Option<Vec<std::ffi::OsString>>,
    #[doc = midi_doc!(ScanStatus.worker_timeout)]
    worker_timeout: Option<f64>,
    #[doc = midi_doc!(ScanStatus.last_success_age)]
    last_success_age: Option<f64>,
    #[doc = midi_doc!(ScanStatus.error)]
    error: Option<String>,
}
#[pyfunction]
#[doc = midi_doc!(scan_status)]
pub fn scan_status() -> Vec<ScanStatus> {
    middy::midi::scan_status()
        .into_iter()
        .map(|s| {
            let (program, args, timeout) = s.subprocess.map_or((None, None, None), |w| {
                (Some(w.program), Some(w.args), Some(w.timeout.as_secs_f64()))
            });
            ScanStatus {
                backend: Backend::from_native(s.backend),
                input: s.input,
                worker_program: program,
                worker_args: args,
                worker_timeout: timeout,
                last_success_age: s.last_success_age.map(|v| v.as_secs_f64()),
                error: s.error.map(|e| e.to_string()),
            }
        })
        .collect()
}

#[pyfunction]
#[doc = midi_doc!(set_scan_interval)]
pub fn set_scan_interval(
    py: Python<'_>,
    #[pyo3(from_py_with = crate::units::duration)] interval: u64,
) -> PyResult<()> {
    crate::callback::check_blocking_thread()?;
    py.detach(|| middy::midi::set_scan_interval(std::time::Duration::from_nanos(interval)))
        .map_err(|e| crate::errors::transport_error(e, "configure"))
}

#[doc = events_doc!(PortInfo)]
#[pyclass(frozen, module = "middy.events")]
pub struct PortInfo {
    pub value: std::sync::Arc<middy::events::PortInfo>,
}
#[pymethods]
impl PortInfo {
    #[staticmethod]
    #[doc = events_doc!(PortInfo.from_port)]
    fn from_port(port: &Port) -> PyResult<Self> {
        Self::new(port.name.clone(), port.backend, port.backend_id, None)
    }

    #[new]
    #[pyo3(signature=(*,name,backend,backend_id,identity=None))]
    fn new(
        name: String,
        backend: Backend,
        backend_id: u64,
        identity: Option<String>,
    ) -> PyResult<Self> {
        let mut value = middy::events::PortInfo::new(name, backend.native(), backend_id)
            .map_err(crate::files::os_error)?;
        if let Some(identity) = identity {
            if identity.is_empty() {
                return Err(pyo3::exceptions::PyValueError::new_err(
                    "empty port identity",
                ));
            }
            value.identity = identity;
        }
        Ok(Self {
            value: value.into(),
        })
    }
    #[getter]
    #[doc = events_doc!(PortInfo.name)]
    fn name(&self) -> &str {
        &self.value.name
    }
    #[getter]
    #[doc = events_doc!(PortInfo.identity)]
    fn identity(&self) -> &str {
        &self.value.identity
    }
    #[getter]
    #[doc = events_doc!(PortInfo.backend)]
    fn backend(&self) -> Backend {
        Backend::from_native(self.value.backend)
    }
    #[getter]
    #[doc = events_doc!(PortInfo.backend_id)]
    fn backend_id(&self) -> u64 {
        self.value.backend_id
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|p| p.value == self.value)
    }
    fn __repr__(&self) -> String {
        format!(
            "PortInfo(name={:?}, backend={:?}, backend_id={}, identity={:?})",
            self.value.name, self.value.backend, self.value.backend_id, self.value.identity
        )
    }
}

#[pyfunction]
#[pyo3(signature=(ports, pattern, direction))]
pub(crate) fn select_port(
    py: Python<'_>,
    ports: Vec<Py<Port>>,
    pattern: Option<&str>,
    direction: &str,
) -> PyResult<Py<Port>> {
    let names: Vec<_> = ports.iter().map(|p| p.borrow(py).name.clone()).collect();
    let index =
        middy::midi::select_port_index(names.iter().map(String::as_str), pattern).map_err(|e| {
            if pattern.is_none() {
                crate::errors::ConnectError::new_err(format!("No MIDI {direction} ports available"))
            } else {
                pyo3::exceptions::PyValueError::new_err(format!("{e}; expected one {direction}"))
            }
        })?;
    Ok(ports.into_iter().nth(index).expect("selected port index"))
}

#[doc = midi_doc!(Port)]
#[pyclass(frozen, module = "middy.midi")]
pub struct Port {
    pub native: Option<transport::Port>,
    pub owner: String,
    pub snapshot: u64,
    pub index: usize,
    #[doc = midi_doc!(Port.name)]
    #[pyo3(get)]
    pub name: String,
    #[doc = midi_doc!(Port.backend)]
    #[pyo3(get)]
    pub backend: Backend,
    #[doc = midi_doc!(Port.backend_id)]
    #[pyo3(get)]
    pub backend_id: u64,
    pub input: bool,
}

#[pymethods]
impl Port {
    #[staticmethod]
    fn _from_wire(
        owner: String,
        snapshot: u64,
        index: usize,
        name: String,
        backend: Backend,
        backend_id: u64,
        input: bool,
    ) -> Self {
        Self {
            native: None,
            owner,
            snapshot,
            index,
            name,
            backend,
            backend_id,
            input,
        }
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other.extract::<PyRef<'_, Self>>().is_ok_and(|other| {
            self.owner == other.owner
                && self.snapshot == other.snapshot
                && self.index == other.index
                && self.input == other.input
        })
    }
    fn __repr__(&self) -> String {
        format!(
            "Port(name={:?}, backend=Backend.{:?}, backend_id={})",
            self.name, self.backend, self.backend_id
        )
    }
    #[classattr]
    const __hash__: Option<Py<PyAny>> = None;
}

impl Port {
    pub fn new(
        native: transport::Port,
        owner: &str,
        snapshot: u64,
        index: usize,
        input: bool,
    ) -> Self {
        Self {
            name: native.name().into(),
            backend: Backend::from_native(native.backend()),
            backend_id: native.backend_id(),
            native: Some(native),
            owner: owner.into(),
            snapshot,
            index,
            input,
        }
    }
}
