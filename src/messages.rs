//! Frozen Python message classes backed by the shared Rust toolkit.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::controls::{ParameterFamily, StepDirection};

use middy::messages;
use middy::messages::PrimitiveMessage;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyInt, PyTuple};

#[doc = messages_doc!(Message)]
#[pyclass(frozen, subclass, module = "middy.messages")]
#[derive(Clone, Default)]
pub(crate) struct Message {
    metadata: Option<std::sync::Arc<Metadata>>,
}
#[derive(Clone, Default)]
pub(crate) struct Metadata {
    pub port: Option<std::sync::Arc<middy::events::PortInfo>>,
    pub timestamp: Option<middy::events::Timestamp>,
    pub stream: Option<std::sync::Arc<str>>,
    pub span: Option<middy::events::SourceSpan>,
}
impl Message {
    pub(crate) fn metadata(&self) -> Option<&std::sync::Arc<Metadata>> {
        self.metadata.as_ref()
    }
    pub(crate) fn from_metadata(metadata: Option<std::sync::Arc<Metadata>>) -> PyResult<Self> {
        if let Some(metadata) = &metadata {
            if metadata.stream.as_ref().is_some_and(|s| s.is_empty()) {
                return Err(PyValueError::new_err("empty stream identity"));
            }
            if let Some(span) = &metadata.span {
                span.validate(metadata.timestamp.as_ref())
                    .map_err(|e| PyValueError::new_err(e.to_string()))?;
            }
        }
        Ok(Self {
            metadata: metadata.filter(|m| {
                m.port.is_some() || m.timestamp.is_some() || m.stream.is_some() || m.span.is_some()
            }),
        })
    }
}

/// A validated value that can be allocated with default or replacement metadata.
pub(crate) struct MessageInitializer<T>(pub(crate) T);

impl<T: pyo3::PyClass<BaseType = Message>> From<MessageInitializer<T>> for PyClassInitializer<T> {
    fn from(value: MessageInitializer<T>) -> Self {
        PyClassInitializer::from(Message::default()).add_subclass(value.0)
    }
}

impl<'py, T: pyo3::PyClass<BaseType = Message>> IntoPyObject<'py> for MessageInitializer<T> {
    type Target = T;
    type Output = Bound<'py, T>;
    type Error = PyErr;

    fn into_pyobject(self, py: Python<'py>) -> PyResult<Self::Output> {
        Py::new(py, self).map(|v| v.into_bound(py))
    }
}

macro_rules! construct_message {
    ($object:expr, $metadata:expr; $($class:path => $initializer:expr),+ $(,)?) => {$({
        if $object.is_instance_of::<$class>() {
            let value = $initializer?.0;
            let base = $crate::messages::Message::from_metadata($metadata.clone())?;
            return Ok(Some(Py::new($object.py(),
                PyClassInitializer::from(base).add_subclass(value))?.into_any()));
        }
    })+};
}
pub(crate) use construct_message;

pub(crate) fn field<'py>(fields: &Bound<'py, PyDict>, name: &str) -> PyResult<Bound<'py, PyAny>> {
    fields
        .get_item(name)?
        .ok_or_else(|| PyTypeError::new_err(format!("missing field: {name}")))
}
pub(crate) fn optional_field<'py>(
    fields: &Bound<'py, PyDict>,
    name: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    Ok(fields.get_item(name)?.filter(|v| !v.is_none()))
}

pub(crate) fn argument_error(py: Python<'_>, name: &str, error: PyErr) -> PyErr {
    let _ = error
        .value(py)
        .call_method1("add_note", (format!("while processing '{name}'"),));
    error
}

pub(crate) fn converted_field<T>(
    fields: &Bound<'_, PyDict>,
    name: &str,
    convert: impl FnOnce(&Bound<'_, PyAny>) -> PyResult<T>,
) -> PyResult<T> {
    convert(&field(fields, name)?).map_err(|error| argument_error(fields.py(), name, error))
}

#[pymethods]
impl Message {
    #[getter]
    #[doc = messages_doc!(Message.port)]
    fn port(&self) -> Option<crate::ports::PortInfo> {
        self.metadata()
            .and_then(|m| m.port.clone())
            .map(|value| crate::ports::PortInfo { value })
    }
    #[doc = messages_doc!(Message.transpose)]
    #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
    fn transpose(
        slf: PyRef<'_, Self>,
        #[pyo3(from_py_with = crate::units::semitones)] semitones: i64,
        overflow: &str,
        #[pyo3(from_py_with=crate::notes::bound)] min: u8,
        #[pyo3(from_py_with=crate::notes::bound)] max: u8,
    ) -> PyResult<Py<PyAny>> {
        let _ = semitones;
        crate::notes::transpose_options(overflow, min, max)?;
        let py = slf.py();
        Ok(slf.into_pyobject(py)?.into_any().unbind())
    }
    #[getter]
    #[doc = messages_doc!(Message.timestamp)]
    fn timestamp(&self) -> Option<crate::event_values::Timestamp> {
        self.metadata()
            .and_then(|m| m.timestamp.clone())
            .map(|value| crate::event_values::Timestamp { value })
    }
    #[getter]
    #[doc = messages_doc!(Message.stream)]
    fn stream(&self) -> Option<&str> {
        self.metadata().and_then(|m| m.stream.as_deref())
    }
    #[getter]
    #[doc = messages_doc!(Message.span)]
    fn span(&self) -> Option<crate::event_values::SourceSpan> {
        self.metadata()
            .and_then(|m| m.span.clone())
            .map(|value| crate::event_values::SourceSpan { value })
    }
    #[new]
    fn new() -> PyResult<Self> {
        Err(PyTypeError::new_err("Message is abstract"))
    }
}

#[doc = messages_doc!(SysEx)]
#[pyclass(frozen, extends = Message, module = "middy.messages")]
pub(crate) struct SysEx {
    pub(crate) value: messages::SysEx,
}

#[pymethods]
impl SysEx {
    #[new]
    #[pyo3(signature = (data, *, group=None))]
    fn new(
        data: &Bound<'_, PyAny>,
        group: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<MessageInitializer<Self>> {
        let mut value = payload(data)?;
        if let Some(g) = group {
            value = value
                .with_group(integer(g, "group")?)
                .map_err(value_error)?;
        }
        Ok(MessageInitializer(Self { value }))
    }

    #[getter]
    #[doc = messages_doc!(SysEx.data)]
    fn data<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, self.value.data())
    }
    #[getter]
    #[doc = messages_doc!(SysEx.group)]
    fn group(&self) -> Option<u8> {
        self.value.group()
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let suffix = self
            .value
            .group()
            .map_or(String::new(), |g| format!(", group={g}"));
        Ok(format!("SysEx(data={}{})", self.data(py).repr()?, suffix))
    }

    fn __eq__(&self, other: &Bound<'_, PyAny>) -> PyResult<bool> {
        Ok(other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|other| self.value == other.value))
    }

    fn __hash__(&self) -> u64 {
        value_hash(&self.value)
    }

    #[pyo3(signature = (**changes))]
    #[doc = fields_doc!(replace)]
    fn replace<'py>(
        slf: PyRef<'py, Self>,
        changes: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        crate::tuning::replacement(slf.into_pyobject(py)?.as_any(), &["data", "group"], changes)
    }

    #[classattr]
    fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
        let annotations = PyDict::new(py);
        annotations.set_item("data", py.get_type::<PyBytes>())?;
        annotations.set_item(
            "group",
            py.import("typing")?
                .getattr("Optional")?
                .get_item(py.get_type::<PyInt>())?,
        )?;
        Ok(annotations)
    }

    #[classattr]
    fn __match_args__() -> (&'static str,) {
        ("data",)
    }
}

