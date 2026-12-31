//! Python views of the native MIDI 2-only musical values.
use crate::messages::{field, integer, Message};
use middy::messages as model;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyInt, PyTuple};
include!("../crates/middy/src/midi2_values.rs");
macro_rules! read_field {
    (note, $v:ident) => {
        crate::notes::note_value($v)?
    };
    ($field:ident, $v:ident) => {
        integer($v, stringify!($field))?
    };
}
macro_rules! annotation {
    (note,$py:ident) => {
        $py.get_type::<crate::notes::Note>()
    };
    ($field:ident,$py:ident) => {
        $py.get_type::<PyInt>()
    };
}
macro_rules! field_value {
    (note,$py:ident,$v:expr) => {
        Ok(crate::notes::intern($py, $v)?.into_any())
    };
    ($field:ident,$py:ident,$v:expr) => {
        Ok(PyInt::new($py, $v).into_any().unbind())
    };
}

macro_rules! values {
    ($($name:ident [$first:expr,$second:expr] {$($field:ident:$ty:ty = $lo:literal ..= $hi:literal => [$word:literal,$shift:literal,$mask:literal,$bias:literal]),*};)*) => {
        $(#[doc = messages_doc!($name)] #[pyclass(frozen, extends=Message, module="middy.messages")]
        struct $name { value: model::$name }
        #[pymethods]
        impl $name {
            #[new]
            #[pyo3(signature=(*,$($field),*))]
            #[allow(clippy::too_many_arguments)]
            fn new($($field: &Bound<'_, PyAny>),*) -> PyResult<crate::messages::MessageInitializer<Self>> {
                Ok(crate::messages::MessageInitializer(Self {
                    value: model::$name::new($(read_field!($field,$field)),*).map_err(crate::ump::error)?,
                }))
            }
            $(#[getter] #[doc = messages_doc!($name.$field)] fn $field(&self,py:Python<'_>)->PyResult<Py<PyAny>>{field_value!($field,py,self.value.$field())})*
            #[getter] #[doc = messages_doc!($name.version)] fn version(&self) -> u8 { self.value.version() }
            #[doc = messages_doc!(Message.transpose)]
            #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
            fn transpose(slf: PyRef<'_, Self>, #[pyo3(from_py_with=crate::units::semitones)] semitones: i64, overflow:&str,
                #[pyo3(from_py_with=crate::notes::bound)] min: u8, #[pyo3(from_py_with=crate::notes::bound)] max: u8) -> PyResult<Py<PyAny>> {
                let overflow = crate::notes::transpose_options(overflow, min, max)?;
                let py = slf.py();
                let fields: &[&str] = &[$(stringify!($field)),*];
                if fields.contains(&"note") { crate::messages::transpose_note(slf.into_pyobject(py)?.as_any(), semitones, overflow) }
                else { Ok(slf.into_pyobject(py)?.into_any().unbind()) }
            }
            fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
                other.extract::<PyRef<'_, Self>>().is_ok_and(|v| self.value == v.value)
            }
            fn __hash__(&self) -> u64 { crate::messages::value_hash(&self.value) }
            fn __repr__(slf: PyRef<'_, Self>) -> PyResult<String> {
                let py = slf.py();
                crate::tuning::render(slf.into_pyobject(py)?.as_any(), stringify!($name), &[$(stringify!($field)),*])
            }
            #[pyo3(signature=(**changes))]
            #[doc = fields_doc!(replace)]
            fn replace<'py>(slf: PyRef<'py, Self>, changes: Option<&Bound<'py, PyDict>>) -> PyResult<Bound<'py, PyAny>> {
                let py = slf.py();
                crate::tuning::replacement(slf.into_pyobject(py)?.as_any(), &[$(stringify!($field)),*], changes)
            }
            #[classattr] fn __match_args__(py: Python<'_>) -> PyResult<Bound<'_, PyTuple>> {
                PyTuple::new(py, &[$(stringify!($field)),*])
            }
            #[classattr] fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
                let d = PyDict::new(py);
                $(d.set_item(stringify!($field),annotation!($field,py))?;)*
                d.set_item("version", py.get_type::<PyInt>())?;
                Ok(d)
            }
        })*
        fn extract_plain(v: &Bound<'_, PyAny>) -> Option<model::AnyMessage> {
            $(if let Ok(v) = v.extract::<PyRef<'_, $name>>() { return Some(model::AnyMessage::$name(v.value.clone())); })*
            None
        }
        fn plain_to_python(py: Python<'_>, value: model::AnyMessage, base: Message) -> PyResult<Py<PyAny>> {
            match value {
                $(model::AnyMessage::$name(value) => Ok(Py::new(py, PyClassInitializer::from(base).add_subclass($name { value }))?.into_any()),)*
                _ => unreachable!("MIDI 2-only semantic type"),
            }
        }
        fn construct_plain(object: &Bound<'_, PyAny>, fields: &Bound<'_, PyDict>, metadata: &Option<std::sync::Arc<crate::messages::Metadata>>) -> PyResult<Option<Py<PyAny>>> {
            crate::messages::construct_message!(object, metadata; $($name => $name::new($(&field(fields,stringify!($field))?),*)),*);
            Ok(None)
        }
        fn register_plain(module: &Bound<'_, PyModule>) -> PyResult<()> {
            $(module.add_class::<$name>()?;)*
            Ok(())
        }
    };
}
midi2_values!(values);

