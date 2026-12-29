//! Frozen MTS values and pure request/reply tracking. No native MIDI setup.
use crate::notes::{note_value, Note};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use middy::messages::PrimitiveMessage;
use middy::tuning as model;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use pyo3::IntoPyObjectExt;

use crate::files::{os_error, Stream};
use crate::messages::{integer, Message};

#[doc = tuning_doc!(NoChange)]
#[pyclass(frozen, module = "middy.tuning")]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct NoChange;
#[pymethods]
impl NoChange {
    #[new]
    fn new() -> Self {
        Self
    }
    fn __repr__(&self) -> &'static str {
        "NoChange()"
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other.is_instance_of::<Self>()
    }
    fn __hash__(&self) -> u64 {
        hash(self)
    }
}

// The same field list drives strict keyword constructors, read-only properties,
// checked replacement, annotations and pattern matching for all frozen values.
macro_rules! value_classes {
    ($($name:ident { $($field:ident : $read:ident => $write:ident : $annotation:ty),* } {$($method:item)*};)*) => {$(
        #[doc = tuning_doc!($name)]
        #[pyclass(frozen, module = "middy.tuning")]
        struct $name { value: model::$name }
        #[pymethods]
        impl $name {
            #[new]
            #[pyo3(signature = (*, $($field),*))]
            fn new($($field: &Bound<'_, PyAny>),*) -> PyResult<Self> {
                Ok(Self { value: model::$name::new($(self::$read($field)?),*)
                    .map_err(value_error)? })
            }
            $(#[getter]
            #[doc = tuning_doc!($name.$field)]
            fn $field<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                $write(py, self.value.$field())
            })*
            fn __repr__(slf: PyRef<'_, Self>) -> PyResult<String> {
                let py = slf.py();
                render(slf.into_pyobject(py)?.as_any(), stringify!($name),
                    &[$(stringify!($field)),*])
            }
            fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
                other.extract::<PyRef<'_, Self>>()
                    .is_ok_and(|other| self.value == other.value)
            }
            fn __hash__(&self) -> u64 { hash(&self.value) }
            #[pyo3(signature = (**changes))]
            #[doc = fields_doc!(replace)]
            fn replace<'py>(slf: PyRef<'py, Self>, changes: Option<&Bound<'py, PyDict>>)
                -> PyResult<Bound<'py, PyAny>> {
                let py = slf.py();
                replacement(slf.into_pyobject(py)?.as_any(),
                    &[$(stringify!($field)),*], changes)
            }
            #[classattr]
            fn __match_args__(py: Python<'_>) -> PyResult<Bound<'_, PyTuple>> {
                PyTuple::new(py, [$(stringify!($field)),*])
            }
            #[classattr]
            fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
                let fields = PyDict::new(py);
                $(fields.set_item(stringify!($field), py.get_type::<$annotation>())?;)*
                Ok(fields)
            }
            $($method)*
        }
    )*};
}
value_classes! {
    Pitch { semitone: int => number: PyInt, fraction: int => number: PyInt } {
        #[getter]
        #[doc = tuning_doc!(Pitch.frequency_hz)]
        fn frequency_hz(&self) -> f64 { self.value.frequency_hz() }
        #[staticmethod]
        #[pyo3(signature = (*, frequency_hz))]
        #[doc = tuning_doc!(Pitch.from_frequency)]
        fn from_frequency(frequency_hz: &Bound<'_, PyAny>) -> PyResult<PitchConversion> {
            Ok(PitchConversion { value: model::Pitch::from_frequency(real(&crate::units::normalize(frequency_hz, "hertz", "real")?)?)
                .map_err(value_error)? })
        }
        #[staticmethod]
        #[pyo3(signature = (*, note, cents))]
        #[doc = tuning_doc!(Pitch.from_cents)]
        fn from_cents(note: &Bound<'_, PyAny>, cents: &Bound<'_, PyAny>) -> PyResult<PitchConversion> {
            Ok(PitchConversion { value: model::Pitch::from_cents(note_value(note)?, real(&crate::units::normalize(cents, "cent", "real")?)?)
                .map_err(value_error)? })
        }
    };
    TuningTable { values: pitches => pitch_tuple: PyTuple } {};
    NoteTuning { note: note_value => note_object: Note, pitch: pitch => pitch_object: PyAny } {};
    ScaleOffsets { resolution: int => number: PyInt, values: integers => integer_tuple: PyTuple } {
        #[staticmethod]
        #[pyo3(signature = (*, resolution, cents))]
        #[doc = tuning_doc!(ScaleOffsets.from_cents)]
        fn from_cents(resolution: &Bound<'_, PyAny>, cents: &Bound<'_, PyAny>) -> PyResult<ScaleConversion> {
            let cents = sequence(cents, 12)?.into_iter()
                .map(|value| real(&crate::units::normalize(&value, "cent", "real")?)).collect::<PyResult<Vec<_>>>()?;
            Ok(ScaleConversion { value: model::ScaleOffsets::from_cents(int(resolution)?, cents)
                .map_err(value_error)? })
        }
    };
}
#[doc = tuning_doc!(PitchConversion)]
#[pyclass(frozen, module = "middy.tuning")]
struct PitchConversion {
    value: model::PitchConversion,
}
#[pymethods]
impl PitchConversion {
    #[getter]
    #[doc = tuning_doc!(PitchConversion.pitch)]
    fn pitch(&self) -> Pitch {
        Pitch {
            value: self.value.pitch,
        }
    }
    #[getter]
    #[doc = tuning_doc!(PitchConversion.error_cents)]
    fn error_cents(&self) -> f64 {
        self.value.error_cents
    }
    fn __repr__(&self) -> String {
        format!(
            "PitchConversion(pitch=Pitch(semitone={}, fraction={}), error_cents={:?})",
            self.value.pitch.semitone(),
            self.value.pitch.fraction(),
            self.value.error_cents
        )
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|other| self.value == other.value)
    }
    fn __hash__(&self) -> u64 {
        hash(&(self.value.pitch, error_bits(self.value.error_cents)))
    }
    #[classattr]
    fn __match_args__() -> (&'static str, &'static str) {
        ("pitch", "error_cents")
    }
    #[classattr]
    fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
        let fields = PyDict::new(py);
        fields.set_item("pitch", py.get_type::<Pitch>())?;
        fields.set_item("error_cents", py.get_type::<PyFloat>())?;
        Ok(fields)
    }
}
#[doc = tuning_doc!(ScaleConversion)]
#[pyclass(frozen, module = "middy.tuning")]
struct ScaleConversion {
    value: model::ScaleConversion,
}
#[pymethods]
impl ScaleConversion {
    #[getter]
    #[doc = tuning_doc!(ScaleConversion.offsets)]
    fn offsets(&self) -> ScaleOffsets {
        ScaleOffsets {
            value: self.value.offsets.clone(),
        }
    }
    #[getter]
    #[doc = tuning_doc!(ScaleConversion.error_cents)]
    fn error_cents<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.value.error_cents)
    }
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "ScaleConversion(offsets={}, error_cents={})",
            offsets_object(py, &self.value.offsets)?.repr()?,
            self.error_cents(py)?.repr()?
        ))
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|other| self.value == other.value)
    }
    fn __hash__(&self) -> u64 {
        hash(&(&self.value.offsets, self.value.error_cents.map(error_bits)))
    }
    #[classattr]
    fn __match_args__() -> (&'static str, &'static str) {
        ("offsets", "error_cents")
    }
    #[classattr]
    fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
        let fields = PyDict::new(py);
        fields.set_item("offsets", py.get_type::<ScaleOffsets>())?;
        fields.set_item("error_cents", py.get_type::<PyTuple>())?;
        Ok(fields)
    }
}