macro_rules! versioned_message {
    ($name:ident $signature:tt { $($required:ident),* } { $($optional:ident => $setter:ident),* } { $($extra:ident => $extra_setter:ident),* } $(; $($method:item)*)?) => {
        #[doc = messages_doc!($name)]
        #[pyclass(frozen, extends=Message, module="middy.messages")]
        struct $name { value: messages::$name }
        impl $name {
            fn from_value(value: messages::$name) -> Self { Self { value } }
            fn changed<'py>(slf: PyRef<'py,Self>, value: messages::$name) -> PyResult<Bound<'py,Self>> {
                let py=slf.py();
                let base=Message::clone(&slf.into_super());
                Bound::new(py,PyClassInitializer::from(base).add_subclass(Self {value}))
            }
            fn from_fields(fields: &Bound<'_, PyDict>) -> PyResult<MessageInitializer<Self>> {
                Self::new($(&field(fields,stringify!($required))?,)*
                    $(optional_field(fields,stringify!($optional))?.as_ref(),)*
                    optional_field(fields,"channel")?.as_ref(), converted_field(fields,"version",strict_integer)?,
                    optional_field(fields,"group")?.as_ref(),
                    $(optional_field(fields,stringify!($extra))?.as_ref(),)*)
            }
        }
        #[pymethods]
        impl $name {
            #[new]
            #[pyo3(signature=$signature)]
            #[allow(clippy::too_many_arguments)]
            fn new($($required: &Bound<'_, PyAny>,)* $($optional: Option<&Bound<'_, PyAny>>,)* channel: Option<&Bound<'_, PyAny>>, #[pyo3(from_py_with=strict_integer)] version: i64, group: Option<&Bound<'_, PyAny>>, $($extra: Option<&Bound<'_, PyAny>>),*) -> PyResult<MessageInitializer<Self>> {
                let mut value = match version {
                    1 => messages::$name::new($(crate::notes::note_value($required)?),*),
                    2 => messages::$name::new_midi2($(crate::notes::note_value($required)?),*),
                    _ => return Err(PyValueError::new_err("version must be 1 or 2")),
                }.map_err(value_error)?;
                $(if let Some(v) = $optional { value = value.$setter(integer(v,stringify!($optional))?).map_err(value_error)?; })*
                if let Some(v) = channel { value = value.with_channel(integer(v,"channel")?).map_err(value_error)?; }
                if let Some(v) = group { value = value.with_group(integer(v,"group")?).map_err(value_error)?; }
                $(if let Some(v) = $extra { value = value.$extra_setter(integer(v,stringify!($extra))?).map_err(value_error)?; })*
                Ok(MessageInitializer(Self { value }))
            }
            #[getter] #[doc = messages_doc!($name.channel)] fn channel(&self) -> Option<u8> { self.value.channel() }
            #[getter] #[doc = messages_doc!($name.version)] fn version(&self) -> u8 { self.value.version() }
            #[getter] #[doc = messages_doc!($name.group)] fn group(&self) -> Option<u8> { self.value.group() }
            $(#[getter] #[doc = messages_doc!($name.$required)] fn $required(&self,py:Python<'_>) -> PyResult<Py<crate::notes::Note>> {crate::notes::intern(py,self.value.$required())})*
            $(#[getter] #[doc = messages_doc!($name.$optional)] fn $optional(&self) -> i64 { i64::from(self.value.$optional()) })*
            $(#[getter] #[doc = messages_doc!($name.$extra)] fn $extra(&self) -> Option<i64> { self.value.$extra().map(i64::from) })*
            fn __eq__(&self, other:&Bound<'_,PyAny>) -> bool { other.extract::<PyRef<'_,Self>>().is_ok_and(|v| self.value==v.value) }
            fn __hash__(&self) -> u64 { value_hash(&self.value) }
            fn __repr__(slf:PyRef<'_,Self>) -> PyResult<String> {
                let py=slf.py();
                let mut fields = if slf.value.version()==1 { vec![$(stringify!($required),)* $(stringify!($optional),)* "channel"] } else { vec![$(stringify!($required),)* $(stringify!($optional),)* "channel", "version", "group", $(stringify!($extra)),*] };
                if slf.value.version()==1 && slf.value.group().is_some() { fields.push("group"); }
                crate::tuning::render(slf.into_pyobject(py)?.as_any(), stringify!($name), &fields)
            }
            #[pyo3(signature=(**changes))]
            #[doc = fields_doc!(replace)]
            fn replace<'py>(slf:PyRef<'py,Self>, changes:Option<&Bound<'py,PyDict>>) -> PyResult<Bound<'py,PyAny>> {
                if let Some(fields) = changes.filter(|d| d.len()==1) {
                    if let Some(channel)=fields.get_item("channel")? {
                        let value=slf.value.clone();
                        let value=if channel.is_none(){value.without_channel()} else {
                            value.with_channel(integer(&channel,"channel")?).map_err(value_error)?
                        };
                        return Ok(Self::changed(slf,value)?.into_any());
                    }
                }
                if slf.value.version() == 2 && changes.map(|c| c.get_item("group")).transpose()?.flatten().is_some_and(|v| v.is_none()) {
                    return Err(PyValueError::new_err("MIDI 2 requires a group"));
                }
                if let Some(v) = changes.map(|c| c.get_item("version")).transpose()?.flatten() {
                    if integer(&v,"version")? != i64::from(slf.value.version()) { return Err(PyValueError::new_err("version cannot change through replace; convert explicitly")); }
                }
                let py=slf.py();
                crate::tuning::replacement(slf.into_pyobject(py)?.as_any(), &[$(stringify!($required),)* $(stringify!($optional),)* "channel", "version", "group", $(stringify!($extra)),*],changes)
            }
            #[classattr] fn __annotations__(py:Python<'_>) -> PyResult<Bound<'_,PyDict>> {
                let d=PyDict::new(py);
                $(d.set_item(stringify!($required),py.get_type::<crate::notes::Note>())?;)* for field in [$(stringify!($optional),)* "version"] { d.set_item(field,py.get_type::<PyInt>())?; }
                for field in ["channel", "group", $(stringify!($extra)),*] { d.set_item(field,py.import("typing")?.getattr("Optional")?.get_item(py.get_type::<PyInt>())?)?; }
                Ok(d)
            }
            #[classattr] fn __match_args__(py:Python<'_>) -> PyResult<Bound<'_,PyTuple>> { PyTuple::new(py,[$(stringify!($required),)* $(stringify!($optional),)* "channel"]) }
            $($($method)*)?
        }
    };
}
pub(crate) fn transpose_note<'py>(
    value: &Bound<'py, PyAny>,
    semitones: i64,
    options: middy::TransposeOptions,
) -> PyResult<Py<PyAny>> {
    let py = value.py();
    let note = crate::notes::note_value(&value.getattr("note")?)?;
    if semitones == 0 && (options.min()..=options.max()).contains(&note.number()) {
        return Ok(value.clone().unbind());
    }
    let Some(shifted) = note
        .transpose_with(semitones, options)
        .map_err(crate::notes::range_error)?
    else {
        return Ok(py.None());
    };
    let changes = PyDict::new(py);
    changes.set_item("note", crate::notes::intern(py, shifted)?)?;
    Ok(value.call_method("replace", (), Some(&changes))?.unbind())
}