#[doc = messages_doc!(ControllerFamily)]
#[pyclass(eq, frozen, from_py_object, module = "middy.messages")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ControllerFamily {
    Registered,
    Assignable,
}
impl From<ControllerFamily> for model::ControllerFamily {
    fn from(value: ControllerFamily) -> Self {
        match value {
            ControllerFamily::Registered => Self::Registered,
            ControllerFamily::Assignable => Self::Assignable,
        }
    }
}
impl From<model::ControllerFamily> for ControllerFamily {
    fn from(value: model::ControllerFamily) -> Self {
        match value {
            model::ControllerFamily::Registered => Self::Registered,
            model::ControllerFamily::Assignable => Self::Assignable,
        }
    }
}
macro_rules! family_values {
    ($($name:ident [$first:expr,$second:expr] {$($field:ident:$ty:ty = $lo:literal ..= $hi:literal => [$word:literal,$shift:literal,$mask:literal,$bias:literal]),*};)*) => {
        $(#[doc = messages_doc!($name)] #[pyclass(frozen, extends=Message, module="middy.messages")]
        struct $name { value:model::$name }
        #[pymethods]
        impl $name {
            #[new] #[pyo3(signature=(*,$($field,)*family=ControllerFamily::Registered))]
            fn new($($field:&Bound<'_,PyAny>,)* family:ControllerFamily)->PyResult<crate::messages::MessageInitializer<Self>> {
                let value=model::$name::new_with_family($(read_field!($field,$field),)*family.into()).map_err(crate::ump::error)?;
                Ok(crate::messages::MessageInitializer(Self{value}))
            }
            $(#[getter] #[doc = messages_doc!($name.$field)] fn $field(&self,py:Python<'_>)->PyResult<Py<PyAny>>{field_value!($field,py,self.value.$field())})*
            #[getter] #[doc = messages_doc!($name.version)] fn version(&self)->u8 { 2 }
            #[getter] #[doc = messages_doc!($name.family)] fn family(&self)->ControllerFamily {self.value.family().into()}
            #[doc = messages_doc!(Message.transpose)]
            #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
            fn transpose(slf:PyRef<'_,Self>,#[pyo3(from_py_with=crate::units::semitones)] semitones:i64, overflow:&str,
                #[pyo3(from_py_with=crate::notes::bound)] min: u8, #[pyo3(from_py_with=crate::notes::bound)] max: u8)->PyResult<Py<PyAny>> {
                let overflow = crate::notes::transpose_options(overflow, min, max)?;
                let py=slf.py(); let fields:&[&str]=&[$(stringify!($field)),*];
                if fields.contains(&"note") {crate::messages::transpose_note(slf.into_pyobject(py)?.as_any(),semitones,overflow)} else {Ok(slf.into_pyobject(py)?.into_any().unbind())}
            }
            fn __eq__(&self,other:&Bound<'_,PyAny>)->bool {other.extract::<PyRef<'_,Self>>().is_ok_and(|v|self.value==v.value)}
            fn __hash__(&self)->u64 {crate::messages::value_hash(&self.value)}
            fn __repr__(slf:PyRef<'_,Self>)->PyResult<String> {let py=slf.py(); crate::tuning::render(slf.into_pyobject(py)?.as_any(),stringify!($name),&[$(stringify!($field),)*"family"])}
            #[pyo3(signature=(**changes))]
            #[doc = fields_doc!(replace)]
            fn replace<'py>(slf:PyRef<'py,Self>,changes:Option<&Bound<'py,PyDict>>)->PyResult<Bound<'py,PyAny>> {let py=slf.py();crate::tuning::replacement(slf.into_pyobject(py)?.as_any(),&[$(stringify!($field),)*"family"],changes)}
            #[classattr] fn __match_args__(py:Python<'_>)->PyResult<Bound<'_,PyTuple>> {PyTuple::new(py,[$(stringify!($field)),*])}
            #[classattr] fn __annotations__(py:Python<'_>)->PyResult<Bound<'_,PyDict>> {
                let fields=PyDict::new(py); $(fields.set_item(stringify!($field),annotation!($field,py))?;)*
                fields.set_item("family",py.get_type::<ControllerFamily>())?; fields.set_item("version",py.get_type::<PyInt>())?; Ok(fields)
            }
        })*
        pub(crate) fn extract(value:&Bound<'_,PyAny>)->Option<model::AnyMessage> {
            $(if let Ok(value)=value.extract::<PyRef<'_,$name>>() {return Some(model::AnyMessage::$name(value.value.clone()));})*
            extract_plain(value)
        }
        pub(crate) fn to_python(py:Python<'_>,value:model::AnyMessage,base:Message)->PyResult<Py<PyAny>> {
            match value {$(model::AnyMessage::$name(value)=>Ok(Py::new(py,PyClassInitializer::from(base).add_subclass($name{value}))?.into_any()),)*value=>plain_to_python(py,value,base)}
        }
        pub(crate) fn construct(object: &Bound<'_, PyAny>, fields: &Bound<'_, PyDict>, metadata: &Option<std::sync::Arc<crate::messages::Metadata>>) -> PyResult<Option<Py<PyAny>>> {
            crate::messages::construct_message!(object, metadata; $($name => $name::new($(&field(fields,stringify!($field))?,)* crate::messages::converted_field(fields,"family",|v|Ok(v.extract::<ControllerFamily>()?))?)),*);
            construct_plain(object, fields, metadata)
        }
        pub(crate) fn register(module:&Bound<'_,PyModule>)->PyResult<()> {register_plain(module)?; module.add_class::<ControllerFamily>()?; $(module.add_class::<$name>()?;)*Ok(())}
    };
}
controller_values!(family_values);
