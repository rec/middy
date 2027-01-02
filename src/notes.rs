//! Python pitches, spellings and note observations.
use crate::messages::value_error;
use pyo3::basic::CompareOp;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyInt, PyString};

pub(crate) fn bound(value: &Bound<'_, PyAny>) -> PyResult<u8> {
    Ok(note_value(value)?.number())
}

pub(crate) fn transpose_options(
    value: &str,
    min: u8,
    max: u8,
) -> PyResult<middy::TransposeOptions> {
    use middy::NoteOverflow;
    let overflow = match value {
        "drop" => NoteOverflow::Drop,
        "fail" => NoteOverflow::Fail,
        "fold" => NoteOverflow::Fold,
        "clip" => NoteOverflow::Clip,
        _ => {
            return Err(PyValueError::new_err(
                "overflow must be 'drop', 'fail', 'fold' or 'clip'",
            ))
        }
    };
    overflow.with_range(min, max).map_err(value_error)
}

pub(crate) fn range_error(error: middy::NoteRangeError) -> PyErr {
    crate::errors::NoteRangeError::new_err((error.to_string(), error.number, error.min, error.max))
}

#[doc = notes_doc!(Tracker)]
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
    #[doc = notes_doc!(Tracker.feed)]
    fn feed(&mut self, item: &Bound<'_, PyAny>) -> PyResult<()> {
        if let Ok(d) = item.extract::<PyRef<'_, crate::live::StreamDiagnostic>>() {
            self.value.feed(&d.value)
        } else {
            self.value
                .feed(&crate::event_values::extract_with_profiles(item)?)
        }
        .map_err(|e| PyValueError::new_err(e.to_string()))
    }
    #[doc = notes_doc!(Tracker.invalidate)]
    fn invalidate(&mut self, source: &str) {
        self.value.invalidate(source);
    }
    #[pyo3(signature=(source, *, channel, group=None))]
    #[doc = notes_doc!(Tracker.channel_states)]
    fn channel_states(&self, source: &str, channel: u8, group: Option<u8>) -> Vec<ChannelState> {
        self.value
            .channel_states(source, group, channel)
            .into_iter()
            .map(|value| ChannelState { value })
            .collect()
    }
    #[doc = notes_doc!(Tracker.snapshot)]
    fn snapshot(&self) -> Report {
        Report {
            value: self.value.snapshot(),
        }
    }
}

#[doc = notes_doc!(Report)]
#[pyclass(frozen, module = "middy.notes")]
pub struct Report {
    pub value: middy::notes::Report,
}
#[pymethods]
impl Report {
    #[getter]
    #[doc = notes_doc!(Report.channels)]
    fn channels(&self) -> Vec<ChannelState> {
        self.value
            .channels
            .iter()
            .map(|v| ChannelState { value: v.clone() })
            .collect()
    }
    #[getter]
    #[doc = notes_doc!(Report.omitted_events)]
    fn omitted_events(&self) -> u64 {
        self.value.omitted_events
    }
    #[getter]
    #[doc = notes_doc!(Report.boundaries)]
    fn boundaries(&self) -> u64 {
        self.value.boundaries
    }
}

