//! SMF and Clip bindings and common file value conversions.
use crate::messages;
pub(crate) use crate::streams::{os_error, Stream};
use middy::{clip, smf};
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyOSError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyTuple};
pub fn bytes(value: &Bound<'_, PyAny>, limit: usize) -> PyResult<Vec<u8>> {
    let b = PyBuffer::<u8>::get(value)?;
    if b.dimensions() != 1 {
        return Err(PyTypeError::new_err("expected one-dimensional byte buffer"));
    }
    if b.len_bytes() > limit {
        return Err(PyValueError::new_err("payload limit exceeded"));
    }
    b.to_vec(value.py())
}
pub fn uint(value: &Bound<'_, PyAny>) -> PyResult<u64> {
    if !value.is_exact_instance_of::<pyo3::types::PyInt>() {
        return Err(PyTypeError::new_err("expected a built-in integer"));
    }
    value
        .extract()
        .map_err(|_| PyValueError::new_err("integer must fit unsigned 64 bits"))
}
pub fn limit(value: &Bound<'_, PyAny>) -> PyResult<usize> {
    let n = uint(value)?;
    if n == 0 {
        return Err(PyValueError::new_err("limit must be positive"));
    }
    n.try_into()
        .map_err(|_| PyValueError::new_err("limit exceeds platform size"))
}
macro_rules! frozen{($name:ident;$($field:ident),*;{$($method:item)*})=>{
#[pymethods]impl $name{$($method)*
fn __eq__(&self,other:&Bound<'_,PyAny>)->bool{other.extract::<PyRef<'_,Self>>().is_ok_and(|v|self.value==v.value)}
fn __hash__(&self)->u64{crate::tuning::hash(&self.value)}
fn __repr__(slf:PyRef<'_,Self>)->PyResult<String>{let py=slf.py();crate::tuning::render(slf.into_pyobject(py)?.as_any(),stringify!($name),&[$(stringify!($field)),*])}
#[pyo3(signature=(**changes))]#[doc = fields_doc!(replace)] fn replace<'py>(slf:PyRef<'py,Self>,changes:Option<&Bound<'py,PyDict>>)->PyResult<Bound<'py,PyAny>>{let py=slf.py();crate::tuning::replacement(slf.into_pyobject(py)?.as_any(),&[$(stringify!($field)),*],changes)}
#[classattr]fn __match_args__(py:Python<'_>)->PyResult<Bound<'_,PyTuple>>{let f:&[&str]=&[$(stringify!($field)),*];PyTuple::new(py,f)}
}};}

