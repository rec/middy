//! Native timing values and message conversion shared by files and transport.
use crate::files::{frozen, uint};
use crate::packets::Clock;
use middy::events as model;
use middy::messages::Message;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyInt, PyTuple};
#[doc = events_doc!(Timestamp)]
#[pyclass(frozen, module = "middy.events")]
#[derive(Clone)]
pub struct Timestamp {
    pub value: model::Timestamp,
}
frozen!(Timestamp;ticks,clock;{
#[new]#[pyo3(signature=(*,ticks,clock))]fn new(ticks:&Bound<'_,PyAny>,clock:PyRef<'_,Clock>)->PyResult<Self>{let value=model::Timestamp{ticks:crate::messages::integer(&crate::units::normalize(ticks,"tick","integer")?,"ticks")?,clock:clock.value.clone()};if value.clock.mode()==Some(middy::transport::TimestampMode::Off){return Err(PyValueError::new_err("disabled clock has no timestamps"));}Ok(Self{value})}
#[getter]#[doc = events_doc!(Timestamp.ticks)] fn ticks(&self)->i64{self.value.ticks}#[getter]#[doc = events_doc!(Timestamp.clock)] fn clock(&self)->Clock{Clock{value:self.value.clock.clone()}}#[getter]#[doc = events_doc!(Timestamp.seconds)] fn seconds(&self)->PyResult<Rational>{Ok(Rational{value:self.value.seconds().map_err(value_error)?})}
});
#[doc = events_doc!(SourceSpan)]
#[pyclass(frozen, module = "middy.events")]
#[derive(Clone)]
pub struct SourceSpan {
    pub value: model::SourceSpan,
}
frozen!(SourceSpan;first_packet,last_packet,first_timestamp,last_timestamp;{
#[new]#[pyo3(signature=(*,first_packet,last_packet,first_timestamp=None,last_timestamp=None))]fn new(first_packet:&Bound<'_,PyAny>,last_packet:&Bound<'_,PyAny>,first_timestamp:Option<PyRef<'_,Timestamp>>,last_timestamp:Option<PyRef<'_,Timestamp>>)->PyResult<Self>{let value=model::SourceSpan{first_packet:uint(first_packet)?,last_packet:uint(last_packet)?,first_timestamp:first_timestamp.map(|v|v.value.clone()),last_timestamp:last_timestamp.map(|v|v.value.clone())};if value.first_packet>value.last_packet{return Err(PyValueError::new_err("reversed packet span"));}
if let(Some(a),Some(b))=(&value.first_timestamp,&value.last_timestamp){if a.clock!=b.clock{return Err(PyValueError::new_err("a span cannot combine clock generations"));}}Ok(Self{value})}
#[getter]#[doc = events_doc!(SourceSpan.first_packet)] fn first_packet(&self)->u64{self.value.first_packet}#[getter]#[doc = events_doc!(SourceSpan.last_packet)] fn last_packet(&self)->u64{self.value.last_packet}#[getter]#[doc = events_doc!(SourceSpan.first_timestamp)] fn first_timestamp(&self)->Option<Timestamp>{self.value.first_timestamp.clone().map(|value|Timestamp{value})}#[getter]#[doc = events_doc!(SourceSpan.last_timestamp)] fn last_timestamp(&self)->Option<Timestamp>{self.value.last_timestamp.clone().map(|value|Timestamp{value})}
});
pub fn extract(object: &Bound<'_, PyAny>) -> PyResult<model::Payload> {
    with_metadata(object, payload(object)?)
}
pub(crate) fn extract_with_profiles(object: &Bound<'_, PyAny>) -> PyResult<model::Payload> {
    let value = payload(object).or_else(|error| {
        if !object.is_instance_of::<crate::messages::Message>() {
            return Err(error);
        }
        let wire = crate::messages::encode_message(object)?;
        middy::messages::SysEx::from_wire(&wire)
            .map(Into::into)
            .map_err(|e| PyValueError::new_err(e.to_string()))
    })?;
    with_metadata(object, value)
}
pub(crate) fn with_metadata(
    object: &Bound<'_, PyAny>,
    payload: model::Payload,
) -> PyResult<model::Payload> {
    let message = object.extract::<PyRef<'_, crate::messages::Message>>()?;
    let metadata = message.metadata();
    let value = payload
        .with_metadata(middy::messages::Metadata {
            port: metadata.and_then(|m| m.port.clone()),
            stream: metadata.and_then(|m| m.stream.clone()),
            timestamp: metadata.and_then(|m| m.timestamp.clone()),
            span: metadata.and_then(|m| m.span.clone()),
        })
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    Ok(value)
}
pub fn payload(v: &Bound<'_, PyAny>) -> PyResult<model::Payload> {
    if let Ok(v) = crate::messages::extract_message(v) {
        return Ok(v.into());
    }
    if let Ok(v) = crate::messages::extract_command(v) {
        return Ok(model::Payload::Command(v));
    }
    if let Ok(v) = crate::ump::extract(v) {
        return Ok(model::Payload::Ump(v));
    }
    Err(PyTypeError::new_err("Message requires a primitive MIDI message, UMP value or supported command; explicitly encode profile messages as SysEx"))
}
pub fn to_python(py: Python<'_>, v: model::Payload) -> PyResult<Py<PyAny>> {
    to_python_with_port(py, v, None)
}
pub(crate) fn to_python_with_port(
    py: Python<'_>,
    v: model::Payload,
    port: Option<&crate::ports::PortInfo>,
) -> PyResult<Py<PyAny>> {
    let metadata = v.metadata();
    let base = crate::messages::Message::from_metadata(
        (metadata.is_some() || port.is_some()).then(|| {
            std::sync::Arc::new(crate::messages::Metadata {
                port: port
                    .map(|p| p.value.clone())
                    .or_else(|| metadata.and_then(|m| m.port.clone())),
                timestamp: metadata.and_then(|m| m.timestamp.clone()),
                stream: metadata.and_then(|m| m.stream.clone()),
                span: metadata.and_then(|m| m.span.clone()),
            })
        }),
    )?;
    match v.without_metadata() {
        model::Payload::Message(v) => crate::messages::to_python_with_base(py, v, base),
        model::Payload::Ump(v) => crate::ump::to_python(py, v, base),
        model::Payload::Command(v) => crate::messages::command_to_python(py, v, base),
    }
}
#[doc = events_doc!(Rational)]
#[pyclass(frozen, module = "middy.events")]
pub struct Rational {
    pub value: model::Rational,
}
frozen!(Rational;numerator,denominator;{
#[new]#[pyo3(signature=(*,numerator,denominator))]fn new(numerator:&Bound<'_,PyAny>,denominator:&Bound<'_,PyAny>)->PyResult<Self>{Ok(Self{value:model::Rational::new(int128(numerator)?,int128(denominator)?).map_err(value_error)?})}
#[getter]#[doc = events_doc!(Rational.numerator)] fn numerator(&self)->i128{self.value.numerator()}#[getter]#[doc = events_doc!(Rational.denominator)] fn denominator(&self)->i128{self.value.denominator()}
#[pyo3(signature=(*,allow_rounding=false))]#[doc = events_doc!(Rational.round)] fn round(&self,#[pyo3(from_py_with=crate::ump::boolean)]allow_rounding:bool)->PyResult<(i128,Rational)>{let(n,error)=self.value.round(allow_rounding).map_err(value_error)?;Ok((n,Rational{value:error}))}
});
fn int128(v: &Bound<'_, PyAny>) -> PyResult<i128> {
    if !v.is_exact_instance_of::<PyInt>() {
        return Err(PyTypeError::new_err("expected built-in integer"));
    }
    v.extract()
        .map_err(|_| PyValueError::new_err("integer must fit signed 128 bits"))
}
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<crate::ports::PortInfo>()?;
    m.add_class::<Timestamp>()?;
    m.add_class::<SourceSpan>()?;
    m.add_class::<Rational>()
}

fn value_error(e: std::io::Error) -> PyErr {
    PyValueError::new_err(e.to_string())
}
