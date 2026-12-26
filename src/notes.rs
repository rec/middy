//! Python pitches, spellings and note observations.
use crate::messages::value_error;
use pyo3::basic::CompareOp;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyInt, PyString};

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
    module.add_class::<Note>()?;
    module.add_function(wrap_pyfunction!(_parse, module)?)?;
    module.add_function(wrap_pyfunction!(_name, module)?)?;
    module.add_class::<Tracker>()?;
    module.add_class::<Report>()?;
    module.add_class::<ChannelState>()?;
    module.add_class::<NoteState>()
}

/// Immutable pitch. Comparisons and hashing use the MIDI number.
#[pyclass(frozen, weakref, module = "middy.notes")]
pub(crate) struct Note {
    value: middy::Note,
}

pub(crate) fn note_value(value: &Bound<'_, PyAny>) -> PyResult<middy::Note> {
    if let Ok(n) = value.cast::<Note>() {
        return Ok(n.get().value.clone());
    }
    if let Ok(s) = value.cast::<PyString>() {
        return middy::Note::new(s.to_str()?).map_err(value_error);
    }
    middy::Note::new(crate::messages::integer(value, "note")?).map_err(value_error)
}

pub(crate) fn intern(py: Python<'_>, value: middy::Note) -> PyResult<Py<Note>> {
    let cache = py.get_type::<Note>().getattr("_cache")?;
    let key = (value.number(), value.name());
    let existing = cache.call_method1("get", (key,))?;
    if !existing.is_none() {
        return Ok(existing.cast_into::<Note>()?.unbind());
    }
    let note = Py::new(py, Note { value })?;
    let v = &note.get().value;
    cache.set_item((v.number(), v.name()), &note)?;
    Ok(note)
}

#[pymethods]
impl Note {
    #[classattr]
    fn _cache(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
        py.import("weakref")?
            .getattr("WeakValueDictionary")?
            .call0()
    }

    #[new]
    fn new(value: &Bound<'_, PyAny>) -> PyResult<Py<Self>> {
        intern(value.py(), note_value(value)?)
    }

    /// MIDI note number from 0 to 127.
    #[getter]
    fn number(&self) -> u8 {
        self.value.number()
    }
    /// Authored spelling, including the written octave.
    #[getter]
    fn name(&self) -> &str {
        self.value.name()
    }
    #[getter]
    fn letter(&self) -> char {
        self.value.letter()
    }
    /// Signed number of semitones away from the natural letter.
    #[getter]
    fn accidental(&self) -> i64 {
        self.value.accidental()
    }
    #[getter]
    fn octave(&self) -> i32 {
        self.value.octave()
    }
    #[getter]
    fn middle_c(&self) -> i64 {
        self.value.middle_c()
    }
    #[getter]
    fn pitch_class(&self) -> u8 {
        self.value.pitch_class()
    }
    fn __int__(&self) -> u8 {
        self.number()
    }
    fn __index__(&self) -> u8 {
        self.number()
    }
    fn __hash__(&self) -> u8 {
        self.number()
    }
    fn __str__(&self) -> String {
        self.value.to_string()
    }
    fn __repr__(&self) -> String {
        if self.middle_c() == middy::notes::NAMER.middle_c() {
            format!("Note('{}')", self.name())
        } else {
            format!(
                "NoteNamer(middle_c={}).parse('{}')",
                self.value.middle_c(),
                self.name()
            )
        }
    }
    fn __richcmp__<'py>(
        &self,
        other: &Bound<'py, PyAny>,
        op: CompareOp,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = other.py();
        let n = PyInt::new(py, self.number());
        if let Ok(v) = other.cast::<Note>() {
            return n.rich_compare(v.get().number(), op);
        }
        if other.get_type().is(py.get_type::<PyInt>()) {
            return n.rich_compare(other, op);
        }
        Ok(py.NotImplemented().into_bound(py))
    }
    fn __add__(&self, other: &Bound<'_, PyAny>) -> PyResult<Py<Self>> {
        self.transpose(other.py(), crate::messages::strict_integer(other)?)
    }
    fn __radd__(&self, other: &Bound<'_, PyAny>) -> PyResult<Py<Self>> {
        self.__add__(other)
    }
    fn __sub__(&self, other: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let py = other.py();
        if let Ok(v) = other.cast::<Note>() {
            return Ok(PyInt::new(py, self.value.distance(&v.get().value))
                .into_any()
                .unbind());
        }
        Ok(self
            .transpose(py, crate::messages::strict_integer(other)?.saturating_neg())?
            .into_any())
    }
    /// Shift by semitones, raising ValueError outside the MIDI range.
    fn transpose(
        &self,
        py: Python<'_>,
        #[pyo3(from_py_with=crate::messages::strict_integer)] semitones: i64,
    ) -> PyResult<Py<Self>> {
        intern(py, self.value.transpose(semitones).map_err(value_error)?)
    }
    fn as_sharp(&self, py: Python<'_>) -> PyResult<Py<Self>> {
        intern(py, self.value.as_sharp())
    }
    fn as_flat(&self, py: Python<'_>) -> PyResult<Py<Self>> {
        intern(py, self.value.as_flat())
    }
    fn ascii(&self, py: Python<'_>) -> PyResult<Py<Self>> {
        intern(py, self.value.ascii())
    }
    fn unicode(&self, py: Python<'_>) -> PyResult<Py<Self>> {
        intern(py, self.value.unicode())
    }
    /// Respell this pitch using the requested letter.
    fn spell(&self, py: Python<'_>, letter: char) -> PyResult<Py<Self>> {
        intern(py, self.value.spell(letter).map_err(value_error)?)
    }
}

#[pyfunction]
fn _parse(py: Python<'_>, name: &str, middle_c: i64) -> PyResult<Py<Note>> {
    let namer = middy::NoteNamer::new(middle_c, false, true).map_err(value_error)?;
    intern(py, namer.parse(name).map_err(value_error)?)
}

#[pyfunction]
fn _name(note: &Note, middle_c: i64, flats: bool, unicode: bool) -> PyResult<String> {
    Ok(middy::NoteNamer::new(middle_c, flats, unicode)
        .map_err(value_error)?
        .name(&note.value))
}