#[doc = notes_doc!(ChannelState)]
#[pyclass(frozen, module = "middy.notes")]
pub struct ChannelState {
    pub value: middy::notes::ChannelState,
}
#[pymethods]
impl ChannelState {
    #[getter]
    #[doc = notes_doc!(ChannelState.source)]
    fn source(&self) -> &str {
        &self.value.source
    }
    #[getter]
    #[doc = notes_doc!(ChannelState.group)]
    fn group(&self) -> Option<u8> {
        self.value.group
    }
    #[getter]
    #[doc = notes_doc!(ChannelState.channel)]
    fn channel(&self) -> u8 {
        self.value.channel
    }
    #[getter]
    #[doc = notes_doc!(ChannelState.version)]
    fn version(&self) -> u8 {
        self.value.version
    }
    #[getter]
    #[doc = notes_doc!(ChannelState.notes)]
    fn notes(&self) -> Vec<NoteState> {
        self.value
            .notes
            .iter()
            .map(|v| NoteState { value: v.clone() })
            .collect()
    }
    #[getter]
    #[doc = notes_doc!(ChannelState.sustain)]
    fn sustain(&self) -> Option<u32> {
        self.value.sustain
    }
    #[getter]
    #[doc = notes_doc!(ChannelState.sostenuto)]
    fn sostenuto(&self) -> Option<u32> {
        self.value.sostenuto
    }
    #[getter]
    #[doc = notes_doc!(ChannelState.unmatched_releases)]
    fn unmatched_releases(&self) -> u64 {
        self.value.unmatched_releases
    }
    #[getter]
    #[doc = notes_doc!(ChannelState.uncertain)]
    fn uncertain(&self) -> bool {
        self.value.uncertain
    }
}
#[doc = notes_doc!(NoteState)]
#[pyclass(frozen, module = "middy.notes")]
struct NoteState {
    value: middy::notes::NoteState,
}
#[pymethods]
impl NoteState {
    #[getter]
    #[doc = notes_doc!(NoteState.note)]
    fn note(&self, py: Python<'_>) -> PyResult<Py<crate::notes::Note>> {
        crate::notes::intern(py, self.value.note.clone())
    }
    #[getter]
    #[doc = notes_doc!(NoteState.held)]
    fn held(&self) -> u64 {
        self.value.held
    }
    #[getter]
    #[doc = notes_doc!(NoteState.released)]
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

#[doc = notes_doc!(Note)]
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
    // Keep only the bounded set of canonical spellings alive. Arbitrary
    // accidentals and octave conventions still use weak interning below.
    static CANONICAL: [pyo3::sync::PyOnceLock<Py<Note>>; 128] =
        [const { pyo3::sync::PyOnceLock::new() }; 128];
    let number = value.number();
    let slot = &CANONICAL[usize::from(number)];
    let canonical = slot.get_or_try_init(py, || {
        Py::new(
            py,
            Note {
                value: middy::Note::new(number).map_err(value_error)?,
            },
        )
    })?;
    if value.name() == canonical.get().value.name() {
        return Ok(canonical.clone_ref(py));
    }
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

impl Note {
    fn shift(&self, py: Python<'_>, semitones: i64) -> PyResult<Py<Self>> {
        let note = self
            .value
            .transpose_with(semitones, middy::NoteOverflow::Fail)
            .map_err(range_error)?
            .expect("fail never drops a note");
        intern(py, note)
    }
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

    #[getter]
    #[doc = notes_doc!(Note.number)]
    fn number(&self) -> u8 {
        self.value.number()
    }
    #[getter]
    #[doc = notes_doc!(Note.name)]
    fn name(&self) -> &str {
        self.value.name()
    }
    #[getter]
    #[doc = notes_doc!(Note.letter)]
    fn letter(&self) -> char {
        self.value.letter()
    }
    #[getter]
    #[doc = notes_doc!(Note.accidental)]
    fn accidental(&self) -> i64 {
        self.value.accidental()
    }
    #[getter]
    #[doc = notes_doc!(Note.octave)]
    fn octave(&self) -> i32 {
        self.value.octave()
    }
    #[getter]
    #[doc = notes_doc!(Note.middle_c)]
    fn middle_c(&self) -> i64 {
        self.value.middle_c()
    }
    #[getter]
    #[doc = notes_doc!(Note.pitch_class)]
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
        self.shift(other.py(), crate::messages::strict_integer(other)?)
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
            .shift(py, crate::messages::strict_integer(other)?.saturating_neg())?
            .into_any())
    }
    #[doc = notes_doc!(Note.transpose)]
    #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
    fn transpose(
        &self,
        py: Python<'_>,
        #[pyo3(from_py_with=crate::messages::strict_integer)] semitones: i64,
        overflow: &str,
        #[pyo3(from_py_with=crate::notes::bound)] min: u8,
        #[pyo3(from_py_with=crate::notes::bound)] max: u8,
    ) -> PyResult<Option<Py<Self>>> {
        self.value
            .transpose_with(
                semitones,
                crate::notes::transpose_options(overflow, min, max)?,
            )
            .map_err(range_error)?
            .map(|v| intern(py, v))
            .transpose()
    }
    #[doc = notes_doc!(Note.as_sharp)]
    fn as_sharp(&self, py: Python<'_>) -> PyResult<Py<Self>> {
        intern(py, self.value.as_sharp())
    }
    #[doc = notes_doc!(Note.as_flat)]
    fn as_flat(&self, py: Python<'_>) -> PyResult<Py<Self>> {
        intern(py, self.value.as_flat())
    }
    #[doc = notes_doc!(Note.ascii)]
    fn ascii(&self, py: Python<'_>) -> PyResult<Py<Self>> {
        intern(py, self.value.ascii())
    }
    #[doc = notes_doc!(Note.unicode)]
    fn unicode(&self, py: Python<'_>) -> PyResult<Py<Self>> {
        intern(py, self.value.unicode())
    }
    #[doc = notes_doc!(Note.spell)]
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
