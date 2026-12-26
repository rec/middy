//! Pure profile bindings; the public loaders select their own namespace.
use crate::messages::{field, integer, optional_field, Message};
use crate::tuning::{render, replacement};
use middy::messages::PrimitiveMessage;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyInt, PyString, PyTuple};
use pyo3::IntoPyObjectExt;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
#[path = "profile_engines.rs"]
pub(crate) mod engines;

macro_rules! classes {
    ($docs:ident, $namespace:literal; $($name:ident { $($field:ident : $read:ident => $write:ident : $annotation:ty),* };)*) => {$(
        #[doc = $docs!($name)]
        #[pyclass(frozen,extends=Message,module=$namespace)]
        pub(super) struct $name {pub(super) value:model::$name}
        #[pymethods]
        impl $name {
            #[new]
            #[pyo3(signature=(*,$($field),*))]
            fn new($($field:&Bound<'_,PyAny>),*)->PyResult<crate::messages::MessageInitializer<Self>> {
                Ok(crate::messages::MessageInitializer(Self {
                    value:model::$name::new($(self::$read(&crate::units::field($field,stringify!($field))?)?),*).map_err(value_error)?,
                }))
            }
            $(#[getter]
            #[doc = $docs!($name.$field)]
            fn $field<'py>(&self,py:Python<'py>)->PyResult<Bound<'py,PyAny>> {$write(py,self.value.$field())})*
            fn __repr__(slf:PyRef<'_,Self>)->PyResult<String> {
                let py=slf.py();render(slf.into_pyobject(py)?.as_any(),stringify!($name),&[$(stringify!($field)),*])
            }
            fn __eq__(&self,other:&Bound<'_,PyAny>)->bool {other.extract::<PyRef<'_,Self>>().is_ok_and(|other|self.value==other.value)}
            fn __hash__(&self)->u64 {hash(&self.value)}
            #[pyo3(signature=(**changes))]
            #[doc = fields_doc!(replace)]
            fn replace<'py>(slf:PyRef<'py,Self>,changes:Option<&Bound<'py,PyDict>>)->PyResult<Bound<'py,PyAny>> {
                let py=slf.py();replacement(slf.into_pyobject(py)?.as_any(),&[$(stringify!($field)),*],changes)
            }
            #[classattr]
            fn __match_args__(py:Python<'_>)->PyResult<Bound<'_,PyTuple>> {PyTuple::new(py,[$(stringify!($field)),*])}
            #[classattr]
            fn __annotations__(py:Python<'_>)->PyResult<Bound<'_,PyDict>> {
                let fields=PyDict::new(py);$(fields.set_item(stringify!($field),py.get_type::<$annotation>())?;)*Ok(fields)
            }
        }
    )*
        pub(super) fn construct(object: &Bound<'_, PyAny>, fields: &Bound<'_, PyDict>, metadata: &Option<std::sync::Arc<crate::messages::Metadata>>) -> PyResult<Option<Py<PyAny>>> {
            crate::messages::construct_message!(object, metadata; $($name => $name::new($(&field(fields,stringify!($field))?),*)),*);
            Ok(None)
        }
    };
}
macro_rules! entry_annotation {
    (OptionalInt,$py:ident) => {
        $py.import("typing")?
            .getattr("Optional")?
            .get_item($py.get_type::<PyInt>())?
    };
    ($type:ident,$py:ident) => {
        $py.get_type::<$type>().into_any()
    };
}
macro_rules! entry_value {
    (note, $py:ident, $value:expr) => {
        crate::notes::intern($py, $value)
    };
    ($field:ident, $py:ident, $value:expr) => {
        Ok($value)
    };
}
macro_rules! entries {
    ($($name:ident { $($field:ident : $ty:ty => $annotation:ident),* };)*)=>{$(
        #[doc = gm_doc!($name)]
        #[pyclass(frozen,module="middy.gm")]
        pub(super) struct $name {value:model::$name}
        #[pymethods]
        impl $name {
            $(#[getter] #[doc = gm_doc!($name.$field)] fn $field(&self,_py:Python<'_>)->PyResult<$ty> {entry_value!($field,_py,self.value.$field())})*
            fn __repr__(slf:PyRef<'_,Self>)->PyResult<String> {let py=slf.py();render(slf.into_pyobject(py)?.as_any(),stringify!($name),&[$(stringify!($field)),*])}
            fn __eq__(&self,other:&Bound<'_,PyAny>)->bool {other.extract::<PyRef<'_,Self>>().is_ok_and(|other|self.value==other.value)}
            fn __hash__(&self)->u64 {hash(&self.value)}
            #[classattr] fn __match_args__(py:Python<'_>)->PyResult<Bound<'_,PyTuple>> {PyTuple::new(py,[$(stringify!($field)),*])}
            #[classattr] fn __annotations__(py:Python<'_>)->PyResult<Bound<'_,PyDict>> {let fields=PyDict::new(py);$(fields.set_item(stringify!($field),entry_annotation!($annotation,py))?;)*Ok(fields)}
        }
    )*};
}
mod gm {
    use super::*;
    use crate::notes::Note;
    use middy::gm as model;
    pub(super) fn construct(
        object: &Bound<'_, PyAny>,
        fields: &Bound<'_, PyDict>,
        metadata: &Option<std::sync::Arc<crate::messages::Metadata>>,
    ) -> PyResult<Option<Py<PyAny>>> {
        crate::messages::construct_message!(object, metadata;
            GmMode => GmMode::new(&crate::messages::converted_field(fields,"mode",|v|v.extract::<String>())?, &field(fields,"device_id")?));
        Ok(None)
    }
    #[doc = gm_doc!(GmMode)]
    #[pyclass(frozen, extends=Message, module="middy.gm")]
    pub(super) struct GmMode {
        pub(super) value: model::GmMode,
    }
    #[pymethods]
    impl GmMode {
        #[new]
        #[pyo3(signature=(mode,*,device_id))]
        fn new(
            mode: &str,
            device_id: &Bound<'_, PyAny>,
        ) -> PyResult<crate::messages::MessageInitializer<Self>> {
            let mode = match mode {
                "gm1" => model::Mode::Gm1,
                "gm2" => model::Mode::Gm2,
                "off" => model::Mode::Off,
                _ => {
                    return Err(pyo3::exceptions::PyValueError::new_err(
                        "mode must be gm1, gm2 or off",
                    ))
                }
            };
            let value = model::GmMode::new(mode, int(device_id)?).map_err(value_error)?;
            Ok(crate::messages::MessageInitializer(Self { value }))
        }
        #[getter]
        #[doc = gm_doc!(GmMode.mode)]
        fn mode(&self) -> &'static str {
            match self.value.mode() {
                model::Mode::Gm1 => "gm1",
                model::Mode::Gm2 => "gm2",
                model::Mode::Off => "off",
            }
        }
        #[getter]
        #[doc = gm_doc!(GmMode.device_id)]
        fn device_id(&self) -> u8 {
            self.value.device_id()
        }
        fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
            other
                .extract::<PyRef<'_, Self>>()
                .is_ok_and(|v| self.value == v.value)
        }
        fn __hash__(&self) -> u64 {
            hash(&self.value)
        }
        fn __repr__(slf: PyRef<'_, Self>) -> PyResult<String> {
            let py = slf.py();
            render(
                slf.into_pyobject(py)?.as_any(),
                "GmMode",
                &["mode", "device_id"],
            )
        }
        #[pyo3(signature=(**changes))]
        #[doc = fields_doc!(replace)]
        fn replace<'py>(
            slf: PyRef<'py, Self>,
            changes: Option<&Bound<'py, PyDict>>,
        ) -> PyResult<Bound<'py, PyAny>> {
            let py = slf.py();
            replacement(
                slf.into_pyobject(py)?.as_any(),
                &["mode", "device_id"],
                changes,
            )
        }
        #[classattr]
        fn __match_args__() -> (&'static str,) {
            ("mode",)
        }
        #[classattr]
        fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
            let fields = PyDict::new(py);
            fields.set_item("mode", py.get_type::<PyString>())?;
            fields.set_item("device_id", py.get_type::<PyInt>())?;
            Ok(fields)
        }
    }
    entries! {
        Program {program:u8=>PyInt,bank_msb:Option<u8> =>OptionalInt,bank_lsb:Option<u8> =>OptionalInt,name:&'static str=>PyString,family:&'static str=>PyString};
        DrumKit {program:u8=>PyInt,bank_msb:u8=>PyInt,bank_lsb:u8=>PyInt,name:&'static str=>PyString};
        Percussion {note:Py<Note> => Note,name:&'static str=>PyString};
    }
    #[pyfunction]
    #[pyo3(signature=(*,version=1))]
    #[doc = gm_doc!(programs)]
    fn programs(#[pyo3(from_py_with=int)] version: i64) -> PyResult<Vec<Program>> {
        Ok(model::programs(version)
            .map_err(value_error)?
            .into_iter()
            .map(|value| Program { value })
            .collect())
    }
    #[pyfunction]
    #[pyo3(signature=(*,program,bank_lsb=None))]
    #[doc = gm_doc!(program)]
    fn program(
        program: &Bound<'_, PyAny>,
        bank_lsb: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Option<Program>> {
        Ok(
            model::program(int(program)?, bank_lsb.map(int).transpose()?)
                .map_err(value_error)?
                .map(|value| Program { value }),
        )
    }
    #[pyfunction]
    #[doc = gm_doc!(find_programs)]
    fn find_programs(name: &str) -> Vec<Program> {
        model::find_programs(name)
            .into_iter()
            .map(|value| Program { value })
            .collect()
    }
    #[pyfunction]
    #[doc = gm_doc!(drum_kits)]
    fn drum_kits() -> Vec<DrumKit> {
        model::drum_kits()
            .into_iter()
            .map(|value| DrumKit { value })
            .collect()
    }
    #[pyfunction]
    #[doc = gm_doc!(find_drum_kits)]
    fn find_drum_kits(name: &str) -> Vec<DrumKit> {
        model::find_drum_kits(name)
            .into_iter()
            .map(|value| DrumKit { value })
            .collect()
    }
    #[pyfunction]
    #[pyo3(signature=(*,note,program=None))]
    #[doc = gm_doc!(percussion)]
    fn percussion(
        note: &Bound<'_, PyAny>,
        program: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Option<Percussion>> {
        Ok(model::percussion(
            crate::notes::note_value(note)?,
            program.map(int).transpose()?,
        )
        .map_err(value_error)?
        .map(|value| Percussion { value }))
    }
    #[pyfunction]
    #[pyo3(signature=(message,*,max_entries=1024))]
    #[doc = gm_doc!(decode)]
    fn decode(
        py: Python<'_>,
        message: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=engines::limit)] max_entries: usize,
    ) -> PyResult<Option<Py<PyAny>>> {
        let raw = message.extract::<PyRef<'_, crate::messages::SysEx>>()?;
        model::decode(&raw.value, max_entries)
            .map_err(value_error)?
            .map(|message| engines::gm_to_python(py, message, max_entries))
            .transpose()
    }
    pub(super) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
        module.add_class::<GmMode>()?;
        module.add_class::<Program>()?;
        module.add_class::<DrumKit>()?;
        module.add_class::<Percussion>()?;
        module.add("GM1_DRUM_CHANNEL", model::GM1_DRUM_CHANNEL)?;
        module.add("GM2_ON_SETTLING_NS", model::GM2_ON_SETTLING_NS)?;
        module.add_function(wrap_pyfunction!(programs, module)?)?;
        module.add_function(wrap_pyfunction!(program, module)?)?;
        module.add_function(wrap_pyfunction!(find_programs, module)?)?;
        module.add_function(wrap_pyfunction!(drum_kits, module)?)?;
        module.add_function(wrap_pyfunction!(find_drum_kits, module)?)?;
        module.add_function(wrap_pyfunction!(percussion, module)?)?;
        module.add_function(wrap_pyfunction!(decode, module)?)?;
        Ok(())
    }
}
mod mpe {
    use super::*;
    use middy::mpe as model;
    pub(super) fn construct(
        object: &Bound<'_, PyAny>,
        fields: &Bound<'_, PyDict>,
        metadata: &Option<std::sync::Arc<crate::messages::Metadata>>,
    ) -> PyResult<Option<Py<PyAny>>> {
        crate::messages::construct_message!(object, metadata;
            ZoneConfiguration => ZoneConfiguration::new(&field(fields,"manager_channel")?, &field(fields,"members")?, optional_field(fields,"group")?.as_ref()));
        Ok(None)
    }
    #[doc = mpe_doc!(ZoneConfiguration)]
    #[pyclass(frozen, extends=Message, module="middy.mpe")]
    pub(super) struct ZoneConfiguration {
        pub(super) value: model::ZoneConfiguration,
    }
    #[pymethods]
    impl ZoneConfiguration {
        #[new]
        #[pyo3(signature=(*,manager_channel,members,group=None))]
        fn new(
            manager_channel: &Bound<'_, PyAny>,
            members: &Bound<'_, PyAny>,
            group: Option<&Bound<'_, PyAny>>,
        ) -> PyResult<crate::messages::MessageInitializer<Self>> {
            let mut value = model::ZoneConfiguration::new(int(manager_channel)?, int(members)?)
                .map_err(value_error)?;
            if let Some(g) = group {
                value = value.with_group(int(g)?).map_err(value_error)?;
            }
            Ok(crate::messages::MessageInitializer(Self { value }))
        }
        #[getter]
        #[doc = mpe_doc!(ZoneConfiguration.manager_channel)]
        fn manager_channel(&self) -> u8 {
            self.value.manager_channel()
        }
        #[getter]
        #[doc = mpe_doc!(ZoneConfiguration.members)]
        fn members(&self) -> u8 {
            self.value.members()
        }
        #[getter]
        #[doc = mpe_doc!(ZoneConfiguration.group)]
        fn group(&self) -> Option<u8> {
            self.value.group()
        }
        fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
            other
                .extract::<PyRef<'_, Self>>()
                .is_ok_and(|v| self.value == v.value)
        }
        fn __hash__(&self) -> u64 {
            hash(&self.value)
        }
        fn __repr__(slf: PyRef<'_, Self>) -> PyResult<String> {
            let py = slf.py();
            render(
                slf.into_pyobject(py)?.as_any(),
                "ZoneConfiguration",
                &["manager_channel", "members", "group"],
            )
        }
        #[pyo3(signature=(**changes))]
        #[doc = fields_doc!(replace)]
        fn replace<'py>(
            slf: PyRef<'py, Self>,
            changes: Option<&Bound<'py, PyDict>>,
        ) -> PyResult<Bound<'py, PyAny>> {
            let py = slf.py();
            replacement(
                slf.into_pyobject(py)?.as_any(),
                &["manager_channel", "members", "group"],
                changes,
            )
        }
        #[classattr]
        fn __match_args__() -> (&'static str, &'static str) {
            ("manager_channel", "members")
        }
        #[classattr]
        fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
            let d = PyDict::new(py);
            d.set_item("manager_channel", py.get_type::<PyInt>())?;
            d.set_item("members", py.get_type::<PyInt>())?;
            d.set_item(
                "group",
                py.import("typing")?
                    .getattr("Optional")?
                    .get_item(py.get_type::<PyInt>())?,
            )?;
            Ok(d)
        }
    }
    pub(super) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
        module.add_class::<ZoneConfiguration>()
    }
}
mod universal {
    use super::*;
    use middy::universal as model;
    classes! {universal_doc, "middy.universal";
        IdentityRequest {device_id:int=>number:PyInt};
        IdentityReply {device_id:int=>number:PyInt,manufacturer:manufacturer=>integer_tuple:PyTuple,family:int=>number:PyInt,model:int=>number:PyInt,revision:revision=>integer_tuple:PyTuple};
        MasterVolume {device_id:int=>number:PyInt,value:int=>number:PyInt};
        MasterFineTuning {device_id:int=>number:PyInt,value:int=>number:PyInt};
        MasterCoarseTuning {device_id:int=>number:PyInt,semitones:int=>number:PyInt};
    }
    #[pyfunction]
    #[doc = universal_doc!(decode)]
    fn decode(py: Python<'_>, message: &Bound<'_, PyAny>) -> PyResult<Option<Py<PyAny>>> {
        let raw = message.extract::<PyRef<'_, crate::messages::SysEx>>()?;
        model::decode(&raw.value)
            .map_err(value_error)?
            .map(|message| match message {
                model::UniversalMessage::IdentityRequest(value) => {
                    object(py, IdentityRequest { value })
                }
                model::UniversalMessage::IdentityReply(value) => {
                    object(py, IdentityReply { value })
                }
                model::UniversalMessage::MasterVolume(value) => object(py, MasterVolume { value }),
                model::UniversalMessage::MasterFineTuning(value) => {
                    object(py, MasterFineTuning { value })
                }
                model::UniversalMessage::MasterCoarseTuning(value) => {
                    object(py, MasterCoarseTuning { value })
                }
            })
            .transpose()
    }
    pub(super) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
        module.add_class::<IdentityRequest>()?;
        module.add_class::<IdentityReply>()?;
        module.add_class::<MasterVolume>()?;
        module.add_class::<MasterFineTuning>()?;
        module.add_class::<MasterCoarseTuning>()?;
        module.add_function(wrap_pyfunction!(decode, module)?)?;
        Ok(())
    }
}
mod timecode {
    use super::*;
    use middy::timecode as model;
    #[doc = timecode_doc!(FrameRate)]
    #[pyclass(eq, frozen, from_py_object, module = "middy.timecode")]
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum FrameRate {
        Fps24,
        Fps25,
        DropFrame30,
        Fps30,
    }
    pub(super) fn rate(value: &Bound<'_, PyAny>) -> PyResult<model::FrameRate> {
        Ok(match value.extract::<FrameRate>()? {
            FrameRate::Fps24 => model::FrameRate::Fps24,
            FrameRate::Fps25 => model::FrameRate::Fps25,
            FrameRate::DropFrame30 => model::FrameRate::DropFrame30,
            FrameRate::Fps30 => model::FrameRate::Fps30,
        })
    }
    pub(super) fn rate_object(
        py: Python<'_>,
        value: model::FrameRate,
    ) -> PyResult<Bound<'_, PyAny>> {
        Ok(Py::new(
            py,
            match value {
                model::FrameRate::Fps24 => FrameRate::Fps24,
                model::FrameRate::Fps25 => FrameRate::Fps25,
                model::FrameRate::DropFrame30 => FrameRate::DropFrame30,
                model::FrameRate::Fps30 => FrameRate::Fps30,
            },
        )?
        .into_bound(py)
        .into_any())
    }
    classes! {timecode_doc, "middy.timecode"; FullFrame {device_id:int=>number:PyInt,rate:rate=>rate_object:FrameRate,hours:int=>number:PyInt,minutes:int=>number:PyInt,seconds:int=>number:PyInt,frames:int=>number:PyInt};}
    #[pyfunction]
    #[doc = timecode_doc!(decode)]
    fn decode(py: Python<'_>, message: &Bound<'_, PyAny>) -> PyResult<Option<Py<PyAny>>> {
        let raw = message.extract::<PyRef<'_, crate::messages::SysEx>>()?;
        model::decode(&raw.value)
            .map_err(value_error)?
            .map(|value| object(py, FullFrame { value }))
            .transpose()
    }
    pub(super) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
        module.add_class::<FrameRate>()?;
        module.add_class::<FullFrame>()?;
        module.add_function(wrap_pyfunction!(decode, module)?)?;
        Ok(())
    }
}