macro_rules! transpose_versioned {
    ($slf:ident,$semitones:ident,$overflow:ident,$min:ident,$max:ident) => {{
        let options = crate::notes::transpose_options($overflow, $min, $max)?;
        if $semitones == 0 && ($min..=$max).contains(&$slf.value.note().number()) {
            let py = $slf.py();
            return Ok($slf.into_pyobject(py)?.into_any().unbind());
        }
        let Some(value) = $slf
            .value
            .clone()
            .transpose_with($semitones, options)
            .map_err(crate::notes::range_error)?
        else {
            return Ok($slf.py().None());
        };
        Ok(Self::changed($slf, value)?.into_any().unbind())
    }};
}
macro_rules! versioned_note {
    ($name:ident) => {
        versioned_message! { $name (note, velocity=None, channel=None, *, version=1, group=None, attribute_type=None, attribute_data=None) {note} {velocity => with_velocity} {attribute_type => with_attribute_type, attribute_data => with_attribute_data};
            #[doc = messages_doc!(Message.transpose)]
            #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
            fn transpose(slf:PyRef<'_,Self>, #[pyo3(from_py_with=crate::units::semitones)] semitones:i64, overflow:&str,
                #[pyo3(from_py_with=crate::notes::bound)] min: u8, #[pyo3(from_py_with=crate::notes::bound)] max: u8) -> PyResult<Py<PyAny>> {
                transpose_versioned!(slf,semitones,overflow,min,max)
            }
        }
    };
}
versioned_note!(NoteOn);
versioned_note!(NoteOff);
versioned_message! { PolyPressure (note, pressure=None, channel=None, *, version=1, group=None) {note} {pressure => with_pressure} {};
    #[doc = messages_doc!(Message.transpose)]
    #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
    fn transpose(slf:PyRef<'_,Self>, #[pyo3(from_py_with=crate::units::semitones)] semitones:i64, overflow:&str,
        #[pyo3(from_py_with=crate::notes::bound)] min: u8, #[pyo3(from_py_with=crate::notes::bound)] max: u8) -> PyResult<Py<PyAny>> {
        transpose_versioned!(slf,semitones,overflow,min,max)
    }
}
#[doc = messages_doc!(ControlChange)]
#[pyclass(frozen, extends = Message, module = "middy.messages")]
pub(crate) struct ControlChange {
    value: messages::ControlChange,
}
impl ControlChange {
    fn from_value(value: messages::ControlChange) -> Self {
        Self { value }
    }
    fn from_fields(fields: &Bound<'_, PyDict>) -> PyResult<MessageInitializer<Self>> {
        Self::new(
            &field(fields, "controller")?,
            &field(fields, "value")?,
            optional_field(fields, "channel")?.as_ref(),
            converted_field(fields, "version", strict_integer)?,
            optional_field(fields, "group")?.as_ref(),
            optional_field(fields, "resolution")?.as_ref(),
        )
    }
}
#[pymethods]
impl ControlChange {
    #[new]
    #[pyo3(signature=(controller, value, channel=None, *, version=1, group=None, resolution=None))]
    fn new(
        controller: &Bound<'_, PyAny>,
        value: &Bound<'_, PyAny>,
        channel: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=strict_integer)] version: i64,
        group: Option<&Bound<'_, PyAny>>,
        resolution: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<MessageInitializer<Self>> {
        let controller = integer(controller, "controller")?;
        let number = integer(value, "value")?;
        let resolution = resolution.map(|v| integer(v, "resolution")).transpose()?;
        let mut value = match version {
            1 => messages::ControlChange::new_with(controller, number, resolution.unwrap_or(7)),
            2 => messages::ControlChange::new_midi2(controller, number)
                .and_then(|v| v.with_resolution(resolution.unwrap_or(32))),
            _ => return Err(PyValueError::new_err("version must be 1 or 2")),
        }
        .map_err(value_error)?;
        if let Some(v) = channel {
            value = value
                .with_channel(integer(v, "channel")?)
                .map_err(value_error)?;
        }
        if let Some(v) = group {
            value = value
                .with_group(integer(v, "group")?)
                .map_err(value_error)?;
        }
        Ok(MessageInitializer(Self { value }))
    }
    #[getter]
    #[doc = messages_doc!(ControlChange.controller)]
    fn controller(&self) -> u8 {
        self.value.controller()
    }
    #[getter]
    #[doc = messages_doc!(ControlChange.value)]
    fn value(&self) -> u32 {
        self.value.value()
    }
    #[getter]
    #[doc = messages_doc!(ControlChange.channel)]
    fn channel(&self) -> Option<u8> {
        self.value.channel()
    }
    #[getter]
    #[doc = messages_doc!(ControlChange.version)]
    fn version(&self) -> u8 {
        self.value.version()
    }
    #[getter]
    #[doc = messages_doc!(ControlChange.group)]
    fn group(&self) -> Option<u8> {
        self.value.group()
    }
    #[getter]
    #[doc = messages_doc!(ControlChange.resolution)]
    fn resolution(&self) -> u8 {
        self.value.resolution()
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| self.value == v.value)
    }
    fn __hash__(&self) -> u64 {
        value_hash(&self.value)
    }
    fn __repr__(slf: PyRef<'_, Self>) -> PyResult<String> {
        let py = slf.py();
        let mut fields = if slf.value.version() == 2 {
            vec![
                "controller",
                "value",
                "channel",
                "version",
                "group",
                "resolution",
            ]
        } else {
            vec!["controller", "value", "channel", "resolution"]
        };
        if slf.value.version() == 1 && slf.value.group().is_some() {
            fields.push("group");
        }
        crate::tuning::render(slf.into_pyobject(py)?.as_any(), "ControlChange", &fields)
    }
    #[pyo3(signature=(**changes))]
    #[doc = fields_doc!(replace)]
    fn replace<'py>(
        slf: PyRef<'py, Self>,
        changes: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        if slf.value.version() == 2
            && changes
                .map(|c| c.get_item("group"))
                .transpose()?
                .flatten()
                .is_some_and(|v| v.is_none())
        {
            return Err(PyValueError::new_err("MIDI 2 requires a group"));
        }
        if let Some(v) = changes
            .map(|c| c.get_item("version"))
            .transpose()?
            .flatten()
        {
            if integer(&v, "version")? != i64::from(slf.value.version()) {
                return Err(PyValueError::new_err(
                    "version cannot change through replace; convert explicitly",
                ));
            }
        }
        let py = slf.py();
        crate::tuning::replacement(
            slf.into_pyobject(py)?.as_any(),
            &[
                "controller",
                "value",
                "channel",
                "version",
                "group",
                "resolution",
            ],
            changes,
        )
    }
    #[classattr]
    fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
        let fields = PyDict::new(py);
        for name in ["controller", "value", "version", "resolution"] {
            fields.set_item(name, py.get_type::<PyInt>())?;
        }
        for name in ["channel", "group"] {
            fields.set_item(
                name,
                py.import("typing")?
                    .getattr("Optional")?
                    .get_item(py.get_type::<PyInt>())?,
            )?;
        }
        Ok(fields)
    }
    #[classattr]
    fn __match_args__() -> (&'static str, &'static str, &'static str) {
        ("controller", "value", "channel")
    }
}
#[doc = messages_doc!(ProgramChange)]
#[pyclass(frozen, extends = Message, module = "middy.messages")]
struct ProgramChange {
    value: messages::ProgramChange,
}
impl ProgramChange {
    fn from_value(value: messages::ProgramChange) -> Self {
        Self { value }
    }
    fn from_fields(fields: &Bound<'_, PyDict>) -> PyResult<MessageInitializer<Self>> {
        Self::new(
            converted_field(fields, "program", strict_integer)?,
            optional_field(fields, "channel")?.as_ref(),
            converted_field(fields, "version", strict_integer)?,
            optional_field(fields, "group")?.as_ref(),
            optional_field(fields, "bank_msb")?.as_ref(),
            optional_field(fields, "bank_lsb")?.as_ref(),
        )
    }
}
#[pymethods]
impl ProgramChange {
    #[new]
    #[pyo3(signature=(program, channel=None, *, version=1, group=None, bank_msb=None, bank_lsb=None))]
    fn new(
        #[pyo3(from_py_with=strict_integer)] program: i64,
        channel: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=strict_integer)] version: i64,
        group: Option<&Bound<'_, PyAny>>,
        bank_msb: Option<&Bound<'_, PyAny>>,
        bank_lsb: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<MessageInitializer<Self>> {
        let mut value = match version {
            1 => messages::ProgramChange::new(program),
            2 => messages::ProgramChange::new_midi2(program),
            _ => return Err(PyValueError::new_err("version must be 1 or 2")),
        }
        .map_err(value_error)?;
        match (bank_msb, bank_lsb) {
            (Some(msb), Some(lsb)) => {
                value = value
                    .with_bank(integer(msb, "bank_msb")?, integer(lsb, "bank_lsb")?)
                    .map_err(value_error)?
            }
            (None, None) => {}
            _ => {
                return Err(PyValueError::new_err(
                    "bank_msb and bank_lsb must be supplied together",
                ))
            }
        }
        if let Some(v) = channel {
            value = value
                .with_channel(integer(v, "channel")?)
                .map_err(value_error)?;
        }
        if let Some(v) = group {
            value = value
                .with_group(integer(v, "group")?)
                .map_err(value_error)?;
        }
        Ok(MessageInitializer(Self { value }))
    }
    #[getter]
    #[doc = messages_doc!(ProgramChange.program)]
    fn program(&self) -> u8 {
        self.value.program()
    }
    #[getter]
    #[doc = messages_doc!(ProgramChange.channel)]
    fn channel(&self) -> Option<u8> {
        self.value.channel()
    }
    #[getter]
    #[doc = messages_doc!(ProgramChange.group)]
    fn group(&self) -> Option<u8> {
        self.value.group()
    }
    #[getter]
    #[doc = messages_doc!(ProgramChange.version)]
    fn version(&self) -> u8 {
        self.value.version()
    }
    #[getter]
    #[doc = messages_doc!(ProgramChange.bank_msb)]
    fn bank_msb(&self) -> Option<u8> {
        self.value.bank_msb()
    }
    #[getter]
    #[doc = messages_doc!(ProgramChange.bank_lsb)]
    fn bank_lsb(&self) -> Option<u8> {
        self.value.bank_lsb()
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| self.value == v.value)
    }
    fn __hash__(&self) -> u64 {
        value_hash(&self.value)
    }
    fn __repr__(slf: PyRef<'_, Self>) -> PyResult<String> {
        let py = slf.py();
        let mut fields = vec!["program", "channel"];
        if slf.value.version() == 2 {
            fields.push("version");
        }
        if slf.value.group().is_some() {
            fields.push("group");
        }
        if slf.value.bank_msb().is_some() {
            fields.extend(["bank_msb", "bank_lsb"]);
        }
        crate::tuning::render(slf.into_pyobject(py)?.as_any(), "ProgramChange", &fields)
    }
    #[pyo3(signature=(**changes))]
    #[doc = fields_doc!(replace)]
    fn replace<'py>(
        slf: PyRef<'py, Self>,
        changes: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        if slf.value.version() == 2
            && changes
                .map(|c| c.get_item("group"))
                .transpose()?
                .flatten()
                .is_some_and(|v| v.is_none())
        {
            return Err(PyValueError::new_err("MIDI 2 requires a group"));
        }
        if let Some(v) = changes
            .map(|c| c.get_item("version"))
            .transpose()?
            .flatten()
        {
            if integer(&v, "version")? != i64::from(slf.value.version()) {
                return Err(PyValueError::new_err(
                    "version cannot change through replace; convert explicitly",
                ));
            }
        }
        let py = slf.py();
        crate::tuning::replacement(
            slf.into_pyobject(py)?.as_any(),
            &[
                "program", "channel", "version", "group", "bank_msb", "bank_lsb",
            ],
            changes,
        )
    }
    #[classattr]
    fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
        let fields = PyDict::new(py);
        for name in ["program", "version"] {
            fields.set_item(name, py.get_type::<PyInt>())?;
        }
        for name in ["channel", "group", "bank_msb", "bank_lsb"] {
            fields.set_item(
                name,
                py.import("typing")?
                    .getattr("Optional")?
                    .get_item(py.get_type::<PyInt>())?,
            )?;
        }
        Ok(fields)
    }
    #[classattr]
    fn __match_args__() -> (&'static str, &'static str) {
        ("program", "channel")
    }
}
versioned_message! { ChannelPressure (pressure=None, channel=None, *, version=1, group=None) {} {pressure => with_pressure} {} }
versioned_message! { PitchBend (value=None, channel=None, *, version=1, group=None) {} {value => with_value} {} }