pub(crate) use frozen;
#[doc = smf_doc!(Header)]
#[pyclass(frozen, module = "middy.smf")]
pub struct Header {
    pub(crate) value: smf::Header,
}
frozen!(Header; format,tracks,division,extra; {
    #[new]
    #[pyo3(signature=(*,format,tracks,division,extra=None))]
    fn new(
        format: &Bound<'_, PyAny>,
        tracks: &Bound<'_, PyAny>,
        division: &Bound<'_, PyAny>,
        extra: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        Ok(Self {
            value: smf::Header::new(
                uint(format)?
                    .try_into()
                    .map_err(|_| PyValueError::new_err("format out of range"))?,
                uint(tracks)?
                    .try_into()
                    .map_err(|_| PyValueError::new_err("tracks out of range"))?,
                uint(division)?
                    .try_into()
                    .map_err(|_| PyValueError::new_err("division out of range"))?,
                extra
                    .map(|v| bytes(v, usize::MAX))
                    .transpose()?
                    .unwrap_or_default(),
            )
            .map_err(|e| PyValueError::new_err(e.to_string()))?,
        })
    }
    #[getter]
    #[doc = smf_doc!(Header.format)]
    fn format(&self) -> u8 {
        self.value.format()
    }
    #[getter]
    #[doc = smf_doc!(Header.tracks)]
    fn tracks(&self) -> u16 {
        self.value.tracks()
    }
    #[getter]
    #[doc = smf_doc!(Header.division)]
    fn division(&self) -> u16 {
        self.value.division()
    }
    #[getter]
    #[doc = smf_doc!(Header.extra)]
    fn extra<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, self.value.extra())
    }
});
#[doc = smf_doc!(Meta)]
#[pyclass(frozen, module = "middy.smf")]
pub struct Meta {
    value: (u8, Vec<u8>),
}
frozen!(Meta; kind,data; {
    #[new]
    #[pyo3(signature=(*,kind,data))]
    fn new(kind: &Bound<'_, PyAny>, data: &Bound<'_, PyAny>) -> PyResult<Self> {
        let kind = uint(kind)?
            .try_into()
            .map_err(|_| PyValueError::new_err("meta kind out of range"))?;
        let data = bytes(data, usize::MAX)?;
        smf::validate_meta(kind, &data, 0).map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(Self {
            value: (kind, data),
        })
    }
    #[getter]
    #[doc = smf_doc!(Meta.kind)]
    fn kind(&self) -> u8 {
        self.value.0
    }
    #[getter]
    #[doc = smf_doc!(Meta.data)]
    fn data<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.value.1)
    }
});
#[doc = smf_doc!(SysExFragment)]
#[pyclass(frozen, module = "middy.smf")]
pub struct SysExFragment {
    value: (u8, Vec<u8>),
}
frozen!(SysExFragment; status,data; {
    #[new]
    #[pyo3(signature=(*,status,data))]
    fn new(status: &Bound<'_, PyAny>, data: &Bound<'_, PyAny>) -> PyResult<Self> {
        let status = uint(status)?;
        if status != 240 && status != 247 {
            return Err(PyValueError::new_err("status must be F0 or F7"));
        }
        Ok(Self {
            value: (status as u8, bytes(data, usize::MAX)?),
        })
    }
    #[getter]
    #[doc = smf_doc!(SysExFragment.status)]
    fn status(&self) -> u8 {
        self.value.0
    }
    #[getter]
    #[doc = smf_doc!(SysExFragment.data)]
    fn data<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.value.1)
    }
});
#[doc = smf_doc!(UnknownChunk)]
#[pyclass(frozen, module = "middy.smf")]
pub struct UnknownChunk {
    value: ([u8; 4], Vec<u8>),
}
frozen!(UnknownChunk; id,data; {
    #[new]
    #[pyo3(signature=(*,id,data))]
    fn new(id: &Bound<'_, PyAny>, data: &Bound<'_, PyAny>) -> PyResult<Self> {
        let id = bytes(id, 4)?
            .try_into()
            .map_err(|_| PyValueError::new_err("chunk id must be four bytes"))?;
        if id == *b"MThd" || id == *b"MTrk" {
            return Err(PyValueError::new_err("known chunk ID"));
        }
        Ok(Self {
            value: (id, bytes(data, usize::MAX)?),
        })
    }
    #[getter]
    #[doc = smf_doc!(UnknownChunk.id)]
    fn id<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.value.0)
    }
    #[getter]
    #[doc = smf_doc!(UnknownChunk.data)]
    fn data<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.value.1)
    }
});
#[doc = smf_doc!(Event)]
#[pyclass(frozen, module = "middy.smf")]
pub struct Event {
    pub value: smf::Event,
}
frozen!(Event; track,tick,record; {
    #[new]
    #[pyo3(signature=(*,track,tick,record))]
    fn new(
        track: &Bound<'_, PyAny>,
        tick: &Bound<'_, PyAny>,
        record: &Bound<'_, PyAny>,
    ) -> PyResult<Self> {
        Ok(Self {
            value: smf::Event {
                track: uint(track)?
                    .try_into()
                    .map_err(|_| PyValueError::new_err("track out of range"))?,
                tick: uint(&crate::units::field(tick, "tick")?)?,
                record: extract_record(record)?,
            },
        })
    }
    #[getter]
    #[doc = smf_doc!(Event.track)]
    fn track(&self) -> u16 {
        self.value.track
    }
    #[getter]
    #[doc = smf_doc!(Event.tick)]
    fn tick(&self) -> u64 {
        self.value.tick
    }
    #[getter]
    #[doc = smf_doc!(Event.record)]
    fn record(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        record_python(py, self.value.record.clone())
    }
    #[getter]
    #[doc = smf_doc!(Event.channel)]
    fn channel(&self) -> Option<u8> {
        self.value.channel()
    }
    #[doc = smf_doc!(Event.transpose)]
    #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
    fn transpose(&self, #[pyo3(from_py_with=crate::units::semitones)] semitones: i64, overflow: &str,
        #[pyo3(from_py_with=crate::notes::bound)] min: u8, #[pyo3(from_py_with=crate::notes::bound)] max: u8) -> PyResult<Option<Self>> {
        Ok(self.value.clone().transpose_with(semitones, crate::notes::transpose_options(overflow, min, max)?)
            .map_err(crate::notes::range_error)?.map(|value| Self { value }))
    }
});
fn extract_record(v: &Bound<'_, PyAny>) -> PyResult<smf::Record> {
    if let Ok(v) = v.extract::<PyRef<'_, Meta>>() {
        return Ok(smf::Record::Meta {
            kind: v.value.0,
            data: v.value.1.clone(),
        });
    }
    if let Ok(v) = v.extract::<PyRef<'_, SysExFragment>>() {
        return Ok(smf::Record::SysEx {
            status: v.value.0,
            data: v.value.1.clone(),
        });
    }
    if let Ok(v) = v.extract::<PyRef<'_, UnknownChunk>>() {
        return Ok(smf::Record::Chunk {
            id: v.value.0,
            data: v.value.1.clone(),
        });
    }
    Ok(smf::Record::Message(messages::extract_message(v)?))
}
fn record_python(py: Python<'_>, r: smf::Record) -> PyResult<Py<PyAny>> {
    match r {
        smf::Record::Message(v) => messages::to_python(py, v),
        smf::Record::Meta { kind, data } => Ok(Py::new(
            py,
            Meta {
                value: (kind, data),
            },
        )?
        .into_any()),
        smf::Record::SysEx { status, data } => Ok(Py::new(
            py,
            SysExFragment {
                value: (status, data),
            },
        )?
        .into_any()),
        smf::Record::Chunk { id, data } => {
            Ok(Py::new(py, UnknownChunk { value: (id, data) })?.into_any())
        }
    }
}
#[doc = smf_doc!(Reader)]
#[pyclass(module = "middy.smf")]
struct Reader {
    value: Option<smf::Reader<Stream>>,
}
#[pymethods]
impl Reader {
    #[new]
    #[pyo3(signature=(source,*,payload_limit=middy::files::DEFAULT_PAYLOAD_LIMIT))]
    fn new(
        source: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
    ) -> PyResult<Self> {
        Ok(Self {
            value: Some(smf::Reader::new(Stream::input(source)?, payload_limit).map_err(os_error)?),
        })
    }
    #[getter]
    #[doc = smf_doc!(Reader.header)]
    fn header(&self) -> PyResult<Header> {
        Ok(Header {
            value: self.value.as_ref().ok_or_else(closed)?.header.clone(),
        })
    }
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }
    fn __next__(&mut self, py: Python<'_>) -> PyResult<Option<Event>> {
        let value = self.value.as_mut().ok_or_else(closed)?;
        py.detach(|| value.next().transpose())
            .map(|v| v.map(|value| Event { value }))
            .map_err(os_error)
    }
    fn __enter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        slf.value.as_ref().ok_or_else(closed)?;
        Ok(slf)
    }
    fn __exit__(
        &mut self,
        _kind: &Bound<'_, PyAny>,
        _error: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) {
        self.close();
    }
    #[doc = smf_doc!(Reader.close)]
    fn close(&mut self) {
        self.value = None;
    }
}
#[doc = smf_doc!(Writer)]
#[pyclass(module = "middy.smf")]
struct Writer {
    value: Option<smf::Writer<Stream>>,
}
#[pymethods]
impl Writer {
    #[new]
    #[pyo3(signature=(destination,*,header,overwrite=false,payload_limit=middy::files::DEFAULT_PAYLOAD_LIMIT))]
    fn new(
        destination: &Bound<'_, PyAny>,
        header: PyRef<'_, Header>,
        #[pyo3(from_py_with=crate::ump::boolean)] overwrite: bool,
        #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
    ) -> PyResult<Self> {
        header
            .value
            .encoded_length(payload_limit)
            .map_err(os_error)?;
        Ok(Self {
            value: Some(
                smf::Writer::new(
                    Stream::output(destination, overwrite)?.buffered(),
                    header.value.clone(),
                    payload_limit,
                )
                .map_err(os_error)?,
            ),
        })
    }
    #[doc = smf_doc!(Writer.write)]
    fn write(&mut self, py: Python<'_>, event: PyRef<'_, Event>) -> PyResult<()> {
        let event = event.value.clone();
        let value = self.value.as_mut().ok_or_else(closed)?;
        py.detach(|| value.write(&event)).map_err(os_error)
    }
    #[doc = smf_doc!(Writer.finish)]
    fn finish(&mut self, py: Python<'_>) -> PyResult<()> {
        let value = self.value.as_mut().ok_or_else(closed)?;
        py.detach(|| value.finish()).map_err(os_error)?;
        self.value = None;
        Ok(())
    }
}
pub fn closed() -> PyErr {
    PyValueError::new_err("file codec is closed")
}

