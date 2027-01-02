//! One pure UMP namespace backed by Rust-owned values. No native MIDI runtime.
use crate::messages::{self, field, integer, Message};
use crate::tuning::{render, replacement};
use middy::ump as model;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyInt, PyList, PyTuple};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
include!("../crates/middy/src/ump_values.rs");

macro_rules! note_methods {
    ($name:ident; [$($all:ident),*]; [note $(, $rest:ident)*]; {$($methods:item)*}) => {
        value_methods_impl!($name; $($all),*; {
            $($methods)*
            #[doc = messages_doc!(Message.transpose)]
            #[pyo3(signature=(semitones=0, *, overflow="drop", min=0, max=127))]
            fn transpose(slf: PyRef<'_, Self>, #[pyo3(from_py_with = crate::units::semitones)] semitones: i64, overflow:&str,
                #[pyo3(from_py_with=crate::notes::bound)] min: u8, #[pyo3(from_py_with=crate::notes::bound)] max: u8) -> PyResult<Py<PyAny>> {
                let py = slf.py();
                messages::transpose_note(slf.into_pyobject(py)?.as_any(), semitones, crate::notes::transpose_options(overflow, min, max)?)
            }
        });
    };
    ($name:ident; [$($all:ident),*]; [$field:ident $(, $rest:ident)*]; {$($methods:item)*}) => {
        note_methods!($name; [$($all),*]; [$($rest),*]; {$($methods)*});
    };
    ($name:ident; [$($all:ident),*]; []; {$($methods:item)*}) => {
        value_methods_impl!($name; $($all),*; {$($methods)*});
    };
}
macro_rules! value_methods {
    ($name:ident; $($field:ident),*; {$($methods:item)*}) => {
        note_methods!($name; [$($field),*]; [$($field),*]; {$($methods)*});
    };
}
macro_rules! value_methods_impl {
    ($name:ident; $($field:ident),*; {$($methods:item)*})=>{
        #[pymethods]
        impl $name {
            $($methods)*
            fn __eq__(&self,other:&Bound<'_,PyAny>)->bool{other.extract::<PyRef<'_,Self>>().is_ok_and(|v|self.value==v.value)}
            fn __hash__(&self)->u64{hash(&self.value)}
            fn __repr__(slf:PyRef<'_,Self>)->PyResult<String>{let py=slf.py();render(slf.into_pyobject(py)?.as_any(),stringify!($name),&[$(stringify!($field)),*])}
            #[pyo3(signature=(**changes))]
            #[doc = fields_doc!(replace)]
            fn replace<'py>(slf:PyRef<'py,Self>,changes:Option<&Bound<'py,PyDict>>)->PyResult<Bound<'py,PyAny>>{let py=slf.py();replacement(slf.into_pyobject(py)?.as_any(),&[$(stringify!($field)),*],changes)}
            #[classattr]fn __match_args__(py:Python<'_>)->PyResult<Bound<'_,PyTuple>>{let fields:&[&str]=&[$(stringify!($field)),*];PyTuple::new(py,fields)}
        }
    };
}
macro_rules! scalar {
    (Noop [$first:expr,$second:expr] {}; $($name:ident [$a:expr,$b:expr] {$($field:ident:$ty:ty = $lo:literal ..= $hi:literal => [$word:literal,$shift:literal,$mask:literal,$bias:literal]),*};)*)=>{
        #[doc = ump_doc!(Noop)]
        #[pyclass(frozen,extends=Message,module="middy.ump")]
        struct Noop {value:model::Noop}
        value_methods!(Noop;;{#[new]fn new()->crate::messages::MessageInitializer<Self>{crate::messages::MessageInitializer(Self{value:model::Noop::new().expect("constant Noop")})}});
        $(#[doc = ump_doc!($name)] #[pyclass(frozen,extends=Message,module="middy.ump")]
        struct $name{value:model::$name}
        value_methods!($name;$($field),*;{
            #[new]#[pyo3(signature=(*,$($field),*))]
            #[allow(clippy::too_many_arguments)]
            fn new($($field:&Bound<'_,PyAny>),*)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:model::$name::new($(integer($field,stringify!($field))?),*).map_err(error)?}))}
            $(#[getter]#[doc = ump_doc!($name.$field)] fn $field(&self)->$ty{self.value.$field()})*
            #[classattr]fn __annotations__(py:Python<'_>)->PyResult<Bound<'_,PyDict>>{let d=PyDict::new(py);$(d.set_item(stringify!($field),py.get_type::<PyInt>())?;)*Ok(d)}
        });)*
        pub(crate) fn extract(value:&Bound<'_,PyAny>)->PyResult<model::PacketValue>{
            if let Ok(v)=value.extract::<PyRef<'_,Noop>>(){return Ok(model::PacketValue::Noop(v.value.clone()));}
            $(if let Ok(v)=value.extract::<PyRef<'_,$name>>(){return Ok(model::PacketValue::$name(v.value.clone()));})*
            extract_packet(value)
        }
        pub(crate) fn to_python(py:Python<'_>,value:model::PacketValue,base:Message)->PyResult<Py<PyAny>>{match value{
            model::PacketValue::Noop(value)=>Ok(Py::new(py,PyClassInitializer::from(base).add_subclass(Noop{value}))?.into_any()),

            $(model::PacketValue::$name(value)=>Ok(Py::new(py,PyClassInitializer::from(base).add_subclass($name{value}))?.into_any()),)*
            model::PacketValue::SysEx7(value)=>Ok(Py::new(py,PyClassInitializer::from(base).add_subclass(SysEx7Packet{value}))?.into_any()),
            model::PacketValue::SysEx8(value)=>Ok(Py::new(py,PyClassInitializer::from(base).add_subclass(SysEx8Packet{value}))?.into_any()),
            model::PacketValue::MixedDataSet(value)=>Ok(Py::new(py,PyClassInitializer::from(base).add_subclass(MixedDataSet{value}))?.into_any()),
            model::PacketValue::FlexData(value)=>Ok(Py::new(py,PyClassInitializer::from(base).add_subclass(FlexData{value}))?.into_any()),
            model::PacketValue::Stream(value)=>Ok(Py::new(py,PyClassInitializer::from(base).add_subclass(StreamMessage{value}))?.into_any()),
            model::PacketValue::Opaque(value)=>Ok(Py::new(py,PyClassInitializer::from(base).add_subclass(OpaquePacket{value}))?.into_any()),
        }}
        pub(crate) fn construct(object: &Bound<'_, PyAny>, fields: &Bound<'_, PyDict>, metadata: &Option<std::sync::Arc<crate::messages::Metadata>>) -> PyResult<Option<Py<PyAny>>> {
            crate::messages::construct_message!(object, metadata;
                Noop => Ok::<_, PyErr>(Noop::new()),
                $($name => $name::new($(&field(fields,stringify!($field))?),*),)*
                SysEx7Packet => SysEx7Packet::new(object.py(), &field(fields,"group")?, &field(fields,"format")?, &field(fields,"data")?),
                SysEx8Packet => SysEx8Packet::new(object.py(), &field(fields,"group")?, &field(fields,"format")?, &field(fields,"stream_id")?, &field(fields,"data")?, crate::messages::converted_field(fields,"aborted",boolean)?),
                MixedDataSet => MixedDataSet::new(object.py(), &field(fields,"group")?, &field(fields,"header")?, &field(fields,"mds_id")?, &field(fields,"data")?),
                FlexData => FlexData::new(&field(fields,"group")?, &field(fields,"format")?, &field(fields,"channel")?, &field(fields,"status_bank")?, &field(fields,"status")?, &field(fields,"data")?),
                StreamMessage => StreamMessage::new(object.py(), &field(fields,"format")?, &field(fields,"status")?, &field(fields,"data")?),
                OpaquePacket => OpaquePacket::new(&field(fields,"words")?));
            Ok(None)
        }
        pub(crate) fn register(module:&Bound<'_,PyModule>)->PyResult<()>{module.add_class::<Noop>()?;$(module.add_class::<$name>()?;)*register_packets(module)}
    };
}
scalar_values!(scalar);
#[doc = ump_doc!(SysEx7Packet)]
#[pyclass(frozen,extends=Message,module="middy.ump")]
struct SysEx7Packet {
    value: model::SysEx7Packet,
}
value_methods!(SysEx7Packet;group,format,data;{
    #[new]#[pyo3(signature=(*,group,format,data))]
    fn new(py:Python<'_>,group:&Bound<'_,PyAny>,format:&Bound<'_,PyAny>,data:&Bound<'_,PyAny>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:model::SysEx7Packet::new(int(group)?,int(format)?,buffer(py,data,6)?).map_err(error)?}))}
    #[getter]#[doc = ump_doc!(SysEx7Packet.group)] fn group(&self)->u8{self.value.group()}#[getter]#[doc = ump_doc!(SysEx7Packet.format)] fn format(&self)->u8{self.value.format()}
    #[getter]#[doc = ump_doc!(SysEx7Packet.data)] fn data<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,self.value.data())}
});
#[doc = ump_doc!(SysEx8Packet)]
#[pyclass(frozen,extends=Message,module="middy.ump")]
struct SysEx8Packet {
    value: model::SysEx8Packet,
}
value_methods!(SysEx8Packet;group,format,stream_id,data,aborted;{
    #[new]#[pyo3(signature=(*,group,format,stream_id,data,aborted=false))]
    fn new(py:Python<'_>,group:&Bound<'_,PyAny>,format:&Bound<'_,PyAny>,stream_id:&Bound<'_,PyAny>,data:&Bound<'_,PyAny>,#[pyo3(from_py_with=boolean)] aborted:bool)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:model::SysEx8Packet::new(int(group)?,int(format)?,int(stream_id)?,buffer(py,data,13)?,aborted).map_err(error)?}))}
    #[getter]#[doc = ump_doc!(SysEx8Packet.group)] fn group(&self)->u8{self.value.group()}#[getter]#[doc = ump_doc!(SysEx8Packet.format)] fn format(&self)->u8{self.value.format()}#[getter]#[doc = ump_doc!(SysEx8Packet.stream_id)] fn stream_id(&self)->u8{self.value.stream_id()}#[getter]#[doc = ump_doc!(SysEx8Packet.aborted)] fn aborted(&self)->bool{self.value.aborted()}
    #[getter]#[doc = ump_doc!(SysEx8Packet.data)] fn data<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,self.value.data())}
});
#[doc = ump_doc!(MixedDataSet)]
#[pyclass(frozen,extends=Message,module="middy.ump")]
struct MixedDataSet {
    value: model::MixedDataSet,
}
value_methods!(MixedDataSet;group,header,mds_id,data;{
    #[new]#[pyo3(signature=(*,group,header,mds_id,data))]
    fn new(py:Python<'_>,group:&Bound<'_,PyAny>,header:&Bound<'_,PyAny>,mds_id:&Bound<'_,PyAny>,data:&Bound<'_,PyAny>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:model::MixedDataSet::new(int(group)?,boolean(header)?,int(mds_id)?,buffer(py,data,14)?).map_err(error)?}))}
    #[getter]#[doc = ump_doc!(MixedDataSet.group)] fn group(&self)->u8{self.value.group()}#[getter]#[doc = ump_doc!(MixedDataSet.header)] fn header(&self)->bool{self.value.header()}#[getter]#[doc = ump_doc!(MixedDataSet.mds_id)] fn mds_id(&self)->u8{self.value.mds_id()}
    #[getter]#[doc = ump_doc!(MixedDataSet.data)] fn data<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,self.value.data())}
});
#[doc = ump_doc!(FlexData)]
#[pyclass(frozen,extends=Message,module="middy.ump")]
struct FlexData {
    value: model::FlexData,
}
value_methods!(FlexData;group,format,channel,status_bank,status,data;{
    #[new]#[pyo3(signature=(*,group,format,channel,status_bank,status,data))]
    fn new(group:&Bound<'_,PyAny>,format:&Bound<'_,PyAny>,channel:&Bound<'_,PyAny>,status_bank:&Bound<'_,PyAny>,status:&Bound<'_,PyAny>,data:&Bound<'_,PyAny>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:model::FlexData::new(int(group)?,int(format)?,optional_int(channel)?,int(status_bank)?,int(status)?,words(data,3)?).map_err(error)?}))}
    #[getter]#[doc = ump_doc!(FlexData.group)] fn group(&self)->u8{self.value.group()}#[getter]#[doc = ump_doc!(FlexData.format)] fn format(&self)->u8{self.value.format()}#[getter]#[doc = ump_doc!(FlexData.channel)] fn channel(&self)->Option<u8>{self.value.channel()}#[getter]#[doc = ump_doc!(FlexData.status_bank)] fn status_bank(&self)->u8{self.value.status_bank()}#[getter]#[doc = ump_doc!(FlexData.status)] fn status(&self)->u8{self.value.status()}
    #[getter]#[doc = ump_doc!(FlexData.data)] fn data<'py>(&self,py:Python<'py>)->PyResult<Bound<'py,PyTuple>>{tuple(py,self.value.data())}
});
#[doc = ump_doc!(StreamMessage)]
#[pyclass(frozen,extends=Message,module="middy.ump")]
struct StreamMessage {
    value: model::StreamMessage,
}
value_methods!(StreamMessage;format,status,data;{
    #[new]#[pyo3(signature=(*,format,status,data))]
    fn new(py:Python<'_>,format:&Bound<'_,PyAny>,status:&Bound<'_,PyAny>,data:&Bound<'_,PyAny>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:model::StreamMessage::new(int(format)?,int(status)?,buffer(py,data,14)?).map_err(error)?}))}
    #[getter]#[doc = ump_doc!(StreamMessage.format)] fn format(&self)->u8{self.value.format()}#[getter]#[doc = ump_doc!(StreamMessage.status)] fn status(&self)->u16{self.value.status()}
    #[getter]#[doc = ump_doc!(StreamMessage.data)] fn data<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,self.value.data())}
});
#[doc = ump_doc!(OpaquePacket)]
#[pyclass(frozen,extends=Message,module="middy.ump")]
struct OpaquePacket {
    value: model::OpaquePacket,
}
value_methods!(OpaquePacket;words;{
    #[new]#[pyo3(signature=(*,words))]
    fn new(words:&Bound<'_,PyAny>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:model::OpaquePacket::new(self::words(words,4)?).map_err(error)?}))}
    #[getter]#[doc = ump_doc!(OpaquePacket.words)] fn words<'py>(&self,py:Python<'py>)->PyResult<Bound<'py,PyTuple>>{tuple(py,self.value.words())}
});
fn extract_packet(value: &Bound<'_, PyAny>) -> PyResult<model::PacketValue> {
    if let Ok(v) = value.extract::<PyRef<'_, SysEx7Packet>>() {
        return Ok(model::PacketValue::SysEx7(v.value.clone()));
    }
    if let Ok(v) = value.extract::<PyRef<'_, SysEx8Packet>>() {
        return Ok(model::PacketValue::SysEx8(v.value.clone()));
    }
    if let Ok(v) = value.extract::<PyRef<'_, MixedDataSet>>() {
        return Ok(model::PacketValue::MixedDataSet(v.value.clone()));
    }
    if let Ok(v) = value.extract::<PyRef<'_, FlexData>>() {
        return Ok(model::PacketValue::FlexData(v.value.clone()));
    }
    if let Ok(v) = value.extract::<PyRef<'_, StreamMessage>>() {
        return Ok(model::PacketValue::Stream(v.value.clone()));
    }
    if let Ok(v) = value.extract::<PyRef<'_, OpaquePacket>>() {
        return Ok(model::PacketValue::Opaque(v.value.clone()));
    }
    Err(PyTypeError::new_err("expected a middy.ump message"))
}
#[pyfunction]
#[doc = ump_doc!(encode)]
fn encode<'py>(py: Python<'py>, message: &Bound<'_, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    tuple(
        py,
        &model::encode(&crate::event_values::extract(message)?).map_err(error)?,
    )
}
#[pyfunction]
#[pyo3(signature=(words,*,preserve_undecodable=false))]
#[doc = ump_doc!(decode)]
fn decode(
    py: Python<'_>,
    words: &Bound<'_, PyAny>,
    #[pyo3(from_py_with=boolean)] preserve_undecodable: bool,
) -> PyResult<Py<PyAny>> {
    crate::event_values::to_python(
        py,
        model::decode(&self::words(words, 4)?, preserve_undecodable).map_err(error)?,
    )
}
#[pyfunction]
#[pyo3(signature=(data,*,byteorder))]
#[doc = ump_doc!(bytes_to_words)]
fn bytes_to_words<'py>(
    py: Python<'py>,
    data: &Bound<'_, PyAny>,
    byteorder: &str,
) -> PyResult<Bound<'py, PyTuple>> {
    tuple(
        py,
        &model::bytes_to_words(&buffer(py, data, usize::MAX)?, little_endian(byteorder)?)
            .map_err(error)?,
    )
}
#[pyfunction]
#[pyo3(signature=(words,*,byteorder))]
#[doc = ump_doc!(words_to_bytes)]
fn words_to_bytes<'py>(
    py: Python<'py>,
    words: &Bound<'_, PyAny>,
    byteorder: &str,
) -> PyResult<Bound<'py, PyBytes>> {
    Ok(PyBytes::new(
        py,
        &model::words_to_bytes(&self::words(words, usize::MAX)?, little_endian(byteorder)?),
    ))
}
#[pyfunction]
#[pyo3(signature=(message,*,payload_limit=model::DEFAULT_SYSEX_PAYLOAD_LIMIT))]
#[doc = ump_doc!(packetize_sysex7)]
fn packetize_sysex7(
    py: Python<'_>,
    message: PyRef<'_, messages::SysEx>,
    #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
) -> PyResult<Vec<Py<PyAny>>> {
    model::packetize_sysex7(&message.value, Some(payload_limit))
        .map_err(error)?
        .into_iter()
        .map(|value| object(py, SysEx7Packet { value }))
        .collect()
}
#[pyfunction]
#[pyo3(signature=(*,group,stream_id,data,payload_limit=model::DEFAULT_SYSEX_PAYLOAD_LIMIT))]
#[doc = ump_doc!(packetize_sysex8)]
fn packetize_sysex8(
    py: Python<'_>,
    group: &Bound<'_, PyAny>,
    stream_id: &Bound<'_, PyAny>,
    data: &Bound<'_, PyAny>,
    #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
) -> PyResult<Vec<Py<PyAny>>> {
    model::packetize_sysex8(
        int(group)?,
        int(stream_id)?,
        &buffer(py, data, payload_limit)?,
        Some(payload_limit),
    )
    .map_err(error)?
    .into_iter()
    .map(|value| object(py, SysEx8Packet { value }))
    .collect()
}
#[pyfunction]
#[pyo3(signature=(*,group,channel,status_bank,status,text))]
#[doc = ump_doc!(packetize_flex_text)]
fn packetize_flex_text(
    py: Python<'_>,
    group: &Bound<'_, PyAny>,
    channel: &Bound<'_, PyAny>,
    status_bank: &Bound<'_, PyAny>,
    status: &Bound<'_, PyAny>,
    text: &str,
) -> PyResult<Vec<Py<PyAny>>> {
    model::packetize_flex_text(
        int(group)?,
        optional_int(channel)?,
        int(status_bank)?,
        int(status)?,
        text,
    )
    .map_err(error)?
    .into_iter()
    .map(|value| object(py, FlexData { value }))
    .collect()
}
#[pyfunction]
#[pyo3(signature=(*,status,function_block,text))]
#[doc = ump_doc!(packetize_stream_text)]
fn packetize_stream_text(
    py: Python<'_>,
    status: &Bound<'_, PyAny>,
    function_block: &Bound<'_, PyAny>,
    text: &str,
) -> PyResult<Vec<Py<PyAny>>> {
    model::packetize_stream_text(int(status)?, optional_int(function_block)?, text)
        .map_err(error)?
        .into_iter()
        .map(|value| object(py, StreamMessage { value }))
        .collect()
}