pub fn register_gm(module: &Bound<'_, PyModule>) -> PyResult<()> {
    gm::register(module)?;
    engines::register_gm(module)
}
pub fn register_mpe(module: &Bound<'_, PyModule>) -> PyResult<()> {
    mpe::register(module)?;
    engines::register_mpe(module)
}
pub fn register_universal(module: &Bound<'_, PyModule>) -> PyResult<()> {
    universal::register(module)
}
pub fn register_timecode(module: &Bound<'_, PyModule>) -> PyResult<()> {
    timecode::register(module)?;
    engines::register_timecode(module)
}

macro_rules! primitives {
    ($($module:ident :: $name:ident),*)=>{
        pub fn encode_message(message:&Bound<'_,PyAny>)->Option<Vec<u8>> {$(if let Ok(value)=message.extract::<PyRef<'_,$module::$name>>() {return Some(value.value.encode().expect("validated system message"));})*engines::encode_message(message)}
    };
}
primitives!(
    gm::GmMode,
    universal::IdentityRequest,
    universal::IdentityReply,
    universal::MasterVolume,
    universal::MasterFineTuning,
    universal::MasterCoarseTuning,
    timecode::FullFrame
);
pub(crate) fn construct(
    object: &Bound<'_, PyAny>,
    fields: &Bound<'_, PyDict>,
    metadata: &Option<std::sync::Arc<crate::messages::Metadata>>,
) -> PyResult<Option<Py<PyAny>>> {
    for construct in [
        gm::construct,
        mpe::construct,
        universal::construct,
        timecode::construct,
        engines::construct,
    ] {
        if let Some(value) = construct(object, fields, metadata)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}
pub fn extract_command(
    command: &Bound<'_, PyAny>,
) -> PyResult<Option<middy::messages::AnyCommand>> {
    if let Ok(value) = command.extract::<PyRef<'_, mpe::ZoneConfiguration>>() {
        return Ok(Some(middy::messages::AnyCommand::ZoneConfiguration(
            value.value.clone(),
        )));
    }
    Ok(None)
}
pub(crate) fn zone_configuration_to_python(
    py: Python<'_>,
    value: middy::mpe::ZoneConfiguration,
    base: Message,
) -> PyResult<Py<PyAny>> {
    Ok(Py::new(
        py,
        PyClassInitializer::from(base).add_subclass(mpe::ZoneConfiguration { value }),
    )?
    .into_any())
}
fn object<T>(py: Python<'_>, value: T) -> PyResult<Py<PyAny>>
where
    T: pyo3::PyClass<BaseType = Message>,
{
    Ok(Py::new(
        py,
        PyClassInitializer::from(Message::default()).add_subclass(value),
    )?
    .into_any())
}
fn value_error(error: middy::messages::ValueError) -> PyErr {
    PyValueError::new_err(error.to_string())
}
fn int(value: &Bound<'_, PyAny>) -> PyResult<i64> {
    integer(value, "value")
}
fn number<T: for<'py> IntoPyObject<'py>>(py: Python<'_>, value: T) -> PyResult<Bound<'_, PyAny>> {
    value.into_bound_py_any(py)
}
fn integer_tuple<'py>(py: Python<'py>, values: &[u8]) -> PyResult<Bound<'py, PyAny>> {
    Ok(PyTuple::new(py, values.iter().copied())?.into_any())
}
fn manufacturer(value: &Bound<'_, PyAny>) -> PyResult<Vec<i64>> {
    sequence(value, 3)
}
fn revision(value: &Bound<'_, PyAny>) -> PyResult<Vec<i64>> {
    sequence(value, 4)
}
fn sequence(value: &Bound<'_, PyAny>, limit: usize) -> PyResult<Vec<i64>> {
    if !value.is_exact_instance_of::<PyTuple>()
        && !value.is_exact_instance_of::<pyo3::types::PyList>()
    {
        return Err(PyTypeError::new_err("expected a built-in list or tuple"));
    }
    if value.len()? > limit {
        return Err(PyValueError::new_err("too many bytes"));
    }
    value.try_iter()?.map(|value| int(&value?)).collect()
}
fn hash(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

pub(crate) fn register_control_engines(module: &Bound<'_, PyModule>) -> PyResult<()> {
    engines::register_controls(module)
}
