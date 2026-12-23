//! Immutable Python transport values; no native client initialization.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use middy::transport;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyInt, PyList, PyTuple};

#[pyclass(eq, frozen, from_py_object, module = "middy.midi")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Encoding {
    Midi1Bytes,
    Ump,
}

#[pyclass(eq, frozen, from_py_object, module = "middy.midi")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Backend {
    CoreMidi,
    CoreMidiUmp,
    AlsaSeq,
    AlsaSeqUmp,
    AlsaRaw,
    AlsaRawUmp,
    WinMm,
    WindowsMidiServices,
}

#[pyclass(eq, frozen, from_py_object, module = "middy.midi")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimestampMode {
    Absolute,
    Off,
}

#[pyclass(frozen, module = "middy.midi")]
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct UmpPacket {
    pub words: Vec<u32>,
}

#[pymethods]
impl UmpPacket {
    #[new]
    #[pyo3(signature = (*, words))]
    fn new(words: &Bound<'_, PyAny>) -> PyResult<Self> {
        if !words.is_instance_of::<PyTuple>() && !words.is_instance_of::<PyList>() {
            return Err(PyTypeError::new_err(
                "words must be a list or tuple of integers",
            ));
        }
        let mut owned = Vec::new();
        for word in words.try_iter()? {
            let word = word?;
            if !word.is_exact_instance_of::<PyInt>() {
                return Err(PyTypeError::new_err("UMP words must be built-in integers"));
            }
            owned.push(
                word.extract::<u32>()
                    .map_err(|_| PyValueError::new_err("UMP words must be in 0..4294967295"))?,
            );
        }
        Ok(Self { words: owned })
    }
    #[getter]
    fn words<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, &self.words)
    }
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("UmpPacket(words={})", self.words(py)?.repr()?))
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|other| self.words == other.words)
    }
    fn __hash__(&self) -> u64 {
        value_hash(self)
    }
}

#[pyclass(frozen, module = "middy.events")]
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Clock {
    pub value: middy::events::Clock,
}
impl Clock {
    pub fn native(identity: String, backend: Backend, mode: TimestampMode) -> Self {
        Self {
            value: middy::events::Clock::new(
                identity,
                1,
                1_000_000_000,
                if mode == TimestampMode::Off {
                    "disabled"
                } else {
                    "backend_absolute"
                }
                .into(),
                None,
            )
            .expect("native clock identity and unit")
            .with_transport(backend.native() as i32, mode != TimestampMode::Off),
        }
    }
}
#[pymethods]
impl Clock {
    #[new]
    #[pyo3(signature=(*,identity,backend=None,mode=None,tick_numerator=1,tick_denominator=1_000_000_000,origin=None,resolution_ticks=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        identity: String,
        backend: Option<Backend>,
        mode: Option<TimestampMode>,
        #[pyo3(from_py_with=crate::files::uint)] tick_numerator: u64,
        #[pyo3(from_py_with=crate::files::uint)] tick_denominator: u64,
        origin: Option<String>,
        resolution_ticks: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        if backend.is_some() != mode.is_some() {
            return Err(PyValueError::new_err(
                "backend and mode must both be supplied or both omitted",
            ));
        }
        let origin = origin.unwrap_or_else(|| {
            if mode == Some(TimestampMode::Off) {
                "disabled"
            } else if backend.is_some() {
                "backend_absolute"
            } else {
                "unspecified"
            }
            .into()
        });
        let mut value = middy::events::Clock::new(
            identity,
            tick_numerator,
            tick_denominator,
            origin,
            resolution_ticks
                .map(|v| crate::files::uint(&crate::units::field(v, "resolution_ticks")?))
                .transpose()?,
        )
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
        if let (Some(b), Some(m)) = (backend, mode) {
            value = value.with_transport(b.native() as i32, m != TimestampMode::Off);
        }
        Ok(Self { value })
    }
    #[getter]
    fn identity(&self) -> &str {
        self.value.identity()
    }
    #[getter]
    fn backend(&self) -> PyResult<Option<Backend>> {
        self.value
            .backend()
            .map(|b| match b {
                1 => Ok(Backend::CoreMidi),
                2 => Ok(Backend::AlsaSeq),
                3 => Ok(Backend::AlsaRaw),
                5 => Ok(Backend::WinMm),
                4096 => Ok(Backend::AlsaRawUmp),
                4097 => Ok(Backend::AlsaSeqUmp),
                4098 => Ok(Backend::CoreMidiUmp),
                4099 => Ok(Backend::WindowsMidiServices),
                _ => Err(PyValueError::new_err("unknown saved native backend")),
            })
            .transpose()
    }
    #[getter]
    fn mode(&self) -> Option<TimestampMode> {
        self.value.mode().map(|m| {
            if m {
                TimestampMode::Absolute
            } else {
                TimestampMode::Off
            }
        })
    }
    #[getter]
    fn tick_numerator(&self) -> u64 {
        self.value.numerator()
    }
    #[getter]
    fn tick_denominator(&self) -> u64 {
        self.value.denominator()
    }
    #[getter]
    fn origin(&self) -> &str {
        self.value.origin()
    }
    #[getter]
    fn resolution_ticks(&self) -> Option<u64> {
        self.value.resolution_ticks()
    }
    #[getter]
    fn resolution_ns(&self) -> Option<u64> {
        let n = u128::from(self.value.resolution_ticks()?)
            .checked_mul(u128::from(self.value.numerator()))?
            .checked_mul(1_000_000_000)?;
        let d = u128::from(self.value.denominator());
        if n % d == 0 {
            (n / d).try_into().ok()
        } else {
            None
        }
    }
    fn __repr__(&self) -> String {
        format!("Clock(identity={:?}, tick_numerator={}, tick_denominator={}, origin={:?}, resolution_ticks={:?})",self.value.identity(),self.value.numerator(),self.value.denominator(),self.value.origin(),self.value.resolution_ticks())
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| self.value == v.value)
    }
    fn __hash__(&self) -> u64 {
        value_hash(self)
    }
}