#[doc = ump_doc!(DecodeDiagnostic)]
#[pyclass(frozen, module = "middy.ump")]
struct DecodeDiagnostic {
    value: model::DecodeDiagnostic,
}
#[pymethods]
impl DecodeDiagnostic {
    #[getter]
    #[doc = ump_doc!(DecodeDiagnostic.word_offset)]
    fn word_offset(&self) -> usize {
        self.value.word_offset
    }
    #[getter]
    #[doc = ump_doc!(DecodeDiagnostic.reason)]
    fn reason(&self) -> &str {
        &self.value.reason
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| self.value == v.value)
    }
    fn __hash__(&self) -> u64 {
        hash(&self.value)
    }
}
#[doc = ump_doc!(Decoder)]
#[pyclass(module = "middy.ump")]
struct Decoder {
    value: model::Decoder,
}
#[pymethods]
impl Decoder {
    #[new]
    #[pyo3(signature=(*,preserve_undecodable=false))]
    fn new(#[pyo3(from_py_with=boolean)] preserve_undecodable: bool) -> Self {
        Self {
            value: model::Decoder::new(preserve_undecodable),
        }
    }
    #[doc = ump_doc!(Decoder.feed)]
    fn feed(&mut self, py: Python<'_>, words: &Bound<'_, PyAny>) -> PyResult<Vec<Py<PyAny>>> {
        decode_outputs(py, self.value.feed(&self::words(words, usize::MAX)?))
    }
    #[doc = ump_doc!(Decoder.finish)]
    fn finish(&mut self, py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
        decode_outputs(py, self.value.finish())
    }
    #[doc = ump_doc!(Decoder.reset)]
    fn reset(&mut self) {
        self.value.reset();
    }
}
fn decode_outputs(py: Python<'_>, values: Vec<model::DecodeOutput>) -> PyResult<Vec<Py<PyAny>>> {
    values
        .into_iter()
        .map(|v| match v {
            model::DecodeOutput::Message(v) => crate::event_values::to_python(py, v),
            model::DecodeOutput::Diagnostic(value) => {
                Ok(Py::new(py, DecodeDiagnostic { value })?.into_any())
            }
        })
        .collect()
}
macro_rules! enums {
    ($($name:ident{$($variant:ident),*};)*)=>{$(
        #[doc = ump_doc!($name)]
        #[pyclass(eq,frozen,from_py_object,module="middy.ump")]
        #[derive(Clone,Copy,PartialEq,Eq)]
        enum $name{$($variant),*}
        impl From<model::$name> for $name{fn from(v:model::$name)->Self{match v{$(model::$name::$variant=>Self::$variant),*}}}
    )*};
}
enums! {DataKind{SysEx7,SysEx8,FlexData,StreamText};AssemblyDiagnostic{Interrupted,UnexpectedContinuation,Aborted,PayloadLimit,StreamLimit,MalformedText,TooManyPackets,Truncated};}
#[doc = ump_doc!(AssembledData)]
#[pyclass(frozen, module = "middy.ump")]
struct AssembledData {
    value: model::AssembledData,
}
#[pymethods]
impl AssembledData {
    #[getter]
    #[doc = ump_doc!(AssembledData.kind)]
    fn kind(&self) -> DataKind {
        self.value.kind.into()
    }
    #[getter]
    #[doc = ump_doc!(AssembledData.group)]
    fn group(&self) -> Option<u8> {
        self.value.group
    }
    #[getter]
    #[doc = ump_doc!(AssembledData.channel)]
    fn channel(&self) -> Option<u8> {
        self.value.channel
    }
    #[getter]
    #[doc = ump_doc!(AssembledData.stream_id)]
    fn stream_id(&self) -> Option<u8> {
        self.value.stream_id
    }
    #[getter]
    #[doc = ump_doc!(AssembledData.function_block)]
    fn function_block(&self) -> Option<u8> {
        self.value.function_block
    }
    #[getter]
    #[doc = ump_doc!(AssembledData.status_bank)]
    fn status_bank(&self) -> Option<u8> {
        self.value.status_bank
    }
    #[getter]
    #[doc = ump_doc!(AssembledData.status)]
    fn status(&self) -> Option<u16> {
        self.value.status
    }
    #[getter]
    #[doc = ump_doc!(AssembledData.data)]
    fn data<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.value.data)
    }
    #[getter]
    #[doc = ump_doc!(AssembledData.text)]
    fn text(&self) -> Option<&str> {
        self.value.text()
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| self.value == v.value)
    }
    fn __hash__(&self) -> u64 {
        hash(&self.value)
    }
}
pub(crate) fn assembly_outputs(
    py: Python<'_>,
    values: Vec<model::AssemblyItem>,
) -> PyResult<Vec<Py<PyAny>>> {
    values
        .into_iter()
        .map(|v| match v {
            model::AssemblyItem::Data(value) => {
                Ok(Py::new(py, AssembledData { value })?.into_any())
            }
            model::AssemblyItem::Diagnostic(v) => {
                Ok(Py::new(py, AssemblyDiagnostic::from(v))?.into_any())
            }
        })
        .collect()
}
#[doc = ump_doc!(Capabilities)]
#[pyclass(frozen, module = "middy.ump")]
struct Capabilities {
    value: model::Capabilities,
}
value_methods!(Capabilities;midi1,midi2,sysex8_streams;{
    #[new]#[pyo3(signature=(*,midi1,midi2,sysex8_streams))]
    fn new(midi1:&Bound<'_,PyAny>,midi2:&Bound<'_,PyAny>,sysex8_streams:&Bound<'_,PyAny>)->PyResult<Self>{Ok(Self{value:model::Capabilities::new(boolean(midi1)?,boolean(midi2)?,int(sysex8_streams)?).map_err(error)?})}
    #[getter]#[doc = ump_doc!(Capabilities.midi1)] fn midi1(&self)->bool{self.value.midi1}#[getter]#[doc = ump_doc!(Capabilities.midi2)] fn midi2(&self)->bool{self.value.midi2}#[getter]#[doc = ump_doc!(Capabilities.sysex8_streams)] fn sysex8_streams(&self)->u8{self.value.sysex8_streams}
    #[doc = ump_doc!(Capabilities.supports)]
    fn supports(&self,message:&Bound<'_,PyAny>)->PyResult<Option<bool>>{Ok(self.value.supports(&crate::event_values::extract(message)?))}
});
fn register_packets(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add(
        "DEFAULT_SYSEX_PAYLOAD_LIMIT",
        model::DEFAULT_SYSEX_PAYLOAD_LIMIT,
    )?;
    module.add_class::<SysEx7Packet>()?;
    module.add_class::<SysEx8Packet>()?;
    module.add_class::<MixedDataSet>()?;
    module.add_class::<FlexData>()?;
    module.add_class::<StreamMessage>()?;
    module.add_class::<OpaquePacket>()?;
    module.add_class::<DecodeDiagnostic>()?;
    module.add_class::<Decoder>()?;
    module.add_class::<DataKind>()?;
    module.add_class::<AssembledData>()?;
    module.add_class::<AssemblyDiagnostic>()?;

    module.add_class::<Capabilities>()?;
    module.add_function(wrap_pyfunction!(encode, module)?)?;
    module.add_function(wrap_pyfunction!(decode, module)?)?;
    module.add_function(wrap_pyfunction!(bytes_to_words, module)?)?;
    module.add_function(wrap_pyfunction!(words_to_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(packetize_sysex7, module)?)?;
    module.add_function(wrap_pyfunction!(packetize_sysex8, module)?)?;
    module.add_function(wrap_pyfunction!(packetize_flex_text, module)?)?;
    module.add_function(wrap_pyfunction!(packetize_stream_text, module)?)?;
    register_helpers(module)
}
fn object<T: pyo3::PyClass<BaseType = Message>>(py: Python<'_>, value: T) -> PyResult<Py<PyAny>> {
    Ok(Py::new(
        py,
        PyClassInitializer::from(Message::default()).add_subclass(value),
    )?
    .into_any())
}
pub(crate) fn error(v: middy::messages::ValueError) -> PyErr {
    PyValueError::new_err(v.to_string())
}
fn int(v: &Bound<'_, PyAny>) -> PyResult<i64> {
    integer(v, "value")
}
fn optional_int(v: &Bound<'_, PyAny>) -> PyResult<Option<i64>> {
    if v.is_none() {
        Ok(None)
    } else {
        Ok(Some(int(v)?))
    }
}
pub(crate) fn boolean(v: &Bound<'_, PyAny>) -> PyResult<bool> {
    if !v.is_exact_instance_of::<PyBool>() {
        return Err(PyTypeError::new_err("expected bool"));
    }
    v.extract()
}

fn words(v: &Bound<'_, PyAny>, max: usize) -> PyResult<Vec<u32>> {
    if !v.is_exact_instance_of::<PyTuple>() && !v.is_exact_instance_of::<PyList>() {
        return Err(PyTypeError::new_err(
            "words must be a built-in list or tuple",
        ));
    }
    if v.len()? > max {
        return Err(PyValueError::new_err("too many words"));
    }
    v.try_iter()?
        .map(|v| {
            let n = int(&v?)?;
            u32::try_from(n).map_err(|_| PyValueError::new_err("word must be 0..4294967295"))
        })
        .collect()
}
fn buffer(py: Python<'_>, v: &Bound<'_, PyAny>, max: usize) -> PyResult<Vec<u8>> {
    let b = PyBuffer::<u8>::get(v)?;
    if b.dimensions() != 1 {
        return Err(PyTypeError::new_err(
            "expected a one-dimensional unsigned-byte buffer",
        ));
    }
    if b.item_count() > max {
        return Err(PyValueError::new_err("payload limit exceeded"));
    }
    b.to_vec(py)
}
fn tuple<'py>(py: Python<'py>, v: &[u32]) -> PyResult<Bound<'py, PyTuple>> {
    PyTuple::new(py, v.iter().copied())
}
fn little_endian(value: &str) -> PyResult<bool> {
    match value {
        "big" => Ok(false),
        "little" => Ok(true),
        _ => Err(PyValueError::new_err("byteorder must be 'big' or 'little'")),
    }
}
fn hash(v: &impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

macro_rules! helpers {
    ($class:ident; $($name:ident($($field:ident:$read:ident),*);)*)=>{
        $(#[pyfunction]#[pyo3(signature=(*,$($field),*))]
        #[allow(clippy::too_many_arguments)]
        #[doc = ump_doc!($name)]
        fn $name(py:Python<'_>,$($field:&Bound<'_,PyAny>),*)->PyResult<Py<PyAny>>{object(py,$class{value:model::$name($($read($field)?),*).map_err(error)?})})*
    };
}
helpers! {FlexData;
    tempo(group:int,bpm:tempo_period);
    time_signature(group:int,numerator:int,denominator_power:int,thirtyseconds_per_quarter:int);
    metronome(group:int,clocks_per_primary:int,accent1:int,accent2:int,accent3:int,subdivision1:int,subdivision2:int);
    key_signature(group:int,channel:optional_int,sharps_flats:int,tonic:int);
}
helpers! {StreamMessage;
    endpoint_discovery(major:int,minor:int,filter:int);
    endpoint_info(major:int,minor:int,static_blocks:boolean,function_blocks:int,midi1:boolean,midi2:boolean,rx_jr:boolean,tx_jr:boolean);
    stream_configuration(request:boolean,protocol:int,rx_jr:boolean,tx_jr:boolean);
    function_block_discovery(block:int,filter:int);
    function_block_info(active:boolean,block:int,ui_hint:int,midi1_port:int,direction:int,first_group:int,groups:int,midi_ci_version:int,sysex8_streams:int);
}
#[pyfunction]
#[pyo3(signature=(*,manufacturer,family,model,revision))]
#[doc = ump_doc!(device_identity)]
fn device_identity(
    py: Python<'_>,
    manufacturer: &Bound<'_, PyAny>,
    family: &Bound<'_, PyAny>,
    model: &Bound<'_, PyAny>,
    revision: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    object(
        py,
        StreamMessage {
            value: model::device_identity(
                buffer(py, manufacturer, 3)?,
                int(family)?,
                int(model)?,
                buffer(py, revision, 4)?,
            )
            .map_err(error)?,
        },
    )
}
#[pyfunction]
#[doc = ump_doc!(start_of_clip)]
fn start_of_clip(py: Python<'_>) -> PyResult<Py<PyAny>> {
    object(
        py,
        StreamMessage {
            value: model::start_of_clip(),
        },
    )
}
#[pyfunction]
#[doc = ump_doc!(end_of_clip)]
fn end_of_clip(py: Python<'_>) -> PyResult<Py<PyAny>> {
    object(
        py,
        StreamMessage {
            value: model::end_of_clip(),
        },
    )
}
#[pyfunction]
#[doc = ump_doc!(word_count)]
fn word_count(first: &Bound<'_, PyAny>) -> PyResult<usize> {
    let first = u32::try_from(crate::files::uint(first)?)
        .map_err(|_| PyValueError::new_err("first exceeds u32"))?;
    Ok(model::word_count(first))
}
fn register_helpers(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(word_count, module)?)?;
    module.add_function(wrap_pyfunction!(tempo, module)?)?;
    module.add_function(wrap_pyfunction!(time_signature, module)?)?;
    module.add_function(wrap_pyfunction!(metronome, module)?)?;
    module.add_function(wrap_pyfunction!(key_signature, module)?)?;
    module.add_function(wrap_pyfunction!(endpoint_discovery, module)?)?;
    module.add_function(wrap_pyfunction!(endpoint_info, module)?)?;
    module.add_function(wrap_pyfunction!(device_identity, module)?)?;
    module.add_function(wrap_pyfunction!(stream_configuration, module)?)?;
    module.add_function(wrap_pyfunction!(function_block_discovery, module)?)?;
    module.add_function(wrap_pyfunction!(function_block_info, module)?)?;
    module.add_function(wrap_pyfunction!(start_of_clip, module)?)?;
    module.add_function(wrap_pyfunction!(end_of_clip, module)?)?;
    Ok(())
}

fn tempo_period(value: &Bound<'_, PyAny>) -> PyResult<i64> {
    int(&value
        .py()
        .import("middy._units")?
        .getattr("tempo")?
        .call1((value, 100_000_000))?)
}