macro_rules! message_classes {
    (NoteOn $signature:tt { $($field:ident),* }; $($rest:tt)*) => { message_classes! { $($rest)* } };
    (NoteOff $signature:tt { $($field:ident),* }; $($rest:tt)*) => { message_classes! { $($rest)* } };
    (PolyPressure $signature:tt { $($field:ident),* }; $($rest:tt)*) => { message_classes! { $($rest)* } };
    (ControlChange $signature:tt { $($field:ident),* }; $($rest:tt)*) => { message_classes! { $($rest)* } };
    (ProgramChange $signature:tt { $($field:ident),* }; $($rest:tt)*) => { message_classes! { $($rest)* } };
    (ChannelPressure $signature:tt { $($field:ident),* }; $($rest:tt)*) => { message_classes! { $($rest)* } };
    (PitchBend $signature:tt { $($field:ident),* }; $($rest:tt)*) => { message_classes! { $($rest)* } };
    ($name:ident $signature:tt { $($field:ident),* }; $($rest:tt)*) => {
            #[doc = messages_doc!($name)]
            #[pyclass(frozen, extends = Message, module = "middy.messages")]
            struct $name { value: messages::$name }
            impl $name {
                fn from_value(value: messages::$name) -> Self { Self { value } }
                fn from_fields(fields: &Bound<'_, PyDict>) -> PyResult<MessageInitializer<Self>> {
                    Self::new($(&field(fields,stringify!($field))?,)* optional_field(fields,"group")?.as_ref())
                }
            }

            #[pymethods]
            impl $name {
                #[new]
                #[pyo3(signature = ($($field,)* *, group=None))]
                fn new($($field: &Bound<'_, PyAny>,)* group: Option<&Bound<'_, PyAny>>) -> PyResult<MessageInitializer<Self>> {
                    let mut value = messages::$name::new($(integer($field, stringify!($field))?),*).map_err(value_error)?;
                    if let Some(g) = group { value = value.with_group(integer(g, "group")?).map_err(value_error)?; }
                    Ok(MessageInitializer(Self { value }))
                }
                $(#[getter]
                #[doc = messages_doc!($name.$field)]
                fn $field(&self) -> i64 { i64::from(self.value.$field()) })*
                #[getter] #[doc = messages_doc!($name.group)] fn group(&self) -> Option<u8> { self.value.group() }

                fn __repr__(&self) -> String {
                    let mut fields: Vec<String> = vec![$(format!("{}={}", stringify!($field), self.value.$field())),*];
                    if let Some(g) = self.value.group() { fields.push(format!("group={g}")); }
                    format!("{}({})", stringify!($name), fields.join(", "))
                }
                fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
                    other.extract::<PyRef<'_, Self>>().is_ok_and(|other| self.value == other.value)
                }
                fn __hash__(&self) -> u64 { value_hash(&self.value) }

                #[pyo3(signature = (**changes))]
                #[doc = fields_doc!(replace)]
                fn replace<'py>(slf: PyRef<'py, Self>, changes: Option<&Bound<'py, PyDict>>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        crate::tuning::replacement(slf.into_pyobject(py)?.as_any(), &[$(stringify!($field),)* "group"], changes)
    }
                #[classattr]
                fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
                    let annotations = PyDict::new(py);
                    $(annotations.set_item(stringify!($field), py.get_type::<PyInt>())?;)*
                    annotations.set_item("group", py.import("typing")?.getattr("Optional")?.get_item(py.get_type::<PyInt>())?)?;
                    Ok(annotations)
                }
                #[classattr]
                fn __match_args__(py: Python<'_>) -> PyResult<Bound<'_, PyTuple>> {
                    let names: &[&str] = &[$(stringify!($field)),*];
                    PyTuple::new(py, names)
                }
            }
        message_classes! { $($rest)* }
    };
    () => {};
}