#[doc = clip_doc!(Entry)]
#[pyclass(name = "Entry", frozen, module = "middy.clip")]
pub(crate) struct ClipEntry {
    pub(crate) value: clip::Entry,
}
#[pymethods]
impl ClipEntry {
    #[new]
    #[pyo3(signature=(*,tick,in_sequence,message))]
    fn new(
        tick: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=crate::ump::boolean)] in_sequence: bool,
        message: &Bound<'_, PyAny>,
    ) -> PyResult<Self> {
        let tick = tick
            .map(|value| uint(&crate::units::normalize(value, "tick", "integer")?))
            .transpose()?;
        let message = crate::event_values::extract(message)?;
        Ok(Self {
            value: clip::Entry::new(tick, in_sequence, message)
                .map_err(|error| PyValueError::new_err(error.to_string()))?,
        })
    }
    #[getter]
    #[doc = clip_doc!(Entry.tick)]
    fn tick(&self) -> Option<u64> {
        self.value.tick()
    }
    #[getter]
    #[doc = clip_doc!(Entry.in_sequence)]
    fn in_sequence(&self) -> bool {
        self.value.in_sequence()
    }
    #[getter]
    #[doc = clip_doc!(Entry.message)]
    fn message(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        crate::event_values::to_python(py, self.value.message().clone())
    }
}
#[doc = clip_doc!(Reader)]
#[pyclass(name = "Reader", module = "middy.clip")]
struct ClipReader {
    value: Option<ClipReaderState>,
    started: bool,
    complete: bool,
    failure: Option<String>,
}
enum ClipReaderState {
    Entries(clip::Reader<Stream>),
    Timed(clip::TimedMessages<Stream>),
}
impl ClipReader {
    fn entries(&self) -> PyResult<()> {
        match self.value.as_ref().ok_or_else(closed)? {
            ClipReaderState::Entries(_) => Ok(()),
            ClipReaderState::Timed(_) => Err(PyValueError::new_err(
                "iterate the selected view instead of Reader",
            )),
        }
    }
    fn timed_reader(&self) -> PyResult<&clip::TimedMessages<Stream>> {
        match self.value.as_ref() {
            Some(ClipReaderState::Timed(reader)) => Ok(reader),
            _ => Err(closed()),
        }
    }
}
#[pymethods]
impl ClipReader {
    #[new]
    #[pyo3(signature=(source,*,preserve_unknown=false))]
    fn new(
        source: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::ump::boolean)] preserve_unknown: bool,
    ) -> PyResult<Self> {
        Ok(Self {
            value: Some(ClipReaderState::Entries(
                clip::Reader::new(Stream::input(source)?, preserve_unknown).map_err(os_error)?,
            )),
            started: false,
            complete: false,
            failure: None,
        })
    }
    fn __iter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        slf.entries()?;
        Ok(slf)
    }
    fn __next__(&mut self, py: Python<'_>) -> PyResult<Option<ClipEntry>> {
        self.entries()?;
        self.started = true;
        let Some(ClipReaderState::Entries(value)) = &mut self.value else {
            unreachable!()
        };
        py.detach(|| value.next().transpose())
            .map_err(os_error)
            .map(|v| v.map(|value| ClipEntry { value }))
    }
    #[pyo3(signature=(*,stream,include_configuration=false))]
    #[doc = clip_doc!(Reader.timed)]
    fn timed(
        mut slf: PyRefMut<'_, Self>,
        py: Python<'_>,
        stream: String,
        #[pyo3(from_py_with=crate::ump::boolean)] include_configuration: bool,
    ) -> PyResult<ClipTimedMessages> {
        slf.value.as_ref().ok_or_else(closed)?;
        if slf.started || !matches!(slf.value, Some(ClipReaderState::Entries(_))) {
            return Err(PyValueError::new_err(
                "select a reading mode before iteration starts; a mode is already selected",
            ));
        }
        if stream.is_empty() {
            return Err(PyOSError::new_err("byte 0: empty source"));
        }
        let Some(ClipReaderState::Entries(reader)) = slf.value.take() else {
            unreachable!()
        };
        let view = py
            .detach(|| reader.timed(stream, include_configuration))
            .map_err(os_error)?;
        slf.value = Some(ClipReaderState::Timed(view));
        Ok(ClipTimedMessages { owner: slf.into() })
    }
    fn __enter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        slf.value.as_ref().ok_or_else(closed)?;
        Ok(slf)
    }
    fn __exit__(
        &mut self,
        _kind: &Bound<'_, PyAny>,
        _error: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) {
        self.close();
    }
    #[doc = clip_doc!(Reader.close)]
    fn close(&mut self) {
        self.value = None;
    }
}
#[doc = clip_doc!(TimedMessages)]
#[pyclass(name = "TimedMessages", module = "middy.clip")]
struct ClipTimedMessages {
    owner: Py<ClipReader>,
}
#[pymethods]
impl ClipTimedMessages {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let mut owner = self.owner.try_borrow_mut(py)?;
        let Some(ClipReaderState::Timed(reader)) = &mut owner.value else {
            return Err(closed());
        };
        let result = py.detach(|| reader.next().transpose());
        let complete = reader.complete();
        let failure = reader.failure().map(str::to_owned);
        owner.complete = complete;
        owner.failure = failure;
        result
            .map_err(os_error)?
            .map(|item| crate::live::item(py, item))
            .transpose()
    }
    #[getter]
    #[doc = files_doc!(TimedMessages.clock)]
    fn clock(&self, py: Python<'_>) -> PyResult<crate::packets::Clock> {
        let owner = self.owner.try_borrow(py)?;
        Ok(crate::packets::Clock {
            value: owner.timed_reader()?.clock().clone(),
        })
    }
    #[getter]
    #[doc = files_doc!(TimedMessages.origin)]
    fn origin(&self, py: Python<'_>) -> PyResult<crate::event_values::Timestamp> {
        let owner = self.owner.try_borrow(py)?;
        Ok(crate::event_values::Timestamp {
            value: owner.timed_reader()?.origin(),
        })
    }
    #[getter]
    #[doc = files_doc!(TimedMessages.complete)]
    fn complete(&self, py: Python<'_>) -> PyResult<bool> {
        Ok(self.owner.try_borrow(py)?.complete)
    }
    #[getter]
    #[doc = files_doc!(TimedMessages.failure)]
    fn failure(&self, py: Python<'_>) -> PyResult<Option<String>> {
        Ok(self.owner.try_borrow(py)?.failure.clone())
    }
}
#[doc = clip_doc!(Writer)]
#[pyclass(name = "Writer", module = "middy.clip")]
struct ClipWriter {
    value: Option<clip::Writer<Stream>>,
}
#[pymethods]
impl ClipWriter {
    #[new]
    #[pyo3(signature=(destination,*,overwrite=false))]
    fn new(
        destination: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::ump::boolean)] overwrite: bool,
    ) -> PyResult<Self> {
        Ok(Self {
            value: Some(
                clip::Writer::new(Stream::output(destination, overwrite)?).map_err(os_error)?,
            ),
        })
    }
    #[doc = clip_doc!(Writer.write)]
    fn write(&mut self, py: Python<'_>, message: &Bound<'_, PyAny>) -> PyResult<()> {
        let message = crate::event_values::extract(message)?;
        let value = self.value.as_mut().ok_or_else(closed)?;
        py.detach(|| value.write(&message)).map_err(os_error)
    }
    #[doc = clip_doc!(Writer.finish)]
    fn finish(&mut self, py: Python<'_>) -> PyResult<()> {
        let value = self.value.as_mut().ok_or_else(closed)?;
        py.detach(|| value.finish()).map_err(os_error)?;
        self.value = None;
        Ok(())
    }
}
#[pyfunction]
#[pyo3(signature=(kind,data,*,offset=0))]
#[doc = smf_doc!(validate_meta)]
fn validate_meta(
    kind: &Bound<'_, PyAny>,
    data: &Bound<'_, PyAny>,
    #[pyo3(from_py_with=crate::units::byte_offset)] offset: u64,
) -> PyResult<()> {
    let kind = u8::try_from(uint(kind)?).map_err(|_| PyValueError::new_err("kind exceeds u8"))?;
    smf::validate_meta(kind, &bytes(data, usize::MAX)?, offset).map_err(os_error)
}
pub fn register_smf(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(validate_meta, m)?)?;
    m.add_class::<Header>()?;
    m.add_class::<Meta>()?;
    m.add_class::<SysExFragment>()?;
    m.add_class::<UnknownChunk>()?;
    m.add_class::<Event>()?;
    m.add_class::<Reader>()?;
    m.add_class::<Writer>()
}
pub fn register_clip(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("Entry", m.py().get_type::<ClipEntry>())?;
    m.add("Reader", m.py().get_type::<ClipReader>())?;
    m.add_class::<ClipTimedMessages>()?;
    m.add("Writer", m.py().get_type::<ClipWriter>())
}