macro_rules! tuning_annotation {
    (optional_int, $py:ident, $annotation:ty) => {
        $py.import("typing")?
            .getattr("Optional")?
            .get_item($py.get_type::<$annotation>())?
    };
    ($read:ident, $py:ident, $annotation:ty) => {
        $py.get_type::<$annotation>().into_any()
    };
}
fn optional_number(py: Python<'_>, value: Option<u8>) -> PyResult<Bound<'_, PyAny>> {
    value.into_bound_py_any(py)
}

macro_rules! message_classes {
    ($($name:ident { $($field:ident : $read:ident => $write:ident : $annotation:ty),* } {$($constructor:item)*};)*) => {
        $(
            #[doc = tuning_doc!($name)]
            #[pyclass(frozen, extends = Message, module = "middy.tuning")]
            struct $name { value: model::$name }
            #[pymethods]
            impl $name {
                $($constructor)*
                $(#[getter]
                #[doc = tuning_doc!($name.$field)]
                fn $field<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                    $write(py, self.value.$field())
                })*
                fn __repr__(slf: PyRef<'_, Self>) -> PyResult<String> {
                    let py = slf.py();
                    render(slf.into_pyobject(py)?.as_any(), stringify!($name),
                        &[$(stringify!($field)),*])
                }
                fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
                    other.extract::<PyRef<'_, Self>>()
                        .is_ok_and(|other| self.value == other.value)
                }
                fn __hash__(&self) -> u64 { hash(&self.value) }
                #[pyo3(signature = (**changes))]
                #[doc = fields_doc!(replace)]
                fn replace<'py>(slf: PyRef<'py, Self>, changes: Option<&Bound<'py, PyDict>>)
                    -> PyResult<Bound<'py, PyAny>> {
                    let py = slf.py();
                    replacement(slf.into_pyobject(py)?.as_any(),
                        &[$(stringify!($field)),*], changes)
                }
                #[classattr]
                fn __match_args__(py: Python<'_>) -> PyResult<Bound<'_, PyTuple>> {
                    PyTuple::new(py, [$(stringify!($field)),*])
                }
                #[classattr]
                fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
                    let fields = PyDict::new(py);
                    $(fields.set_item(stringify!($field), tuning_annotation!($read, py, $annotation))?;)*
                    Ok(fields)
                }
            }
        )*
        pub fn encode_message(message: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
            $(if let Ok(value) = message.extract::<PyRef<'_, $name>>() {
                return value.value.encode().map_err(|e| PyValueError::new_err(e.to_string()));
            })*
            Err(PyTypeError::new_err("message must be a supported MIDI 1.0 Message"))
        }
        pub(crate) fn extract_message(message: &Bound<'_, PyAny>) -> PyResult<model::TuningMessage> {
            $(if let Ok(value) = message.extract::<PyRef<'_, $name>>() {
                return Ok(value.value.clone().into());
            })*
            Err(PyTypeError::new_err("message must be a typed MTS message"))
        }
        fn message_object(py: Python<'_>, message: model::TuningMessage) -> PyResult<Py<PyAny>> {
            match message {
                $(model::TuningMessage::$name(value) => Ok(Py::new(py,
                    PyClassInitializer::from(Message::default()).add_subclass($name { value }))?.into_any())),*
            }
        }
        pub(crate) fn construct(object: &Bound<'_, PyAny>, fields: &Bound<'_, PyDict>, metadata: &Option<std::sync::Arc<crate::messages::Metadata>>) -> PyResult<Option<Py<PyAny>>> {
            use crate::messages::{field, optional_field};
            crate::messages::construct_message!(object, metadata;
                BulkDumpRequest => BulkDumpRequest::new(&field(fields,"device_id")?, &field(fields,"program")?, optional_field(fields,"bank")?.as_ref()),
                BulkDump => BulkDump::new(&field(fields,"device_id")?, &field(fields,"program")?, &field(fields,"name")?, &field(fields,"table")?, optional_field(fields,"bank")?.as_ref()),
                ScaleOctaveDump => ScaleOctaveDump::new(&field(fields,"device_id")?, &field(fields,"bank")?, &field(fields,"program")?, &field(fields,"name")?, &field(fields,"offsets")?),
                NoteChange => NoteChange::new(&field(fields,"device_id")?, &field(fields,"program")?, &field(fields,"changes")?, optional_field(fields,"bank")?.as_ref(), crate::messages::converted_field(fields,"realtime",flag)?),
                ScaleOctaveChange => ScaleOctaveChange::new(&field(fields,"device_id")?, &field(fields,"realtime")?, &field(fields,"channels")?, &field(fields,"offsets")?)
            );
            Ok(None)
        }
        fn register_messages(module: &Bound<'_, PyModule>) -> PyResult<()> {
            $(module.add_class::<$name>()?;)*
            Ok(())
        }
    };
}
message_classes! {
    BulkDumpRequest {device_id:int=>number:PyInt,program:int=>number:PyInt,bank:optional_int=>optional_number:PyInt} {
        #[new] #[pyo3(signature=(*,device_id,program,bank=None))]
        fn new(device_id: &Bound<'_, PyAny>, program: &Bound<'_, PyAny>, bank: Option<&Bound<'_, PyAny>>) -> PyResult<crate::messages::MessageInitializer<Self>> {
            let mut value = model::BulkDumpRequest::new(int(device_id)?, int(program)?).map_err(value_error)?;
            if let Some(bank) = bank { value = value.with_bank(int(bank)?).map_err(value_error)?; }
            Ok(crate::messages::MessageInitializer(Self { value }))
        }
    };
    BulkDump {device_id:int=>number:PyInt,program:int=>number:PyInt,name:text=>string:PyString,table:table=>table_object:TuningTable,bank:optional_int=>optional_number:PyInt} {
        #[new] #[pyo3(signature=(*,device_id,program,name,table,bank=None))]
        fn new(device_id: &Bound<'_, PyAny>, program: &Bound<'_, PyAny>, name: &Bound<'_, PyAny>, table: &Bound<'_, PyAny>, bank: Option<&Bound<'_, PyAny>>) -> PyResult<crate::messages::MessageInitializer<Self>> {
            let mut value = model::BulkDump::new(int(device_id)?, int(program)?, text(name)?, self::table(table)?).map_err(value_error)?;
            if let Some(bank) = bank { value = value.with_bank(int(bank)?).map_err(value_error)?; }
            Ok(crate::messages::MessageInitializer(Self { value }))
        }
    };
    ScaleOctaveDump {device_id:int=>number:PyInt,bank:int=>number:PyInt,program:int=>number:PyInt,name:text=>string:PyString,offsets:offsets=>offsets_object:ScaleOffsets} {
        #[new] #[pyo3(signature=(*,device_id,bank,program,name,offsets))]
        fn new(device_id: &Bound<'_, PyAny>, bank: &Bound<'_, PyAny>, program: &Bound<'_, PyAny>, name: &Bound<'_, PyAny>, offsets: &Bound<'_, PyAny>) -> PyResult<crate::messages::MessageInitializer<Self>> {
            let value = model::ScaleOctaveDump::new(int(device_id)?, int(bank)?, int(program)?, text(name)?, self::offsets(offsets)?).map_err(value_error)?;
            Ok(crate::messages::MessageInitializer(Self { value }))
        }
    };
    NoteChange {device_id:int=>number:PyInt,program:int=>number:PyInt,changes:changes=>changes_tuple:PyTuple,bank:optional_int=>optional_number:PyInt,realtime:flag=>boolean:PyBool} {
        #[new] #[pyo3(signature=(*,device_id,program,changes,bank=None,realtime=true))]
        fn new(device_id: &Bound<'_, PyAny>, program: &Bound<'_, PyAny>, changes: &Bound<'_, PyAny>, bank: Option<&Bound<'_, PyAny>>, #[pyo3(from_py_with=flag)] realtime: bool) -> PyResult<crate::messages::MessageInitializer<Self>> {
            let mut value = model::NoteChange::new(int(device_id)?, int(program)?, self::changes(changes)?).map_err(value_error)?;
            if let Some(bank) = bank { value = value.with_bank(int(bank)?).map_err(value_error)?; }
            value = value.with_realtime(realtime).map_err(value_error)?;
            Ok(crate::messages::MessageInitializer(Self { value }))
        }
    };
    ScaleOctaveChange {device_id:int=>number:PyInt,realtime:flag=>boolean:PyBool,channels:channels=>integer_tuple:PyTuple,offsets:offsets=>offsets_object:ScaleOffsets} {
        #[new] #[pyo3(signature=(*,device_id,realtime,channels,offsets))]
        fn new(device_id: &Bound<'_, PyAny>, realtime: &Bound<'_, PyAny>, channels: &Bound<'_, PyAny>, offsets: &Bound<'_, PyAny>) -> PyResult<crate::messages::MessageInitializer<Self>> {
            let value = model::ScaleOctaveChange::new(int(device_id)?, flag(realtime)?, self::channels(channels)?, self::offsets(offsets)?).map_err(value_error)?;
            Ok(crate::messages::MessageInitializer(Self { value }))
        }
    };
}
#[doc = tuning_doc!(ChecksumStatus)]
#[pyclass(eq, frozen, from_py_object, module = "middy.tuning")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChecksumStatus {
    NotPresent,
    Matches,
    LegacyMismatch,
}
#[doc = tuning_doc!(Decoded)]
#[pyclass(frozen, module = "middy.tuning")]
struct Decoded {
    value: model::Decoded,
}
#[pymethods]
impl Decoded {
    #[getter]
    #[doc = tuning_doc!(Decoded.message)]
    fn message(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        message_object(py, self.value.message.clone())
    }
    #[getter]
    #[doc = tuning_doc!(Decoded.checksum)]
    fn checksum(&self) -> ChecksumStatus {
        match self.value.checksum {
            model::ChecksumStatus::NotPresent => ChecksumStatus::NotPresent,
            model::ChecksumStatus::Matches => ChecksumStatus::Matches,
            model::ChecksumStatus::LegacyMismatch => ChecksumStatus::LegacyMismatch,
        }
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|other| self.value == other.value)
    }
    fn __hash__(&self) -> u64 {
        hash(&self.value)
    }
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Decoded(message={}, checksum=ChecksumStatus.{:?})",
            self.message(py)?.bind(py).repr()?,
            self.checksum()
        ))
    }
}
#[pyfunction]
#[doc = tuning_doc!(decode)]
fn decode(message: &Bound<'_, PyAny>) -> PyResult<Option<Decoded>> {
    let message = message.extract::<PyRef<'_, crate::messages::SysEx>>()?;
    Ok(model::decode(&message.value)
        .map_err(value_error)?
        .map(|value| Decoded { value }))
}
#[doc = tuning_doc!(RequestStatus)]
#[pyclass(eq, frozen, from_py_object, module = "middy.tuning")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RequestStatus {
    Pending,
    Completed,
    TimedOut,
    Cancelled,
}
impl From<model::RequestStatus> for RequestStatus {
    fn from(value: model::RequestStatus) -> Self {
        match value {
            model::RequestStatus::Pending => Self::Pending,
            model::RequestStatus::Completed => Self::Completed,
            model::RequestStatus::TimedOut => Self::TimedOut,
            model::RequestStatus::Cancelled => Self::Cancelled,
        }
    }
}
#[doc = tuning_doc!(ReplyTracker)]
#[pyclass(module = "middy.tuning")]
struct ReplyTracker {
    value: model::ReplyTracker,
}
#[pymethods]
impl ReplyTracker {
    #[new]
    #[pyo3(signature=(*,request,now_ns,timeout))]
    fn new(
        request: &Bound<'_, PyAny>,
        now_ns: &Bound<'_, PyAny>,
        timeout: &Bound<'_, PyAny>,
    ) -> PyResult<Self> {
        Ok(Self {
            value: model::ReplyTracker::new(
                &extract_message(request)?,
                nanoseconds(now_ns)?,
                crate::units::duration(timeout)?,
            )
            .map_err(value_error)?,
        })
    }
    #[getter]
    #[doc = tuning_doc!(ReplyTracker.status)]
    fn status(&self) -> RequestStatus {
        self.value.status().into()
    }
    #[getter]
    #[doc = tuning_doc!(ReplyTracker.deadline_ns)]
    fn deadline_ns(&self) -> u64 {
        self.value.deadline_ns()
    }
    #[pyo3(signature=(*,now_ns))]
    #[doc = tuning_doc!(ReplyTracker.poll)]
    fn poll(&mut self, now_ns: &Bound<'_, PyAny>) -> PyResult<RequestStatus> {
        Ok(self
            .value
            .poll(nanoseconds(now_ns)?)
            .map_err(value_error)?
            .into())
    }
    #[doc = tuning_doc!(ReplyTracker.cancel)]
    fn cancel(&mut self) -> RequestStatus {
        self.value.cancel().into()
    }
    #[pyo3(signature=(message,*,now_ns))]
    #[doc = tuning_doc!(ReplyTracker.observe)]
    fn observe(&mut self, message: &Bound<'_, PyAny>, now_ns: &Bound<'_, PyAny>) -> PyResult<bool> {
        self.value
            .observe(&extract_message(message)?, nanoseconds(now_ns)?)
            .map_err(value_error)
    }
}
pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    register_messages(module)?;
    module.add_class::<Pitch>()?;
    module.add_class::<NoChange>()?;
    module.add_class::<TuningTable>()?;
    module.add_class::<NoteTuning>()?;
    module.add_class::<ScaleOffsets>()?;
    module.add_class::<PitchConversion>()?;
    module.add_class::<ScaleConversion>()?;
    module.add_class::<ChecksumStatus>()?;
    module.add_class::<Decoded>()?;
    module.add_class::<RequestStatus>()?;
    module.add_class::<ReplyTracker>()?;
    module.add_class::<Query>()?;
    module.add_class::<QueryReport>()?;
    module.add_function(wrap_pyfunction!(decode, module)?)?;
    module.add_function(wrap_pyfunction!(note_changes, module)?)?;
    Ok(())
}