#[pyclass(frozen, module = "middy.events")]
#[derive(Clone)]
pub struct ReceivedPacket {
    #[pyo3(get)]
    pub sequence: Option<u64>,
    #[pyo3(get)]
    pub timestamp_ns: Option<i64>,
    pub clock: Clock,
    pub packet: transport::Packet,
}

#[pymethods]
impl ReceivedPacket {
    #[new]
    #[pyo3(signature = (*, timestamp_ns, clock, packet, sequence=None))]
    fn new(
        timestamp_ns: &Bound<'_, PyAny>,
        clock: PyRef<'_, Clock>,
        packet: &Bound<'_, PyAny>,
        sequence: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let timestamp_ns = crate::units::normalize(timestamp_ns, "nanosecond", "integer")?;
        let timestamp_ns = if timestamp_ns.is_none() {
            None
        } else {
            if !timestamp_ns.is_exact_instance_of::<PyInt>() {
                return Err(PyTypeError::new_err(
                    "timestamp_ns must be a built-in integer or None",
                ));
            }
            Some(timestamp_ns.extract::<i64>().map_err(|_| {
                PyValueError::new_err("timestamp_ns must fit a signed 64-bit integer")
            })?)
        };
        if clock.value.numerator() != 1
            || clock.value.denominator() != 1_000_000_000
            || clock.value.backend().is_none()
        {
            return Err(PyValueError::new_err("ReceivedPacket requires a native nanosecond clock; use Timestamp for general clocks"));
        }
        if clock.value.mode() == Some(false) && timestamp_ns.is_some() {
            return Err(PyValueError::new_err("disabled timestamps must be None"));
        }
        Ok(Self {
            timestamp_ns,
            sequence: sequence.map(crate::files::uint).transpose()?,
            clock: clock.clone(),
            packet: extract_packet(packet)?,
        })
    }
    #[getter]
    fn clock(&self) -> Clock {
        self.clock.clone()
    }
    #[getter]
    fn packet(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        match &self.packet {
            transport::Packet::Bytes(bytes) => Ok(PyBytes::new(py, bytes).into_any().unbind()),
            transport::Packet::Ump(words) => Ok(Py::new(
                py,
                UmpPacket {
                    words: words.clone(),
                },
            )?
            .into_any()),
        }
    }
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "ReceivedPacket(timestamp_ns={}, clock={}, packet={})",
            self.timestamp_ns
                .map_or_else(|| "None".into(), |n| n.to_string()),
            self.clock.__repr__(),
            self.packet(py)?.bind(py).repr()?
        ))
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other.extract::<PyRef<'_, Self>>().is_ok_and(|other| {
            self.sequence == other.sequence
                && self.timestamp_ns == other.timestamp_ns
                && self.clock == other.clock
                && self.packet == other.packet
        })
    }
    fn __hash__(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        self.timestamp_ns.hash(&mut hash);
        self.sequence.hash(&mut hash);
        self.clock.hash(&mut hash);
        match &self.packet {
            transport::Packet::Bytes(b) => {
                0_u8.hash(&mut hash);
                b.hash(&mut hash);
            }
            transport::Packet::Ump(w) => {
                1_u8.hash(&mut hash);
                w.hash(&mut hash);
            }
        }
        hash.finish()
    }
}

