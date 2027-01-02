//! Native event-view adapters. All interpretation and contributor bookkeeping are Rust-owned.
use crate::event_values::Timestamp;
use crate::files::{limit, uint};
use crate::live::StreamDiagnostic;
use middy::events::{ObservationValue as Value, View};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
#[doc = events_doc!(Observation)]
#[pyclass(frozen, module = "middy.events")]
pub struct Observation {
    pub(crate) value: middy::events::Observation,
}
#[pymethods]
impl Observation {
    #[getter]
    #[doc = events_doc!(Observation.stream)]
    fn stream(&self) -> Option<&str> {
        self.value.stream.as_deref()
    }
    #[getter]
    #[doc = events_doc!(Observation.group)]
    fn group(&self) -> Option<u8> {
        self.value.group
    }
    #[getter]
    #[doc = events_doc!(Observation.first_index)]
    fn first_index(&self) -> Option<usize> {
        self.value.first_index
    }
    #[getter]
    #[doc = events_doc!(Observation.last_index)]
    fn last_index(&self) -> Option<usize> {
        self.value.last_index
    }
    #[getter]
    #[doc = events_doc!(Observation.first_timestamp)]
    fn first_timestamp(&self) -> Option<Timestamp> {
        self.value
            .first_timestamp
            .clone()
            .map(|value| Timestamp { value })
    }
    #[getter]
    #[doc = events_doc!(Observation.last_timestamp)]
    fn last_timestamp(&self) -> Option<Timestamp> {
        self.value
            .last_timestamp
            .clone()
            .map(|value| Timestamp { value })
    }
    #[getter]
    #[doc = events_doc!(Observation.value)]
    fn value(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        value_object(py, self.value.value.clone())
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| self.value == v.value)
    }
    fn __hash__(&self) -> u64 {
        crate::tuning::hash(&self.value)
    }
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Observation(stream={:?}, group={:?}, first_index={:?}, last_index={:?}, value={})",
            self.value.stream,
            self.value.group,
            self.value.first_index,
            self.value.last_index,
            self.value(py)?.bind(py).repr()?
        ))
    }
}
pub(crate) fn value_object(py: Python<'_>, v: Value) -> PyResult<Py<PyAny>> {
    match v {
        Value::Control(v) => Ok(crate::controls::to_python(py, vec![v])?.remove(0)),
        Value::Tuning(v) => crate::tuning::decoded_object(py, *v),
        Value::Ump(v) => Ok(crate::ump::assembly_outputs(py, vec![v])?.remove(0)),
        Value::Boundary(value) => Ok(Py::new(py, StreamDiagnostic { value })?.into_any()),
        v => crate::profiles::engines::view_value(py, v),
    }
}
fn error(e: std::io::Error) -> PyErr {
    PyValueError::new_err(e.to_string())
}
fn selected(v: Option<&Bound<'_, PyAny>>) -> PyResult<Option<u8>> {
    v.map(uint)
        .transpose()?
        .map(|v| {
            v.try_into()
                .map_err(|_| PyValueError::new_err("group must be 1..16"))
        })
        .transpose()
}
fn output(values: Vec<middy::events::Observation>) -> Vec<Observation> {
    values
        .into_iter()
        .map(|value| Observation { value })
        .collect()
}
fn feed(
    view: &mut impl View,
    value: &Bound<'_, PyAny>,
    now: Option<u64>,
) -> PyResult<Vec<Observation>> {
    let values = if let Ok(d) = value.extract::<PyRef<'_, StreamDiagnostic>>() {
        view.feed((&d.value).into(), now)
    } else {
        let message = crate::event_values::extract_with_profiles(value)?;
        view.feed((&message).into(), now)
    };
    Ok(output(values.map_err(error)?))
}
macro_rules! view_methods{($name:ident;{$($ctor:item)*})=>{
#[pymethods]impl $name{$($ctor)* #[doc = events_doc!($name.feed)] fn feed(&mut self,item:&Bound<'_,PyAny>)->PyResult<Vec<Observation>>{feed(&mut self.value,item,None)}#[doc = events_doc!($name.reset)] fn reset(&mut self){self.value.reset();}}
};}
#[doc = controls_doc!(ControlInterpreter)]
#[pyclass(name = "ControlInterpreter", module = "middy.controls")]
struct Controls {
    value: middy::controls::ControlInterpreter,
}
view_methods!(Controls;{
    #[new]
    #[pyo3(signature=(*,group=None))]
    fn new(group:Option<&Bound<'_,PyAny>>)->PyResult<Self>{Ok(Self{value:middy::controls::ControlInterpreter::new(selected(group)?).map_err(error)?})}

    #[doc = controls_doc!(ControlInterpreter.parameter_state)]
    fn parameter_state(
        &self,
        py: Python<'_>,
        channel: &Bound<'_, PyAny>,
        family: &Bound<'_, PyAny>,
        parameter: &Bound<'_, PyAny>,
    ) -> PyResult<Option<Py<PyAny>>> {
        let channel = crate::messages::integer(channel, "channel")?;
        let parameter = crate::messages::integer(parameter, "parameter")?;
        let channel = u8::try_from(channel)
            .map_err(|_| PyValueError::new_err("channel must be 1..16"))?;
        let parameter = u16::try_from(parameter)
            .map_err(|_| PyValueError::new_err("parameter must be 0..16383"))?;
        self.value
            .parameter_state(channel, crate::controls::parameter_family(family)?, parameter)
            .map_err(error)?
            .map(|v| crate::controls::parameter_state_object(py, v))
            .transpose()
    }
});
#[doc = controls_doc!(VelocityInterpreter)]
#[pyclass(name = "VelocityInterpreter", module = "middy.controls")]
struct Velocity {
    value: middy::controls::VelocityInterpreter,
}
view_methods!(Velocity;{#[new]#[pyo3(signature=(*,group=None))]fn new(group:Option<&Bound<'_,PyAny>>)->PyResult<Self>{Ok(Self{value:middy::controls::VelocityInterpreter::new(selected(group)?).map_err(error)?})}});
#[doc = mpe_doc!(Tracker)]
#[pyclass(name = "Tracker", module = "middy.mpe")]
struct Mpe {
    value: middy::mpe::Tracker,
}
view_methods!(Mpe;{
#[pyo3(signature=(*,zone))] #[doc = mpe_doc!(Tracker.configure)] fn configure(&mut self, zone: &Bound<'_,PyAny>) -> PyResult<()> { let middy::messages::AnyCommand::ZoneConfiguration(zone)=crate::messages::extract_command(zone)? else { return Err(PyTypeError::new_err("ZoneConfiguration required")); }; self.value.configure(zone); Ok(()) }

#[new]#[pyo3(signature=(*,zone,group=None))]fn new(zone:&Bound<'_,PyAny>,group:Option<&Bound<'_,PyAny>>)->PyResult<Self>{let middy::messages::AnyCommand::ZoneConfiguration(zone)=crate::messages::extract_command(zone)?else{return Err(PyTypeError::new_err("ZoneConfiguration required"));};Ok(Self{value:middy::mpe::Tracker::new(zone,selected(group)?).map_err(error)?})}
#[pyo3(signature=(*,channel))]#[doc = mpe_doc!(Tracker.snapshot)] fn snapshot(&self,py:Python<'_>,channel:&Bound<'_,PyAny>)->PyResult<Py<PyAny>>{value_object(py,Value::Mpe(self.value.snapshot(crate::messages::integer(channel,"channel")?).map_err(|e|PyValueError::new_err(e.to_string()))?))}
});
#[doc = ump_doc!(Assembler)]
#[pyclass(name = "Assembler", module = "middy.ump")]
struct Ump {
    value: middy::ump::Assembler,
}
view_methods!(Ump;{
#[getter] #[doc = ump_doc!(Assembler.retained_bytes)] fn retained_bytes(&self)->usize {self.value.retained_bytes()}
#[getter] #[doc = ump_doc!(Assembler.active_streams)] fn active_streams(&self)->usize {self.value.active_streams()}
#[doc = ump_doc!(Assembler.finish)]
fn finish(&mut self)->Vec<Observation> {output(self.value.finish())}
#[new]#[pyo3(signature=(*,payload_limit=middy::ump::DEFAULT_SYSEX_PAYLOAD_LIMIT,byte_limit=8_388_608,stream_limit=64))]fn new(#[pyo3(from_py_with=crate::units::bytes)]payload_limit:usize,#[pyo3(from_py_with=crate::units::bytes)]byte_limit:usize,#[pyo3(from_py_with=limit)]stream_limit:usize)->PyResult<Self>{Ok(Self{value:middy::ump::Assembler::new(payload_limit,byte_limit,stream_limit).map_err(error)?})}});
#[doc = tuning_doc!(Decoder)]
#[pyclass(name = "Decoder", module = "middy.tuning")]
struct Tuning {
    value: middy::tuning::Decoder,
}
view_methods!(Tuning;{
#[new]#[pyo3(signature=(*,group=None))]fn new(group:Option<&Bound<'_,PyAny>>)->PyResult<Self>{Ok(Self{value:middy::tuning::Decoder::new(selected(group)?).map_err(error)?})}
#[doc = tuning_doc!(Decoder.feed_assembled)]
fn feed_assembled(&mut self,observation:PyRef<'_,Observation>)->PyResult<Vec<Observation>>{Ok(output(self.value.feed_assembled(&observation.value).map_err(error)?))}
});
#[doc = timecode_doc!(Assembler)]
#[pyclass(name = "Assembler", module = "middy.timecode")]
struct Timecode {
    value: middy::timecode::Assembler,
}
#[pymethods]
impl Timecode {
    #[getter]
    #[doc = timecode_doc!(Assembler.locked)]
    fn locked(&self) -> bool {
        self.value.locked()
    }
    #[new]
    #[pyo3(signature=(*,timeout,group=None))]
    fn new(timeout: &Bound<'_, PyAny>, group: Option<&Bound<'_, PyAny>>) -> PyResult<Self> {
        Ok(Self {
            value: middy::timecode::Assembler::new(
                crate::units::duration(timeout)?,
                selected(group)?,
            )
            .map_err(error)?,
        })
    }
    #[pyo3(signature=(item,*,now_ns))]
    #[doc = timecode_doc!(Assembler.feed)]
    fn feed(
        &mut self,
        item: &Bound<'_, PyAny>,
        now_ns: &Bound<'_, PyAny>,
    ) -> PyResult<Vec<Observation>> {
        feed(
            &mut self.value,
            item,
            Some(crate::units::nanoseconds(now_ns)?),
        )
    }
    #[pyo3(signature=(*,now_ns))]
    #[doc = timecode_doc!(Assembler.poll)]
    fn poll(&mut self, now_ns: &Bound<'_, PyAny>) -> PyResult<Vec<Observation>> {
        Ok(output(
            self.value
                .poll(crate::units::nanoseconds(now_ns)?)
                .map_err(error)?,
        ))
    }
    #[doc = timecode_doc!(Assembler.reset)]
    fn reset(&mut self) {
        self.value.reset();
    }
}
pub fn register_events(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Observation>()
}
pub fn register_controls(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Controls>()?;
    m.add_class::<Velocity>()
}
pub fn register_mpe(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Mpe>()
}
pub fn register_ump(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Ump>()
}
pub fn register_tuning(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Tuning>()
}
pub fn register_timecode(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Timecode>()
}