#[pyfunction]
#[pyo3(signature=(result, *, device_id, program, realtime, bank=None))]
#[doc = tuning_doc!(note_changes)]
fn note_changes(
    py: Python<'_>,
    #[pyo3(from_py_with=selection)] result: Vec<model::NoteTuning>,
    #[pyo3(from_py_with=int)] device_id: i64,
    #[pyo3(from_py_with=int)] program: i64,
    #[pyo3(from_py_with=flag)] realtime: bool,
    bank: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<Py<PyAny>>> {
    model::note_changes(
        &result,
        device_id,
        program,
        realtime,
        bank.map(int).transpose()?,
    )
    .map_err(value_error)?
    .into_iter()
    .map(|m| message_object(py, m))
    .collect()
}
fn value_error(error: middy::messages::ValueError) -> PyErr {
    PyValueError::new_err(error.to_string())
}
fn selection(value: &Bound<'_, PyAny>) -> PyResult<Vec<model::NoteTuning>> {
    value
        .cast::<PyList>()?
        .iter()
        .map(|n| Ok(n.extract::<PyRef<'_, NoteTuning>>()?.value.clone()))
        .collect()
}
pub(crate) fn hash(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}
fn error_bits(value: f64) -> u64 {
    // Equal positive/negative zero must hash identically.
    if value == 0.0 {
        0
    } else {
        value.to_bits()
    }
}
fn int(value: &Bound<'_, PyAny>) -> PyResult<i64> {
    integer(value, "value")
}
fn real(value: &Bound<'_, PyAny>) -> PyResult<f64> {
    if !value.is_exact_instance_of::<PyFloat>() && !value.is_exact_instance_of::<PyInt>() {
        return Err(PyTypeError::new_err(
            "value must be a float or int, not bool or a coercible object",
        ));
    }
    value.extract()
}
fn nanoseconds(value: &Bound<'_, PyAny>) -> PyResult<u64> {
    let value = &crate::units::normalize(value, "nanosecond", "integer")?;
    if !value.is_exact_instance_of::<PyInt>() {
        return Err(PyTypeError::new_err("nanoseconds must be an int"));
    }
    value
        .extract::<u64>()
        .map_err(|_| PyValueError::new_err("nanoseconds must be in 0..=2**64-1"))
}
fn flag(value: &Bound<'_, PyAny>) -> PyResult<bool> {
    if !value.is_exact_instance_of::<PyBool>() {
        return Err(PyTypeError::new_err("realtime must be a bool"));
    }
    value.extract()
}
fn text(value: &Bound<'_, PyAny>) -> PyResult<String> {
    value.extract()
}
fn sequence<'py>(value: &Bound<'py, PyAny>, limit: usize) -> PyResult<Vec<Bound<'py, PyAny>>> {
    // Snapshot only bounded list/tuple inputs; never consume an unbounded iterator.
    if !value.is_exact_instance_of::<PyTuple>()
        && !value.is_exact_instance_of::<pyo3::types::PyList>()
    {
        return Err(PyTypeError::new_err("expected a built-in list or tuple"));
    }
    if value.len()? > limit {
        return Err(PyValueError::new_err("too many values"));
    }
    value.try_iter()?.collect()
}
fn pitch(value: &Bound<'_, PyAny>) -> PyResult<model::TuningValue> {
    if let Ok(value) = value.extract::<PyRef<'_, Pitch>>() {
        Ok(model::TuningValue::Pitch(value.value))
    } else if value.is_instance_of::<NoChange>() {
        Ok(model::TuningValue::NoChange)
    } else {
        Err(PyTypeError::new_err("pitch must be Pitch or NoChange"))
    }
}
fn pitches(value: &Bound<'_, PyAny>) -> PyResult<Vec<model::TuningValue>> {
    sequence(value, 128)?.iter().map(pitch).collect()
}
fn integers(value: &Bound<'_, PyAny>) -> PyResult<Vec<i64>> {
    sequence(value, 12)?.iter().map(int).collect()
}
fn channels(value: &Bound<'_, PyAny>) -> PyResult<Vec<i64>> {
    sequence(value, 16)?.iter().map(int).collect()
}
fn table(value: &Bound<'_, PyAny>) -> PyResult<model::TuningTable> {
    Ok(value.extract::<PyRef<'_, TuningTable>>()?.value.clone())
}
fn offsets(value: &Bound<'_, PyAny>) -> PyResult<model::ScaleOffsets> {
    Ok(value.extract::<PyRef<'_, ScaleOffsets>>()?.value.clone())
}
fn changes(value: &Bound<'_, PyAny>) -> PyResult<Vec<model::NoteTuning>> {
    sequence(value, 127)?
        .into_iter()
        .map(|value| Ok(value.extract::<PyRef<'_, NoteTuning>>()?.value.clone()))
        .collect()
}
fn number<T: for<'py> IntoPyObject<'py>>(py: Python<'_>, value: T) -> PyResult<Bound<'_, PyAny>> {
    value.into_bound_py_any(py)
}
fn boolean(py: Python<'_>, value: bool) -> PyResult<Bound<'_, PyAny>> {
    Ok(PyBool::new(py, value).to_owned().into_any())
}
fn string<'py>(py: Python<'py>, value: &str) -> PyResult<Bound<'py, PyAny>> {
    Ok(PyString::new(py, value).into_any())
}
pub(crate) fn pitch_object(
    py: Python<'_>,
    value: model::TuningValue,
) -> PyResult<Bound<'_, PyAny>> {
    match value {
        model::TuningValue::Pitch(value) => {
            Ok(Py::new(py, Pitch { value })?.into_bound(py).into_any())
        }
        model::TuningValue::NoChange => Ok(Py::new(py, NoChange)?.into_bound(py).into_any()),
    }
}
fn pitch_tuple<'py>(
    py: Python<'py>,
    values: &[model::TuningValue; 128],
) -> PyResult<Bound<'py, PyAny>> {
    let values = values
        .iter()
        .map(|value| pitch_object(py, *value))
        .collect::<PyResult<Vec<_>>>()?;
    Ok(PyTuple::new(py, values)?.into_any())
}
fn integer_tuple<'py, T: Copy + for<'p> IntoPyObject<'p>>(
    py: Python<'py>,
    values: &[T],
) -> PyResult<Bound<'py, PyAny>> {
    let values = values
        .iter()
        .map(|value| number(py, *value))
        .collect::<PyResult<Vec<_>>>()?;
    Ok(PyTuple::new(py, values)?.into_any())
}
fn table_object<'py>(py: Python<'py>, value: &model::TuningTable) -> PyResult<Bound<'py, PyAny>> {
    Ok(Py::new(
        py,
        TuningTable {
            value: value.clone(),
        },
    )?
    .into_bound(py)
    .into_any())
}
pub(crate) fn offsets_object<'py>(
    py: Python<'py>,
    value: &model::ScaleOffsets,
) -> PyResult<Bound<'py, PyAny>> {
    Ok(Py::new(
        py,
        ScaleOffsets {
            value: value.clone(),
        },
    )?
    .into_bound(py)
    .into_any())
}
fn changes_tuple<'py>(
    py: Python<'py>,
    values: &[model::NoteTuning],
) -> PyResult<Bound<'py, PyAny>> {
    let values = values
        .iter()
        .map(|value| {
            Py::new(
                py,
                NoteTuning {
                    value: value.clone(),
                },
            )
        })
        .collect::<PyResult<Vec<_>>>()?;
    Ok(PyTuple::new(py, values)?.into_any())
}
pub(crate) fn render(object: &Bound<'_, PyAny>, name: &str, fields: &[&str]) -> PyResult<String> {
    let values = fields
        .iter()
        .map(|field| Ok(format!("{field}={}", object.getattr(*field)?.repr()?)))
        .collect::<PyResult<Vec<_>>>()?;
    Ok(format!("{name}({})", values.join(", ")))
}
pub(crate) fn replacement<'py>(
    object: &Bound<'py, PyAny>,
    fields: &[&str],
    changes: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut metadata = object
        .cast::<Message>()
        .ok()
        .map(|m| m.get().metadata().cloned());
    let mut values = None;
    if let Some(changes) = changes {
        for (name, value) in changes {
            let name = name.extract::<&str>()?;
            if let Some(metadata) = &mut metadata {
                match name {
                    "port" => {
                        std::sync::Arc::make_mut(metadata.get_or_insert_default()).port = value
                            .extract::<Option<PyRef<'_, crate::ports::PortInfo>>>()?
                            .map(|p| p.value.clone());
                        continue;
                    }
                    "timestamp" => {
                        std::sync::Arc::make_mut(metadata.get_or_insert_default()).timestamp =
                            value
                                .extract::<Option<PyRef<'_, crate::event_values::Timestamp>>>()?
                                .map(|v| v.value.clone());
                        continue;
                    }
                    "stream" => {
                        std::sync::Arc::make_mut(metadata.get_or_insert_default()).stream =
                            value.extract::<Option<&str>>()?.map(Into::into);
                        continue;
                    }
                    "span" => {
                        std::sync::Arc::make_mut(metadata.get_or_insert_default()).span = value
                            .extract::<Option<PyRef<'_, crate::event_values::SourceSpan>>>()?
                            .map(|v| v.value.clone());
                        continue;
                    }
                    _ => {}
                }
            }
            if !fields.contains(&name) {
                return Err(PyTypeError::new_err(format!("unknown field: {name}")));
            }
            let values = match &mut values {
                Some(values) => values,
                None => values.insert(replacement_fields(object, fields)?),
            };
            values.set_item(name, value)?;
        }
    }
    if let Some(metadata) = metadata.as_ref().filter(|_| values.is_none()) {
        if let Some(value) = crate::messages::copy_with_metadata(object, metadata)? {
            return Ok(value.into_bound(object.py()));
        }
    }
    let values = match values {
        Some(values) => values,
        None => replacement_fields(object, fields)?,
    };
    if let Some(metadata) = metadata {
        return crate::messages::construct(object, &values, &metadata)
            .map(|v| v.into_bound(object.py()));
    }
    object.get_type().call((), Some(&values))
}