pub fn extract_packet(value: &Bound<'_, PyAny>) -> PyResult<transport::Packet> {
    if let Ok(packet) = value.extract::<PyRef<'_, UmpPacket>>() {
        return Ok(transport::Packet::Ump(packet.words.clone()));
    }
    let buffer = PyBuffer::<u8>::get(value)?;
    if buffer.dimensions() != 1 || buffer.item_size() != 1 {
        return Err(PyTypeError::new_err(
            "packet must be a one-dimensional unsigned-byte buffer or UmpPacket",
        ));
    }
    Ok(transport::Packet::Bytes(buffer.to_vec(value.py())?))
}

impl Encoding {
    pub fn native(self) -> transport::Encoding {
        match self {
            Self::Midi1Bytes => transport::Encoding::Midi1Bytes,
            Self::Ump => transport::Encoding::Ump,
        }
    }
}
impl From<transport::Encoding> for Encoding {
    fn from(value: transport::Encoding) -> Self {
        match value {
            transport::Encoding::Midi1Bytes => Self::Midi1Bytes,
            transport::Encoding::Ump => Self::Ump,
        }
    }
}
impl TimestampMode {
    pub fn native(self) -> transport::TimestampMode {
        match self {
            Self::Absolute => transport::TimestampMode::Absolute,
            Self::Off => transport::TimestampMode::Off,
        }
    }
}
impl Backend {
    pub fn native(self) -> transport::Backend {
        match self {
            Self::CoreMidi => transport::Backend::CoreMidi,
            Self::CoreMidiUmp => transport::Backend::CoreMidiUmp,
            Self::AlsaSeq => transport::Backend::AlsaSeq,
            Self::AlsaSeqUmp => transport::Backend::AlsaSeqUmp,
            Self::AlsaRaw => transport::Backend::AlsaRaw,
            Self::AlsaRawUmp => transport::Backend::AlsaRawUmp,
            Self::WinMm => transport::Backend::WinMm,
            Self::WindowsMidiServices => transport::Backend::WindowsMidiServices,
        }
    }
    pub fn from_native(backend: transport::Backend) -> Self {
        match backend {
            transport::Backend::CoreMidi => Self::CoreMidi,
            transport::Backend::CoreMidiUmp => Self::CoreMidiUmp,
            transport::Backend::AlsaSeq => Self::AlsaSeq,
            transport::Backend::AlsaSeqUmp => Self::AlsaSeqUmp,
            transport::Backend::AlsaRaw => Self::AlsaRaw,
            transport::Backend::AlsaRawUmp => Self::AlsaRawUmp,
            transport::Backend::WinMm => Self::WinMm,
            transport::Backend::WindowsMidiServices => Self::WindowsMidiServices,
        }
    }
}
pub fn register_transport(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Encoding>()?;
    module.add_class::<Backend>()?;
    module.add_class::<TimestampMode>()?;
    module.add_class::<UmpPacket>()?;
    module.add_function(wrap_pyfunction!(compiled_backends, module)?)?;
    Ok(())
}

#[pyfunction]
fn compiled_backends() -> PyResult<Vec<Backend>> {
    Ok(transport::compiled_backends()
        .map_err(|e| crate::errors::transport_error(e, "init"))?
        .into_iter()
        .map(Backend::from_native)
        .collect())
}

#[pyfunction]
pub fn prepare_send(
    py: Python<'_>,
    encoding: Encoding,
    packet: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let packet = extract_packet(packet)?;
    transport::validate_packet(encoding.native(), &packet)
        .map_err(|e| crate::errors::transport_error(e, "send"))?;
    match packet {
        transport::Packet::Bytes(bytes) => Ok(PyBytes::new(py, &bytes).into_any().unbind()),
        transport::Packet::Ump(words) => Ok(Py::new(py, UmpPacket { words })?.into_any()),
    }
}
pub fn register_events(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Clock>()?;
    module.add_class::<ReceivedPacket>()?;
    Ok(())
}
fn value_hash(value: &impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}