macro_rules! short_messages {
    ($($name:ident $signature:tt { $($field:ident),* };)*) => {
        message_classes! { $($name $signature { $($field),* };)* }

        fn register_short(module: &Bound<'_, PyModule>) -> PyResult<()> {
            $(module.add_class::<$name>()?;)*
            Ok(())
        }

        pub fn encode_message(message: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
            if let Ok(message) = message.extract::<PyRef<'_, SysEx>>() {
                return message.value.encode().map_err(value_error);
            }
            $(if let Ok(message) = message.extract::<PyRef<'_, $name>>() {
                return message.value.encode().map_err(value_error);
            })*
            if let Some(message) = crate::messages_midi2::extract(message) {
                return message.encode().map_err(value_error);
            }
            if let Some(bytes) = crate::profiles::encode_message(message) { return Ok(bytes); }
            if let Some(bytes) = crate::ci::encode_message(message) { return Ok(bytes); }
            crate::tuning::encode_message(message)
        }

        pub(crate) fn extract_message(message: &Bound<'_, PyAny>) -> PyResult<messages::AnyMessage> {
            if let Some(v) = crate::messages_midi2::extract(message) { return Ok(v); }
            if let Ok(value) = message.extract::<PyRef<'_, SysEx>>() {return Ok(messages::AnyMessage::SysEx(value.value.clone()));}
            $(if let Ok(value) = message.extract::<PyRef<'_, $name>>() {return Ok(messages::AnyMessage::$name(value.value.clone()));})*
            Err(PyTypeError::new_err("expected a primitive MIDI 1.0 message"))
        }

        pub fn to_python(py: Python<'_>, message: messages::AnyMessage) -> PyResult<Py<PyAny>> {
            to_python_with_base(py, message, Message::default())
        }

        pub(crate) fn to_python_with_base(py: Python<'_>, message: messages::AnyMessage, base: Message) -> PyResult<Py<PyAny>> {
            match message {
                messages::AnyMessage::SysEx(value) => Ok(Py::new(py,
                    PyClassInitializer::from(base).add_subclass(SysEx { value }))?.into_any()),
                $(messages::AnyMessage::$name(value) => Ok(Py::new(py,
                    PyClassInitializer::from(base).add_subclass($name::from_value(value)))?.into_any()),)*
                v => crate::messages_midi2::to_python(py, v, base),
            }
        }

        pub(crate) fn copy_with_metadata(
            object: &Bound<'_, PyAny>,
            metadata: &Option<std::sync::Arc<Metadata>>,
        ) -> PyResult<Option<Py<PyAny>>> {
            macro_rules! copy_message {
                ($class:ident) => {
                    if let Ok(source) = object.cast::<$class>() {
                        let base = Message::from_metadata(metadata.clone())?;
                        let value = $class { value: source.get().value.clone() };
                        let initializer = PyClassInitializer::from(base).add_subclass(value);
                        return Ok(Some(Py::new(object.py(), initializer)?.into_any()));
                    }
                };
            }
            $(copy_message!($name);)*
            copy_message!(SysEx);
            copy_message!(ParameterSet);
            copy_message!(ParameterStep);
            Ok(None)
        }

        fn construct_primitive(object: &Bound<'_, PyAny>, fields: &Bound<'_, PyDict>, metadata: &Option<std::sync::Arc<Metadata>>) -> PyResult<Option<Py<PyAny>>> {
            construct_message!(object, metadata;
                SysEx => SysEx::new(&field(fields, "data")?, optional_field(fields, "group")?.as_ref()),
                $($name => $name::from_fields(fields),)*
                ParameterSet => ParameterSet::new(converted_field(fields,"parameter",strict_integer)?,converted_field(fields,"value",strict_integer)?,converted_field(fields,"resolution",strict_integer)?, optional_field(fields,"channel")?.as_ref(), converted_field(fields,"family",|v|Ok(v.extract()?))?, optional_field(fields,"group")?.as_ref()),
                ParameterStep => ParameterStep::new(converted_field(fields,"parameter",strict_integer)?,converted_field(fields,"direction",|v|Ok(v.extract()?))?, optional_field(fields,"channel")?.as_ref(), converted_field(fields,"family",|v|Ok(v.extract()?))?, optional_field(fields,"group")?.as_ref())
            );
            Ok(None)
        }
        pub(crate) fn construct(object: &Bound<'_, PyAny>, fields: &Bound<'_, PyDict>, metadata: &Option<std::sync::Arc<Metadata>>) -> PyResult<Py<PyAny>> {
            for construct in [
                construct_primitive,
                crate::messages_midi2::construct, crate::ump::construct,
                crate::tuning::construct, crate::profiles::construct, crate::ci::construct,
            ] {
                if let Some(value) = construct(object, fields, metadata)? { return Ok(value); }
            }
            Err(PyTypeError::new_err("unsupported native Message class"))
        }



    };
}

short_messages! {
    NoteOn (note, velocity=90, channel=None) { channel, note, velocity };
    NoteOff (note, velocity=0, channel=None) { channel, note, velocity };
    PolyPressure (note, pressure=0, channel=None) { channel, note, pressure };
    ControlChange (controller, value, channel=None) { channel, controller, value };
    ProgramChange (program, channel=None) { channel, program };
    ChannelPressure (pressure=0, channel=None) { channel, pressure };
    PitchBend (value=0, channel=None) { channel, value };
    QuarterFrame ( message_type, value) { message_type, value };
    SongPosition ( position) { position };
    SongSelect ( song) { song };
    TuneRequest () {};
    TimingClock () {};
    Start () {};
    Continue () {};
    Stop () {};
    ActiveSensing () {};
    SystemReset () {};
}

fn register_commands(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<ParameterSet>()?;
    module.add_class::<ParameterStep>()
}
pub(crate) fn command_to_python(
    py: Python<'_>,
    value: messages::AnyCommand,
    base: Message,
) -> PyResult<Py<PyAny>> {
    macro_rules! object {
        ($class:ident, $value:expr) => {
            Ok(Py::new(
                py,
                PyClassInitializer::from(base).add_subclass($class { value: $value }),
            )?
            .into_any())
        };
    }
    match value {
        messages::AnyCommand::ControlChange(value) => object!(ControlChange, value),
        messages::AnyCommand::ParameterSet(value) => object!(ParameterSet, value),
        messages::AnyCommand::ParameterStep(value) => object!(ParameterStep, value),
        messages::AnyCommand::ProgramChange(value) => object!(ProgramChange, value),
        messages::AnyCommand::ZoneConfiguration(value) => {
            crate::profiles::zone_configuration_to_python(py, value, base)
        }
    }
}
pub fn extract_command(command: &Bound<'_, PyAny>) -> PyResult<messages::AnyCommand> {
    macro_rules! extract { ($($name:ident),*) => { $(
        if let Ok(command) = command.extract::<PyRef<'_, $name>>() {
            return Ok(messages::AnyCommand::$name(command.value.clone()));
        }
    )* }; }
    extract!(ControlChange, ParameterSet, ParameterStep, ProgramChange);
    crate::profiles::extract_command(command)?
        .ok_or_else(|| PyTypeError::new_err("command must be a supported compound command"))
}

#[doc = messages_doc!(ParameterSet)]
#[pyclass(frozen, extends = Message, module = "middy.messages")]
struct ParameterSet {
    value: messages::ParameterSet,
}
#[pymethods]
impl ParameterSet {
    #[getter]
    #[doc = messages_doc!(ParameterSet.group)]
    fn group(&self) -> Option<u8> {
        self.value.group()
    }
    #[new]
    #[pyo3(signature=(parameter, value, resolution=14, channel=None, *, family=ParameterFamily::Rpn, group=None))]
    fn new(
        #[pyo3(from_py_with=strict_integer)] parameter: i64,
        #[pyo3(from_py_with=strict_integer)] value: i64,
        #[pyo3(from_py_with=strict_integer)] resolution: i64,
        channel: Option<&Bound<'_, PyAny>>,
        family: ParameterFamily,
        group: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<MessageInitializer<Self>> {
        let mut value = messages::ParameterSet::new(0, value)
            .and_then(|v| v.with_family(family.into()))
            .and_then(|v| v.with_parameter(parameter))
            .and_then(|v| v.with_resolution(resolution))
            .map_err(value_error)?;
        if let Some(g) = group {
            value = value
                .with_group(integer(g, "group")?)
                .map_err(value_error)?;
        }
        if let Some(channel) = channel {
            value = value
                .with_channel(integer(channel, "channel")?)
                .map_err(value_error)?;
        }
        Ok(MessageInitializer(Self { value }))
    }
    #[getter]
    #[doc = messages_doc!(ParameterSet.parameter)]
    fn parameter(&self) -> u16 {
        self.value.parameter()
    }
    #[getter]
    #[doc = messages_doc!(ParameterSet.value)]
    fn value(&self) -> u16 {
        self.value.value()
    }
    #[getter]
    #[doc = messages_doc!(ParameterSet.resolution)]
    fn resolution(&self) -> u8 {
        self.value.resolution()
    }
    #[getter]
    #[doc = messages_doc!(ParameterSet.channel)]
    fn channel(&self) -> Option<u8> {
        self.value.channel()
    }
    #[getter]
    #[doc = messages_doc!(ParameterSet.family)]
    fn family(&self) -> ParameterFamily {
        self.value.family().into()
    }
    fn __repr__(slf: PyRef<'_, Self>) -> PyResult<String> {
        let py = slf.py();
        crate::tuning::render(
            slf.into_pyobject(py)?.as_any(),
            "ParameterSet",
            &[
                "parameter",
                "value",
                "resolution",
                "channel",
                "family",
                "group",
            ],
        )
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| self.value == v.value)
    }
    fn __hash__(&self) -> u64 {
        value_hash(&self.value)
    }
    #[pyo3(signature=(**changes))]
    #[doc = fields_doc!(replace)]
    fn replace<'py>(
        slf: PyRef<'py, Self>,
        changes: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        crate::tuning::replacement(
            slf.into_pyobject(py)?.as_any(),
            &[
                "parameter",
                "value",
                "resolution",
                "channel",
                "family",
                "group",
            ],
            changes,
        )
    }
    #[classattr]
    fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
        let fields = PyDict::new(py);
        for name in ["parameter", "value", "resolution"] {
            fields.set_item(name, py.get_type::<PyInt>())?;
        }
        fields.set_item(
            "channel",
            py.import("typing")?
                .getattr("Optional")?
                .get_item(py.get_type::<PyInt>())?,
        )?;
        fields.set_item("family", py.get_type::<ParameterFamily>())?;
        fields.set_item(
            "group",
            py.import("typing")?
                .getattr("Optional")?
                .get_item(py.get_type::<PyInt>())?,
        )?;
        Ok(fields)
    }
    #[classattr]
    fn __match_args__() -> (&'static str, &'static str, &'static str, &'static str) {
        ("parameter", "value", "resolution", "channel")
    }
}