fn replacement_fields<'py>(
    object: &Bound<'py, PyAny>,
    fields: &[&str],
) -> PyResult<Bound<'py, PyDict>> {
    let values = PyDict::new(object.py());
    for field in fields {
        values.set_item(*field, object.getattr(*field)?)?;
    }
    Ok(values)
}

pub(crate) fn decoded_object(py: Python<'_>, value: model::Decoded) -> PyResult<Py<PyAny>> {
    Ok(Py::new(py, Decoded { value })?.into_any())
}

#[doc = tuning_doc!(QueryReport)]
#[pyclass(frozen, module = "middy.tuning")]
pub(crate) struct QueryReport {
    pub(crate) value: model::QueryReport,
}
#[pymethods]
impl QueryReport {
    #[getter]
    #[doc = tuning_doc!(QueryReport.status)]
    fn status(&self) -> &str {
        self.value.status
    }
    #[getter]
    #[doc = tuning_doc!(QueryReport.request_sent)]
    fn request_sent(&self) -> bool {
        self.value.request_sent
    }
    #[getter]
    #[doc = tuning_doc!(QueryReport.uncertain_send)]
    fn uncertain_send(&self) -> bool {
        self.value.uncertain_send
    }
    #[getter]
    #[doc = tuning_doc!(QueryReport.ignored_events)]
    fn ignored_events(&self) -> u64 {
        self.value.ignored_events
    }
    #[getter]
    #[doc = tuning_doc!(QueryReport.deadline_ns)]
    fn deadline_ns(&self) -> Option<u64> {
        self.value.deadline_ns
    }
    #[getter]
    #[doc = tuning_doc!(QueryReport.reason)]
    fn reason(&self) -> Option<&str> {
        self.value.reason.as_deref()
    }
    #[getter]
    #[doc = tuning_doc!(QueryReport.reply)]
    fn reply(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        self.value
            .reply
            .as_ref()
            .map(|v| crate::messages::to_python(py, middy::messages::AnyMessage::SysEx(v.clone())))
            .transpose()
    }
    #[getter]
    #[doc = tuning_doc!(QueryReport.decoded)]
    fn decoded(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        self.value
            .decoded
            .as_ref()
            .map(|v| crate::tuning::decoded_object(py, v.clone()))
            .transpose()
    }
}
#[doc = tuning_doc!(Query)]
#[pyclass(module = "middy.tuning")]
pub(crate) struct Query {
    pub(crate) value: model::Query,
}
#[pymethods]
impl Query {
    #[new]
    #[pyo3(signature=(*,request,stream,timeout))]
    fn new(
        request: &Bound<'_, PyAny>,
        stream: String,
        #[pyo3(from_py_with=crate::units::duration)] timeout: u64,
    ) -> PyResult<Self> {
        Ok(Self {
            value: model::Query::new(crate::tuning::extract_message(request)?, stream, timeout)
                .map_err(value_error)?,
        })
    }
    #[doc = tuning_doc!(Query.prepare)]
    fn prepare(
        &mut self,
        py: Python<'_>,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<Py<PyAny>> {
        crate::messages::to_python(
            py,
            middy::messages::AnyMessage::SysEx(self.value.prepare(now_ns).map_err(value_error)?),
        )
    }
    #[doc = tuning_doc!(Query.confirm)]
    fn confirm(
        &mut self,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<()> {
        self.value.confirm(now_ns).map_err(value_error)
    }
    #[doc = tuning_doc!(Query.poll)]
    fn poll(
        &mut self,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<()> {
        self.value.poll(now_ns).map_err(value_error)
    }
    #[doc = tuning_doc!(Query.feed)]
    fn feed(
        &mut self,
        item: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<()> {
        if let Ok(d) = item.extract::<PyRef<'_, crate::live::StreamDiagnostic>>() {
            self.value.feed(&d.value, now_ns)
        } else {
            self.value
                .feed(&crate::event_values::extract_with_profiles(item)?, now_ns)
        }
        .map_err(value_error)
    }
    #[doc = tuning_doc!(Query.fail)]
    fn fail(&mut self, reason: &str) {
        self.value.fail(reason);
    }
    #[doc = tuning_doc!(Query.cancel)]
    fn cancel(&mut self, reason: &str) {
        self.value.cancel(reason);
    }
    #[doc = tuning_doc!(Query.snapshot)]
    fn snapshot(&self) -> QueryReport {
        QueryReport {
            value: self.value.snapshot(),
        }
    }
    #[doc = tuning_doc!(Query.write)]
    fn write(&self, py: Python<'_>, destination: &Bound<'_, PyAny>) -> PyResult<()> {
        if self.value.snapshot().status != "completed" {
            return Err(PyValueError::new_err(
                "only a completed query can be exported",
            ));
        }
        let mut stream = Stream::exclusive_output(destination)?;
        py.detach(|| self.value.write(&mut stream))
            .map_err(os_error)
    }
}

fn note_object(py: Python<'_>, value: middy::Note) -> PyResult<Bound<'_, PyAny>> {
    Ok(crate::notes::intern(py, value)?.into_bound(py).into_any())
}
