//! Python values over the shared, caller-driven note observer.
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

fn integer(value: &Bound<'_, PyAny>) -> PyResult<i64> {
    crate::files::uint(value)?
        .try_into()
        .map_err(|_| PyValueError::new_err("integer out of range"))
}

#[pyfunction(signature=(note, *, middle_c=4))]
fn name(
    #[pyo3(from_py_with=integer)] note: i64,
    #[pyo3(from_py_with=integer)] middle_c: i64,
) -> PyResult<String> {
    middy::notes::name(note, Some(middle_c)).map_err(|e| PyValueError::new_err(e.to_string()))
}

#[pyfunction(signature=(name, *, middle_c=4))]
fn number(name: &str, #[pyo3(from_py_with=integer)] middle_c: i64) -> PyResult<u8> {
    middy::notes::number(name, Some(middle_c)).map_err(|e| PyValueError::new_err(e.to_string()))
}

#[pyclass(module = "middy.notes")]
struct Tracker {
    value: middy::notes::Tracker,
}
#[pymethods]
impl Tracker {
    #[new]
    #[pyo3(signature=(*,detail_limit=128))]
    fn new(#[pyo3(from_py_with=crate::files::limit)] detail_limit: usize) -> PyResult<Self> {
        Ok(Self {
            value: middy::notes::Tracker::new(detail_limit)?,
        })
    }
    fn feed(&mut self, item: &Bound<'_, PyAny>) -> PyResult<()> {
        if let Ok(d) = item.extract::<PyRef<'_, crate::live::StreamDiagnostic>>() {
            self.value.feed(&d.value)
        } else {
            self.value
                .feed(&crate::event_values::extract_with_profiles(item)?)
        }
        .map_err(|e| PyValueError::new_err(e.to_string()))
    }
    fn invalidate(&mut self, source: &str) {
        self.value.invalidate(source);
    }
    #[pyo3(signature=(source, *, channel, group=None))]
    fn channel_states(&self, source: &str, channel: u8, group: Option<u8>) -> Vec<ChannelState> {
        self.value
            .channel_states(source, group, channel)
            .into_iter()
            .map(|value| ChannelState { value })
            .collect()
    }
    fn snapshot(&self) -> Report {
        Report {
            value: self.value.snapshot(),
        }
    }
}

#[pyclass(frozen, module = "middy.notes")]
pub struct Report {
    pub value: middy::notes::Report,
}
#[pymethods]
impl Report {
    #[getter]
    fn channels(&self) -> Vec<ChannelState> {
        self.value
            .channels
            .iter()
            .map(|v| ChannelState { value: v.clone() })
            .collect()
    }
    #[getter]
    fn omitted_events(&self) -> u64 {
        self.value.omitted_events
    }
    #[getter]
    fn boundaries(&self) -> u64 {
        self.value.boundaries
    }
}

#[pyclass(frozen, module = "middy.notes")]
pub struct ChannelState {
    pub value: middy::notes::ChannelState,
}
#[pymethods]
impl ChannelState {
    #[getter]
    fn source(&self) -> &str {
        &self.value.source
    }
    #[getter]
    fn group(&self) -> Option<u8> {
        self.value.group
    }
    #[getter]
    fn channel(&self) -> u8 {
        self.value.channel
    }
    #[getter]
    fn version(&self) -> u8 {
        self.value.version
    }
    #[getter]
    fn notes(&self) -> Vec<NoteState> {
        self.value
            .notes
            .iter()
            .map(|v| NoteState { value: v.clone() })
            .collect()
    }
    #[getter]
    fn sustain(&self) -> Option<u32> {
        self.value.sustain
    }
    #[getter]
    fn sostenuto(&self) -> Option<u32> {
        self.value.sostenuto
    }
    #[getter]
    fn unmatched_releases(&self) -> u64 {
        self.value.unmatched_releases
    }
    #[getter]
    fn uncertain(&self) -> bool {
        self.value.uncertain
    }
}
#[pyclass(frozen, module = "middy.notes")]
struct NoteState {
    value: middy::notes::NoteState,
}
#[pymethods]
impl NoteState {
    #[getter]
    fn note(&self) -> u8 {
        self.value.note
    }
    #[getter]
    fn held(&self) -> u64 {
        self.value.held
    }
    #[getter]
    fn released(&self) -> u64 {
        self.value.released
    }
}

pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(name, module)?)?;
    module.add_function(wrap_pyfunction!(number, module)?)?;
    module.add_class::<Tracker>()?;
    module.add_class::<Report>()?;
    module.add_class::<ChannelState>()?;
    module.add_class::<NoteState>()
}