#[doc = messages_doc!(ParameterStep)]
#[pyclass(frozen, extends = Message, module = "middy.messages")]
struct ParameterStep {
    value: messages::ParameterStep,
}
#[pymethods]
impl ParameterStep {
    #[getter]
    #[doc = messages_doc!(ParameterStep.group)]
    fn group(&self) -> Option<u8> {
        self.value.group()
    }
    #[new]
    #[pyo3(signature=(parameter, direction=StepDirection::Increment, channel=None, *, family=ParameterFamily::Rpn, group=None))]
    fn new(
        #[pyo3(from_py_with=strict_integer)] parameter: i64,
        direction: StepDirection,
        channel: Option<&Bound<'_, PyAny>>,
        family: ParameterFamily,
        group: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<MessageInitializer<Self>> {
        let mut value = messages::ParameterStep::new(0)
            .and_then(|v| v.with_family(family.into()))
            .and_then(|v| v.with_parameter(parameter))
            .map_err(value_error)?
            .with_direction(direction.into());
        if let Some(g) = group {
            value = value
                .with_group(integer(g, "group")?)
                .map_err(value_error)?;
        }
        if let Some(channel) = channel {
            value = value
                .with_channel(integer(channel, "channel")?)
                .map_err(value_error)?;
        }
        Ok(MessageInitializer(Self { value }))
    }
    #[getter]
    #[doc = messages_doc!(ParameterStep.parameter)]
    fn parameter(&self) -> u16 {
        self.value.parameter()
    }
    #[getter]
    #[doc = messages_doc!(ParameterStep.direction)]
    fn direction(&self) -> StepDirection {
        self.value.direction().into()
    }
    #[getter]
    #[doc = messages_doc!(ParameterStep.family)]
    fn family(&self) -> ParameterFamily {
        self.value.family().into()
    }
    #[getter]
    #[doc = messages_doc!(ParameterStep.channel)]
    fn channel(&self) -> Option<u8> {
        self.value.channel()
    }
    fn __repr__(slf: PyRef<'_, Self>) -> PyResult<String> {
        let py = slf.py();
        crate::tuning::render(
            slf.into_pyobject(py)?.as_any(),
            "ParameterStep",
            &["parameter", "direction", "channel", "family", "group"],
        )
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| self.value == v.value)
    }
    fn __hash__(&self) -> u64 {
        value_hash(&self.value)
    }
    #[pyo3(signature=(**changes))]
    #[doc = fields_doc!(replace)]
    fn replace<'py>(
        slf: PyRef<'py, Self>,
        changes: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        crate::tuning::replacement(
            slf.into_pyobject(py)?.as_any(),
            &["parameter", "direction", "channel", "family", "group"],
            changes,
        )
    }
    #[classattr]
    fn __annotations__(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
        let annotations = PyDict::new(py);
        annotations.set_item("parameter", py.get_type::<PyInt>())?;
        annotations.set_item("direction", py.get_type::<StepDirection>())?;
        annotations.set_item(
            "channel",
            py.import("typing")?
                .getattr("Optional")?
                .get_item(py.get_type::<PyInt>())?,
        )?;
        annotations.set_item("family", py.get_type::<ParameterFamily>())?;
        annotations.set_item(
            "group",
            py.import("typing")?
                .getattr("Optional")?
                .get_item(py.get_type::<PyInt>())?,
        )?;
        Ok(annotations)
    }
    #[classattr]
    fn __match_args__() -> (&'static str, &'static str, &'static str) {
        ("parameter", "direction", "channel")
    }
}

pub(crate) fn parameter_set_to_python(
    py: Python<'_>,
    value: messages::ParameterSet,
) -> PyResult<Py<PyAny>> {
    Ok(Py::new(
        py,
        PyClassInitializer::from(Message::default()).add_subclass(ParameterSet { value }),
    )?
    .into_any())
}

pub fn integer(value: &Bound<'_, PyAny>, field: &str) -> PyResult<i64> {
    let value = crate::units::field(value, field)?;
    if !value.get_type().is(value.py().get_type::<PyInt>()) {
        return Err(PyTypeError::new_err(format!("{field} must be an int")));
    }
    value
        .extract::<i64>()
        .map_err(|_| PyValueError::new_err(format!("{field} is out of range")))
}

fn payload(data: &Bound<'_, PyAny>) -> PyResult<messages::SysEx> {
    let buffer = PyBuffer::<u8>::get(data)?;
    if buffer.dimensions() != 1 || !buffer.is_c_contiguous() {
        return Err(PyTypeError::new_err(
            "data must be a one-dimensional contiguous unsigned-byte buffer",
        ));
    }
    messages::SysEx::new(buffer.to_vec(data.py())?).map_err(value_error)
}

pub(crate) fn value_error(error: messages::ValueError) -> PyErr {
    PyValueError::new_err(error.to_string())
}

pub(crate) fn value_hash(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[doc = messages_doc!(TimedNote)]
#[pyclass(frozen, module = "middy.messages")]
struct TimedNote {
    duration: AuthoredDuration,
    attack: Py<NoteOn>,
    start: AuthoredDuration,
    bends: Vec<AuthoredBend>,
}

struct AuthoredBend {
    at: AuthoredDuration,
    semitones: f64,
    value: i64,
}

impl TimedNote {
    fn copy_bends(&self, py: Python<'_>) -> Vec<AuthoredBend> {
        self.bends
            .iter()
            .map(|bend| AuthoredBend {
                at: bend.at.clone_ref(py),
                semitones: bend.semitones,
                value: bend.value,
            })
            .collect()
    }

    fn with_attack(&self, py: Python<'_>, attack: Py<NoteOn>) -> Self {
        Self {
            duration: self.duration.clone_ref(py),
            attack,
            start: self.start.clone_ref(py),
            bends: self.copy_bends(py),
        }
    }

    fn shifted(
        slf: PyRef<'_, Self>,
        semitones: i64,
        options: middy::TransposeOptions,
    ) -> PyResult<Option<Py<Self>>> {
        let py = slf.py();
        let attack = slf.attack.borrow(py);
        if semitones == 0 && (options.min()..=options.max()).contains(&attack.value.note().number())
        {
            drop(attack);
            return Ok(Some(slf.into_pyobject(py)?.unbind()));
        }
        let Some(value) = attack
            .value
            .clone()
            .transpose_with(semitones, options)
            .map_err(crate::notes::range_error)?
        else {
            return Ok(None);
        };
        let shifted = NoteOn::changed(attack, value)?.unbind();
        Ok(Some(Py::new(py, slf.with_attack(py, shifted))?))
    }
}

#[pymethods]
impl TimedNote {
    #[new]
    #[pyo3(signature=(duration, note, velocity=90, channel=None, *, start=None))]
    fn new(
        py: Python<'_>,
        duration: &Bound<'_, PyAny>,
        note: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=strict_integer)] velocity: i64,
        channel: Option<&Bound<'_, PyAny>>,
        start: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let zero = PyInt::new(py, 0);
        let start = start.unwrap_or(zero.as_any());
        Ok(Self {
            duration: AuthoredDuration::new(duration)?,
            start: AuthoredDuration::new(start)?,
            bends: Vec::new(),
            attack: Py::new(
                py,
                NoteOn::new(
                    note,
                    Some(velocity.into_pyobject(py)?.as_any()),
                    channel,
                    1,
                    None,
                    None,
                    None,
                )?,
            )?,
        })
    }
    #[getter]
    #[doc = messages_doc!(TimedNote.duration)]
    fn duration(&self, py: Python<'_>) -> Py<PyAny> {
        self.duration.authored.clone_ref(py)
    }
    #[getter]
    #[doc = messages_doc!(TimedNote.start)]
    fn start(&self, py: Python<'_>) -> Py<PyAny> {
        self.start.authored.clone_ref(py)
    }
    #[pyo3(signature=(**changes))]
    #[doc = messages_doc!(TimedNote.replace)]
    fn replace<'py>(slf: PyRef<'py, Self>, changes: Option<&Bound<'py, PyDict>>) -> PyResult<Self> {
        let py = slf.py();
        let bends = slf.copy_bends(py);
        let replacement = crate::tuning::replacement(
            slf.into_pyobject(py)?.as_any(),
            &["duration", "note", "velocity", "channel", "start"],
            changes,
        )?;
        let replacement = replacement.cast::<Self>()?.get();
        Ok(Self {
            duration: replacement.duration.clone_ref(py),
            attack: replacement.attack.clone_ref(py),
            start: replacement.start.clone_ref(py),
            bends,
        })
    }
    #[doc = messages_doc!(TimedNote.bend)]
    fn bend(&self, at: &Bound<'_, PyAny>, semitones: f64) -> PyResult<Self> {
        let py = at.py();
        let at = AuthoredDuration::new(at)?;
        let value = messages::bend_value(semitones).map_err(value_error)?;
        let mut note = self.with_attack(py, self.attack.clone_ref(py));
        note.bends.push(AuthoredBend {
            at,
            semitones,
            value,
        });
        Ok(note)
    }
    #[doc = messages_doc!(TimedNote.transpose)]
    #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
    fn transpose(
        slf: PyRef<'_, Self>,
        #[pyo3(from_py_with=crate::units::semitones)] semitones: i64,
        overflow: &str,
        #[pyo3(from_py_with=crate::notes::bound)] min: u8,
        #[pyo3(from_py_with=crate::notes::bound)] max: u8,
    ) -> PyResult<Option<Py<Self>>> {
        Self::shifted(
            slf,
            semitones,
            crate::notes::transpose_options(overflow, min, max)?,
        )
    }
    #[getter]
    #[doc = messages_doc!(TimedNote.note)]
    fn note(&self, py: Python<'_>) -> PyResult<Py<crate::notes::Note>> {
        self.attack.borrow(py).note(py)
    }
    #[getter]
    #[doc = messages_doc!(TimedNote.velocity)]
    fn velocity(&self, py: Python<'_>) -> i64 {
        self.attack.borrow(py).velocity()
    }
    #[getter]
    #[doc = messages_doc!(TimedNote.channel)]
    fn channel(&self, py: Python<'_>) -> Option<i64> {
        self.attack.borrow(py).channel().map(i64::from)
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> PyResult<bool> {
        let Ok(other_note) = other.cast::<Self>() else {
            return Ok(false);
        };
        let py = other.py();
        let other_note = other_note.get();
        if self.attack.borrow(py).value != other_note.attack.borrow(py).value
            || !self
                .duration
                .parsed
                .bind(py)
                .eq(other_note.duration.parsed.bind(py))?
            || !self
                .start
                .parsed
                .bind(py)
                .eq(other_note.start.parsed.bind(py))?
            || self.bends.len() != other_note.bends.len()
        {
            return Ok(false);
        }
        for (bend, other_bend) in self.bends.iter().zip(&other_note.bends) {
            if bend.value != other_bend.value
                || !bend.at.parsed.bind(py).eq(other_bend.at.parsed.bind(py))?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn __hash__(&self, py: Python<'_>) -> PyResult<u64> {
        let mut hasher = DefaultHasher::new();
        self.attack.borrow(py).value.hash(&mut hasher);
        self.duration.parsed.bind(py).hash()?.hash(&mut hasher);
        self.start.parsed.bind(py).hash()?.hash(&mut hasher);
        for bend in &self.bends {
            bend.at.parsed.bind(py).hash()?.hash(&mut hasher);
            bend.value.hash(&mut hasher);
        }
        Ok(hasher.finish())
    }
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        use std::fmt::Write as _;
        let mut representation = format!(
            "TimedNote(duration={}, note={}, velocity={}, channel={}",
            self.duration.authored.bind(py).repr()?,
            self.note(py)?.bind(py).repr()?,
            self.velocity(py),
            self.channel(py)
                .map_or_else(|| "None".into(), |v| v.to_string())
        );
        if !self.start.authored.bind(py).eq(0)? {
            write!(
                representation,
                ", start={}",
                self.start.authored.bind(py).repr()?
            )
            .expect("writing to a String succeeds");
        }
        representation.push(')');
        for bend in &self.bends {
            write!(
                representation,
                ".bend(at={}, semitones={:?})",
                bend.at.authored.bind(py).repr()?,
                bend.semitones,
            )
            .expect("writing to a String succeeds");
        }
        Ok(representation)
    }
}

#[doc = messages_doc!(Chord)]
#[pyclass(frozen, module = "middy.messages")]
struct Chord {
    notes: Py<PyTuple>,
}

#[pymethods]
impl Chord {
    #[new]
    #[pyo3(signature=(*notes))]
    fn new(notes: &Bound<'_, PyTuple>) -> PyResult<Self> {
        for note in notes {
            note.cast::<TimedNote>()?;
        }
        Ok(Self {
            notes: notes.clone().unbind(),
        })
    }

    #[getter]
    #[doc = messages_doc!(Chord.notes)]
    fn notes(&self, py: Python<'_>) -> Py<PyTuple> {
        self.notes.clone_ref(py)
    }

    fn __eq__(&self, other: &Bound<'_, PyAny>) -> PyResult<bool> {
        let Ok(other_chord) = other.cast::<Self>() else {
            return Ok(false);
        };
        let py = other.py();
        self.notes.bind(py).eq(other_chord.get().notes.bind(py))
    }

    fn __hash__(&self, py: Python<'_>) -> PyResult<isize> {
        self.notes.bind(py).hash()
    }

    #[pyo3(signature=(**changes))]
    #[doc = messages_doc!(Chord.replace)]
    fn replace(&self, py: Python<'_>, changes: Option<&Bound<'_, PyDict>>) -> PyResult<Self> {
        let mut notes = self.notes.bind(py).clone();
        if let Some(changes) = changes {
            for (name, value) in changes {
                let name = name.extract::<&str>()?;
                if name != "notes" {
                    return Err(PyTypeError::new_err(format!("unknown field: {name}")));
                }
                notes = py.get_type::<PyTuple>().call1((value,))?.cast_into()?;
            }
        }
        Self::new(&notes)
    }

    #[doc = messages_doc!(Chord.transpose)]
    #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
    fn transpose(
        slf: PyRef<'_, Self>,
        #[pyo3(from_py_with=crate::units::semitones)] semitones: i64,
        overflow: &str,
        #[pyo3(from_py_with=crate::notes::bound)] min: u8,
        #[pyo3(from_py_with=crate::notes::bound)] max: u8,
    ) -> PyResult<Option<Py<Self>>> {
        let py = slf.py();
        let options = crate::notes::transpose_options(overflow, min, max)?;
        let original = slf.notes.bind(py);
        if semitones == 0 && min == 0 && max == 127 && !original.is_empty() {
            return Ok(Some(slf.into_pyobject(py)?.unbind()));
        }
        let mut notes = Vec::with_capacity(original.len());
        for item in original {
            if let Some(note) = TimedNote::shifted(item.extract()?, semitones, options)? {
                notes.push(note);
            }
        }
        if notes.is_empty() && options.overflow() == middy::NoteOverflow::Drop {
            return Ok(None);
        }
        Ok(Some(Py::new(
            py,
            Self {
                notes: PyTuple::new(py, notes)?.unbind(),
            },
        )?))
    }
}

type FractionParts = (i128, i128);
type AuthoredPlan = (Vec<(FractionParts, Py<PyAny>)>, FractionParts, u8);

#[pyfunction]
pub(crate) fn schedule_notes(
    value: &Bound<'_, PyAny>,
    beat_period: &Bound<'_, PyAny>,
    channel: Option<u8>,
    limit: usize,
    encoding: crate::packets::Encoding,
) -> PyResult<AuthoredPlan> {
    use middy::events::Rational;
    let py = value.py();
    let resolve = |duration: &AuthoredDuration| -> PyResult<Rational> {
        let parsed = duration.parsed.bind(py);
        let amount = parsed.get_item(0)?;
        let amount = if parsed.get_item(1)?.is_truthy()? {
            amount.mul(beat_period)?
        } else {
            amount
        };
        let n = amount.getattr("numerator")?.extract()?;
        let d = amount.getattr("denominator")?.extract()?;
        Rational::new(n, d).map_err(|error| PyValueError::new_err(error.to_string()))
    };
    let mut remaining = limit;
    let mut resolve_note = |note: PyRef<'_, TimedNote>| -> PyResult<messages::ResolvedNote> {
        remaining = remaining
            .checked_sub(note.bends.len().saturating_add(2))
            .ok_or_else(|| PyValueError::new_err("untimed playback exceeds the sequence limit"))?;
        let mut resolved = messages::ResolvedNote::new(
            note.attack.borrow(py).value.clone(),
            resolve(&note.start)?,
            resolve(&note.duration)?,
        )
        .map_err(value_error)?;
        for bend in &note.bends {
            resolved
                .bend(resolve(&bend.at)?, bend.semitones)
                .map_err(value_error)?;
        }
        Ok(resolved)
    };
    let notes = if let Ok(chord) = value.extract::<PyRef<'_, Chord>>() {
        chord
            .notes
            .bind(py)
            .iter()
            .map(|note| resolve_note(note.extract()?))
            .collect::<PyResult<_>>()?
    } else {
        vec![resolve_note(value.extract()?)?]
    };
    let plan = messages::schedule_notes(&notes, channel, encoding.native())
        .map_err(|error| PyValueError::new_err(error.to_string()))?;
    if plan.events.len() > limit {
        return Err(PyValueError::new_err(
            "untimed playback exceeds the sequence limit",
        ));
    }
    let parts = |v: Rational| (v.numerator(), v.denominator());
    let events = plan
        .events
        .into_iter()
        .map(|(at, message)| Ok((parts(at), crate::event_values::to_python(py, message)?)))
        .collect::<PyResult<_>>()?;
    Ok((events, parts(plan.duration), plan.members))
}

#[doc = messages_doc!(Rest)]
#[pyclass(frozen, module = "middy.messages")]
struct Rest {
    duration: AuthoredDuration,
}
#[pymethods]
impl Rest {
    #[new]
    #[pyo3(signature=(duration))]
    fn new(duration: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(Self {
            duration: AuthoredDuration::new(duration)?,
        })
    }
    #[getter]
    #[doc = messages_doc!(Rest.duration)]
    fn duration(&self, py: Python<'_>) -> Py<PyAny> {
        self.duration.authored.clone_ref(py)
    }
    #[pyo3(signature=(**changes))]
    #[doc = messages_doc!(Rest.replace)]
    fn replace<'py>(
        slf: PyRef<'py, Self>,
        changes: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        crate::tuning::replacement(slf.into_pyobject(py)?.as_any(), &["duration"], changes)
    }
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Rest(duration={})",
            self.duration.authored.bind(py).repr()?
        ))
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> PyResult<bool> {
        let Ok(other_rest) = other.cast::<Self>() else {
            return Ok(false);
        };
        let py = other.py();
        self.duration
            .parsed
            .bind(py)
            .eq(other_rest.get().duration.parsed.bind(py))
    }
    fn __hash__(&self, py: Python<'_>) -> PyResult<isize> {
        self.duration.parsed.bind(py).hash()
    }
}

struct AuthoredDuration {
    authored: Py<PyAny>,
    parsed: Py<PyTuple>,
}

impl AuthoredDuration {
    fn new(value: &Bound<'_, PyAny>) -> PyResult<Self> {
        let py = value.py();
        let normalized = py
            .import("middy._units")?
            .getattr("musical_duration")?
            .call1((value,))?;
        let (amount, unit) = normalized.extract::<(Py<PyAny>, Option<&str>)>()?;
        Ok(Self {
            authored: value.clone().unbind(),
            parsed: (amount, unit == Some("beat")).into_pyobject(py)?.unbind(),
        })
    }

    fn clone_ref(&self, py: Python<'_>) -> Self {
        Self {
            authored: self.authored.clone_ref(py),
            parsed: self.parsed.clone_ref(py),
        }
    }
}

pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Message>()?;
    module.add_class::<TimedNote>()?;
    module.add_class::<Chord>()?;
    module.add_class::<Rest>()?;
    module.add_class::<SysEx>()?;
    register_short(module)?;
    register_commands(module)?;
    crate::messages_midi2::register(module)?;
    Ok(())
}

#[cfg(test)]
#[test]
fn python_representation_contract_and_measurements() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn count_allocations(
        class: *mut pyo3::ffi::PyTypeObject,
        count: pyo3::ffi::Py_ssize_t,
    ) -> *mut pyo3::ffi::PyObject {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { pyo3::ffi::PyType_GenericAlloc(class, count) }
    }

    struct RestoreAllocator(*mut pyo3::ffi::PyTypeObject, pyo3::ffi::allocfunc);
    impl Drop for RestoreAllocator {
        fn drop(&mut self) {
            unsafe { (*self.0).tp_alloc = Some(self.1) };
        }
    }

    Python::initialize();
    Python::attach(|py| {
        let module = PyModule::new(py, "middy.messages").unwrap();
        register(&module).unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test/native");
        PyModule::import(py, "sys")
            .unwrap()
            .getattr("path")
            .unwrap()
            .call_method1("insert", (0, path.to_str().unwrap()))
            .unwrap();
        let fixture = PyModule::import(py, "middy_messages").unwrap();
        fixture
            .getattr("verify")
            .unwrap()
            .call1((&module,))
            .map_err(|error| error.display(py))
            .unwrap();
        let note = module.getattr("NoteOn").unwrap().call1((60,)).unwrap();
        let class = py.get_type::<NoteOn>().as_type_ptr();
        // The GIL stays held while this class's allocator is temporarily replaced.
        let original = unsafe { (*class).tp_alloc.unwrap() };
        assert!(std::ptr::fn_addr_eq(
            original,
            pyo3::ffi::PyType_GenericAlloc as pyo3::ffi::allocfunc
        ));
        let restore = RestoreAllocator(class, original);
        unsafe { (*class).tp_alloc = Some(count_allocations) };
        let changes = PyDict::new(py);
        changes.set_item("stream", "keyboard").unwrap();
        changes.set_item("note", 61).unwrap();
        ALLOCATIONS.store(0, Ordering::Relaxed);
        let tagged = note.call_method("replace", (), Some(&changes)).unwrap();
        assert_eq!(ALLOCATIONS.load(Ordering::Relaxed), 1);
        assert_eq!(tagged.getattr("note").unwrap().extract::<u8>().unwrap(), 61);
        assert_eq!(note.getattr("note").unwrap().extract::<u8>().unwrap(), 60);
        assert_eq!(
            tagged
                .getattr("stream")
                .unwrap()
                .extract::<String>()
                .unwrap(),
            "keyboard"
        );
        ALLOCATIONS.store(0, Ordering::Relaxed);
        let copied = tagged.call_method0("replace").unwrap();
        assert_eq!(ALLOCATIONS.load(Ordering::Relaxed), 1);
        assert!(copied.eq(&tagged).unwrap());
        changes.set_item("note", 128).unwrap();
        ALLOCATIONS.store(0, Ordering::Relaxed);
        assert!(tagged.call_method("replace", (), Some(&changes)).is_err());
        assert_eq!(ALLOCATIONS.load(Ordering::Relaxed), 0);
        drop(restore);
        let results = fixture
            .getattr("measure")
            .unwrap()
            .call1((&module,))
            .unwrap();
        println!("prototype: {results}");
        println!(
            "Rust value sizes: NoteOn={}, SysEx={}",
            std::mem::size_of::<messages::NoteOn>(),
            std::mem::size_of::<messages::SysEx>()
        );
    });
}

pub(crate) fn strict_integer(value: &Bound<'_, PyAny>) -> PyResult<i64> {
    integer(value, "value")
}
