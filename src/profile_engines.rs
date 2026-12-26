//! Python views of the pure Rust profile engines.
use super::{hash, int, mpe, object, timecode, value_error};
use crate::messages::{self, field, Message};
use middy::messages::PrimitiveMessage;
use middy::{controls as velocity, gm as gm_model, mpe as mpe_model, timecode as tc};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyList, PyTuple};

pub(crate) fn construct(
    object: &Bound<'_, PyAny>,
    fields: &Bound<'_, PyDict>,
    metadata: &Option<std::sync::Arc<crate::messages::Metadata>>,
) -> PyResult<Option<Py<PyAny>>> {
    crate::messages::construct_message!(object, metadata;
        ControllerDestination => ControllerDestination::new(&field(fields,"device_id")?, &field(fields,"channel")?, &field(fields,"source")?, &field(fields,"controller")?, &field(fields,"entries")?, crate::messages::converted_field(fields,"max_entries",limit)?),
        KeyBasedControl => KeyBasedControl::new(&field(fields,"device_id")?, &field(fields,"channel")?, &field(fields,"note")?, &field(fields,"entries")?, crate::messages::converted_field(fields,"max_entries",limit)?),
        GlobalParameterControl => GlobalParameterControl::new(&field(fields,"device_id")?, &field(fields,"slot_path")?, &field(fields,"parameter_width")?, &field(fields,"value_width")?, &field(fields,"entries")?, crate::messages::converted_field(fields,"max_entries",limit)?));
    Ok(None)
}

macro_rules! frozen {
    ($name:ident; $($field:ident),*; {$($methods:item)*}) => {
        #[pymethods]
        impl $name {
            $($methods)*
            fn __eq__(&self,other:&Bound<'_,PyAny>)->bool{other.extract::<PyRef<'_,Self>>().is_ok_and(|v|self.value==v.value)}
            fn __hash__(&self)->u64{hash(&self.value)}
            fn __repr__(slf:PyRef<'_,Self>)->PyResult<String>{let py=slf.py();super::render(slf.into_pyobject(py)?.as_any(),stringify!($name),&[$(stringify!($field)),*])}
            #[classattr]
            fn __match_args__(py:Python<'_>)->PyResult<Bound<'_,PyTuple>>{PyTuple::new(py,[$(stringify!($field)),*])}
        }
    };
}
#[pyclass(frozen,extends=Message,module="middy.gm")]
struct ControllerDestination {
    value: gm_model::ControllerDestination,
    max_entries: usize,
}
frozen!(ControllerDestination;device_id,channel,source,controller,entries;{
    #[new]
    #[pyo3(signature=(*,device_id,channel,source,controller,entries,max_entries=1024))]
    fn new(
        device_id: &Bound<'_, PyAny>,
        channel: &Bound<'_, PyAny>,
        source: &Bound<'_, PyAny>,
        controller: &Bound<'_, PyAny>,
        entries: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=limit)] max_entries: usize,
    ) -> PyResult<crate::messages::MessageInitializer<Self>> {
        Ok(crate::messages::MessageInitializer(Self {
            value: gm_model::ControllerDestination::new(
                int(device_id)?,
                int(channel)?,
                int(source)?,
                if controller.is_none() {
                    None
                } else {
                    Some(int(controller)?)
                },
                pairs(entries, max_entries)?,
                max_entries,
            )
            .map_err(value_error)?,
            max_entries,
        }))
    }
    #[getter]
    fn device_id(&self) -> u8 {
        self.value.device_id()
    }
    #[getter]
    fn channel(&self) -> u8 {
        self.value.channel()
    }
    #[getter]
    fn source(&self) -> u8 {
        self.value.source()
    }
    #[getter]
    fn controller(&self) -> Option<u8> {
        self.value.controller()
    }
    #[getter]
    fn entries<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.value.entries().iter().copied())
    }

#[getter] fn max_entries(&self)->usize {self.max_entries}
#[pyo3(signature=(**changes))]
fn replace<'py>(slf:PyRef<'py,Self>,changes:Option<&Bound<'py,PyDict>>)->PyResult<Bound<'py,PyAny>> {
let py=slf.py();super::replacement(slf.into_pyobject(py)?.as_any(),&["device_id","channel","source","controller","entries","max_entries"],changes)
}
});
#[pyclass(frozen,extends=Message,module="middy.gm")]
struct KeyBasedControl {
    value: gm_model::KeyBasedControl,
    max_entries: usize,
}
frozen!(KeyBasedControl;device_id,channel,note,entries;{
    #[new]
    #[pyo3(signature=(*,device_id,channel,note,entries,max_entries=1024))]
    fn new(
        device_id: &Bound<'_, PyAny>,
        channel: &Bound<'_, PyAny>,
        note: &Bound<'_, PyAny>,
        entries: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=limit)] max_entries: usize,
    ) -> PyResult<crate::messages::MessageInitializer<Self>> {
        Ok(crate::messages::MessageInitializer(Self {
            value: gm_model::KeyBasedControl::new(
                int(device_id)?,
                int(channel)?,
                crate::notes::note_value(note)?,
                pairs(entries, max_entries)?,
                max_entries,
            )
            .map_err(value_error)?,
            max_entries,
        }))
    }
    #[getter]
    fn device_id(&self) -> u8 {
        self.value.device_id()
    }
    #[getter]
    fn channel(&self) -> u8 {
        self.value.channel()
    }
    #[getter]
    fn note(&self,py:Python<'_>)->PyResult<Py<crate::notes::Note>> {
        crate::notes::intern(py,self.value.note())
    }
    fn transpose(
        slf: PyRef<'_, Self>,
        #[pyo3(from_py_with = crate::units::semitones)] semitones: i64,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        messages::transpose_note(slf.into_pyobject(py)?.as_any(), semitones)
    }
    #[getter]
    fn entries<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.value.entries().iter().copied())
    }

#[getter] fn max_entries(&self)->usize {self.max_entries}
#[pyo3(signature=(**changes))]
fn replace<'py>(slf:PyRef<'py,Self>,changes:Option<&Bound<'py,PyDict>>)->PyResult<Bound<'py,PyAny>> {
let py=slf.py();super::replacement(slf.into_pyobject(py)?.as_any(),&["device_id","channel","note","entries","max_entries"],changes)
}
});
#[pyclass(frozen,extends=Message,module="middy.gm")]
struct GlobalParameterControl {
    value: gm_model::GlobalParameterControl,
    max_entries: usize,
}
frozen!(GlobalParameterControl;device_id,slot_path,parameter_width,value_width,entries;{
    #[new]
    #[pyo3(signature=(*,device_id,slot_path,parameter_width,value_width,entries,max_entries=1024))]
    fn new(
        device_id: &Bound<'_, PyAny>,
        slot_path: &Bound<'_, PyAny>,
        parameter_width: &Bound<'_, PyAny>,
        value_width: &Bound<'_, PyAny>,
        entries: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=limit)] max_entries: usize,
    ) -> PyResult<crate::messages::MessageInitializer<Self>> {
        let mut values = Vec::new();
        for entry in sequence(entries, max_entries)? {
            let pair = sequence(&entry, 2)?;
            if pair.len() != 2 {
                return Err(PyValueError::new_err("expected parameter/value pair"));
            }
            let read = |v: &Bound<'_, PyAny>| -> PyResult<Vec<u8>> {
                sequence(v, 127)?
                    .iter()
                    .map(|v| {
                        let i = int(v)?;
                        u8::try_from(i)
                            .map_err(|_| PyValueError::new_err("expected seven-bit byte"))
                    })
                    .collect()
            };
            values.push((read(&pair[0])?, read(&pair[1])?));
        }
        let path = sequence(slot_path, 127)?
            .iter()
            .map(int)
            .collect::<PyResult<_>>()?;
        Ok(crate::messages::MessageInitializer(Self {
            value: gm_model::GlobalParameterControl::new(
                int(device_id)?,
                path,
                int(parameter_width)?,
                int(value_width)?,
                values,
                max_entries,
            )
            .map_err(value_error)?,
            max_entries,
        }))
    }
    #[getter]
    fn device_id(&self) -> u8 {
        self.value.device_id()
    }
    #[getter]
    fn slot_path<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.value.slot_path().iter().copied())
    }
    #[getter]
    fn parameter_width(&self) -> u8 {
        self.value.parameter_width()
    }
    #[getter]
    fn value_width(&self) -> u8 {
        self.value.value_width()
    }
    #[getter]
    fn entries<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        let values = self
            .value
            .entries()
            .iter()
            .map(|(p, v)| {
                Ok((
                    PyTuple::new(py, p.iter().copied())?,
                    PyTuple::new(py, v.iter().copied())?,
                ))
            })
            .collect::<PyResult<Vec<_>>>()?;
        PyTuple::new(py, values)
    }

#[getter] fn max_entries(&self)->usize {self.max_entries}
#[pyo3(signature=(**changes))]
fn replace<'py>(slf:PyRef<'py,Self>,changes:Option<&Bound<'py,PyDict>>)->PyResult<Bound<'py,PyAny>> {
let py=slf.py();super::replacement(slf.into_pyobject(py)?.as_any(),&["device_id","slot_path","parameter_width","value_width","entries","max_entries"],changes)
}
});
pub(super) fn gm_to_python(
    py: Python<'_>,
    message: gm_model::GmMessage,
    max_entries: usize,
) -> PyResult<Py<PyAny>> {
    match message {
        gm_model::GmMessage::ControllerDestination(value) => {
            object(py, ControllerDestination { value, max_entries })
        }
        gm_model::GmMessage::KeyBasedControl(value) => {
            object(py, KeyBasedControl { value, max_entries })
        }
        gm_model::GmMessage::GlobalParameterControl(value) => {
            object(py, GlobalParameterControl { value, max_entries })
        }
        gm_model::GmMessage::GmMode(value) => object(py, super::gm::GmMode { value }),
    }
}
#[pyfunction]
#[pyo3(signature=(*,device_id,parameter,value))]
fn reverb_parameter(
    py: Python<'_>,
    device_id: &Bound<'_, PyAny>,
    parameter: &Bound<'_, PyAny>,
    value: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    object(
        py,
        GlobalParameterControl {
            value: gm_model::reverb_parameter(int(device_id)?, int(parameter)?, int(value)?)
                .map_err(value_error)?,
            max_entries: 1024,
        },
    )
}
#[pyfunction]
#[pyo3(signature=(*,device_id,parameter,value))]
fn chorus_parameter(
    py: Python<'_>,
    device_id: &Bound<'_, PyAny>,
    parameter: &Bound<'_, PyAny>,
    value: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    object(
        py,
        GlobalParameterControl {
            value: gm_model::chorus_parameter(int(device_id)?, int(parameter)?, int(value)?)
                .map_err(value_error)?,
            max_entries: 1024,
        },
    )
}
pub(super) fn register_gm(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<ControllerDestination>()?;
    module.add_class::<KeyBasedControl>()?;
    module.add_class::<GlobalParameterControl>()?;
    module.add_function(wrap_pyfunction!(reverb_parameter, module)?)?;
    module.add_function(wrap_pyfunction!(chorus_parameter, module)?)?;
    Ok(())
}
pub(super) fn encode_message(value: &Bound<'_, PyAny>) -> Option<Vec<u8>> {
    if let Ok(v) = value.extract::<PyRef<'_, ControllerDestination>>() {
        return Some(v.value.encode().expect("validated system message"));
    }
    if let Ok(v) = value.extract::<PyRef<'_, KeyBasedControl>>() {
        return Some(v.value.encode().expect("validated system message"));
    }
    if let Ok(v) = value.extract::<PyRef<'_, GlobalParameterControl>>() {
        return Some(v.value.encode().expect("validated system message"));
    }
    None
}
#[pyclass(frozen, module = "middy.mpe")]
struct Voice {
    value: mpe_model::Voice,
}
frozen!(Voice;id,channel,note,velocity;{
    #[getter]
    fn id(&self) -> u64 {
        self.value.id()
    }
    #[getter]
    fn channel(&self) -> u8 {
        self.value.channel()
    }
    #[getter]
    fn note(&self,py:Python<'_>)->PyResult<Py<crate::notes::Note>> {
        crate::notes::intern(py,self.value.note())
    }
    #[getter]
    fn velocity(&self) -> u8 {
        self.value.velocity()
    }
    #[getter]
    fn note_on(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        messages::to_python(
            py,
            middy::messages::AnyMessage::NoteOn(self.value.note_on()),
        )
    }
});
#[pyclass(module = "middy.mpe")]
struct Allocator {
    value: mpe_model::Allocator,
}
#[pymethods]
impl Allocator {
    #[new]
    #[pyo3(signature=(*,zone))]
    fn new(zone: PyRef<'_, mpe::ZoneConfiguration>) -> Self {
        Self {
            value: mpe_model::Allocator::new(zone.value.clone()),
        }
    }
    #[pyo3(signature=(*,note,velocity))]
    fn allocate(
        &mut self,
        note: &Bound<'_, PyAny>,
        velocity: &Bound<'_, PyAny>,
    ) -> PyResult<Voice> {
        Ok(Voice {
            value: self
                .value
                .allocate(crate::notes::note_value(note)?, int(velocity)?)
                .map_err(value_error)?,
        })
    }
    #[pyo3(signature=(*,voice_id,velocity))]
    fn release(
        &mut self,
        py: Python<'_>,
        voice_id: &Bound<'_, PyAny>,
        velocity: &Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        messages::to_python(
            py,
            middy::messages::AnyMessage::NoteOff(
                self.value
                    .release(unsigned(voice_id)?, int(velocity)?)
                    .map_err(value_error)?,
            ),
        )
    }
    #[pyo3(signature=(*,enabled))]
    fn set_sustain(&mut self, py: Python<'_>, enabled: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let enabled = boolean(enabled)?;
        messages::to_python(
            py,
            middy::messages::AnyMessage::ControlChange(self.value.set_sustain(enabled)),
        )
    }
    fn reset(&mut self) {
        self.value.reset();
    }
}
#[pyclass(frozen, module = "middy.mpe")]
struct NoteState {
    value: mpe_model::NoteState,
}
frozen!(NoteState;note,held,sustained;{
    #[getter]
    fn note(&self, py: Python<'_>) -> PyResult<Py<crate::notes::Note>> {
        crate::notes::intern(py, self.value.note.clone())
    }
    #[getter]
    fn held(&self) -> u16 {
        self.value.held
    }
    #[getter]
    fn sustained(&self) -> u16 {
        self.value.sustained
    }
});
#[pyclass(frozen, module = "middy.mpe")]
struct ChannelState {
    value: mpe_model::ChannelState,
}
frozen!(ChannelState;channel,notes,pitch_bend,pressure,timbre,sustain,ambiguous;{
    #[getter]
    fn channel(&self) -> u8 {
        self.value.channel
    }
    #[getter]
    fn notes(&self) -> Vec<NoteState> {
        self.value
            .notes
            .iter()
            .cloned()
            .map(|value| NoteState { value })
            .collect()
    }
    #[getter]
    fn pitch_bend(&self) -> Option<i16> {
        self.value.pitch_bend
    }
    #[getter]
    fn pressure(&self) -> Option<u8> {
        self.value.pressure
    }
    #[getter]
    fn timbre(&self) -> Option<u8> {
        self.value.timbre
    }
    #[getter]
    fn sustain(&self) -> Option<bool> {
        self.value.sustain
    }
    #[getter]
    fn ambiguous(&self) -> bool {
        self.value.ambiguous
    }
});
pub(super) fn register_mpe(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Voice>()?;
    module.add_class::<Allocator>()?;
    module.add_class::<NoteState>()?;
    module.add_class::<ChannelState>()?;
    Ok(())
}

#[pyclass(frozen, module = "middy.controls")]
struct VelocityObservation {
    value: velocity::VelocityObservation,
}
frozen!(VelocityObservation;channel,note,velocity,resolution,note_on,zero_velocity_note_on;{
    #[getter]
    fn channel(&self) -> u8 {
        self.value.channel
    }
    #[getter]
    fn note(&self, py: Python<'_>) -> PyResult<Py<crate::notes::Note>> {
        crate::notes::intern(py, self.value.note.clone())
    }
    #[getter]
    fn velocity(&self) -> u16 {
        self.value.velocity
    }
    #[getter]
    fn resolution(&self) -> u8 {
        self.value.resolution
    }
    #[getter]
    fn note_on(&self) -> bool {
        self.value.note_on
    }
    #[getter]
    fn zero_velocity_note_on(&self) -> bool {
        self.value.zero_velocity_note_on
    }
});
pub(super) fn register_controls(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<VelocityObservation>()?;
    Ok(())
}

#[pyclass(frozen, module = "middy.timecode")]
struct Position {
    value: tc::Position,
}
frozen!(Position;rate,hours,minutes,seconds,frames;{
    #[new]
    #[pyo3(signature=(*,rate,hours,minutes,seconds,frames))]
    fn new(
        rate: &Bound<'_, PyAny>,
        hours: &Bound<'_, PyAny>,
        minutes: &Bound<'_, PyAny>,
        seconds: &Bound<'_, PyAny>,
        frames: &Bound<'_, PyAny>,
    ) -> PyResult<Self> {
        Ok(Self {
            value: tc::Position::new(
                timecode::rate(rate)?,
                int(&crate::units::field(hours,"hours")?)?,
                int(&crate::units::field(minutes,"minutes")?)?,
                int(&crate::units::field(seconds,"seconds")?)?,
                int(&crate::units::field(frames,"frames")?)?,
            )
            .map_err(value_error)?,
        })
    }
    #[getter]
    fn rate<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        timecode::rate_object(py, self.value.rate())
    }
    #[getter]
    fn hours(&self) -> u8 {
        self.value.hours()
    }
    #[getter]
    fn minutes(&self) -> u8 {
        self.value.minutes()
    }
    #[getter]
    fn seconds(&self) -> u8 {
        self.value.seconds()
    }
    #[getter]
    fn frames(&self) -> u8 {
        self.value.frames()
    }
    #[pyo3(signature=(*,frames))]
    fn advance(&self, frames: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(Self {
            value: self.value.advance(int(&crate::units::field(frames,"frames")?)?),
        })
    }
    #[pyo3(signature=(**changes))]
    fn replace<'py>(
        slf: PyRef<'py, Self>,
        changes: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        super::replacement(
            slf.into_pyobject(py)?.as_any(),
            &["rate", "hours", "minutes", "seconds", "frames"],
            changes,
        )
    }
});
#[pyclass(eq, frozen, from_py_object, module = "middy.timecode")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum AssemblyDiagnostic {
    Discontinuity,
    Malformed,
    Timeout,
    Relocated,
    Reset,
}
impl From<tc::AssemblyDiagnostic> for AssemblyDiagnostic {
    fn from(v: tc::AssemblyDiagnostic) -> Self {
        match v {
            tc::AssemblyDiagnostic::Discontinuity => Self::Discontinuity,
            tc::AssemblyDiagnostic::Malformed => Self::Malformed,
            tc::AssemblyDiagnostic::Timeout => Self::Timeout,
            tc::AssemblyDiagnostic::Relocated => Self::Relocated,
            tc::AssemblyDiagnostic::Reset => Self::Reset,
        }
    }
}
#[pyclass(frozen, module = "middy.timecode")]
struct TimecodeObservation {
    value: tc::TimecodeObservation,
}
frozen!(TimecodeObservation;encoded,compensated,direction,locked;{
    #[getter]
    fn encoded(&self) -> Position {
        Position {
            value: self.value.encoded.clone(),
        }
    }
    #[getter]
    fn compensated(&self) -> Position {
        Position {
            value: self.value.compensated.clone(),
        }
    }
    #[getter]
    fn direction(&self) -> i8 {
        self.value.direction
    }
    #[getter]
    fn locked(&self) -> bool {
        self.value.locked
    }
});
#[pyclass(frozen, module = "middy.timecode")]
struct AssemblyResult {
    value: tc::AssemblyResult,
}
frozen!(AssemblyResult;observation,diagnostic;{
    #[getter]
    fn observation(&self) -> Option<TimecodeObservation> {
        self.value
            .observation
            .clone()
            .map(|value| TimecodeObservation { value })
    }
    #[getter]
    fn diagnostic(&self) -> Option<AssemblyDiagnostic> {
        self.value.diagnostic.map(Into::into)
    }
});
pub(super) fn register_timecode(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Position>()?;
    module.add_class::<AssemblyDiagnostic>()?;
    module.add_class::<TimecodeObservation>()?;
    module.add_class::<AssemblyResult>()?;
    Ok(())
}
pub(super) fn limit(value: &Bound<'_, PyAny>) -> PyResult<usize> {
    let n = int(value)?;
    if n <= 0 {
        return Err(PyValueError::new_err("limit must be positive"));
    }
    usize::try_from(n).map_err(|_| PyValueError::new_err("limit too large"))
}
fn unsigned(value: &Bound<'_, PyAny>) -> PyResult<u64> {
    if !value.is_exact_instance_of::<pyo3::types::PyInt>() {
        return Err(PyTypeError::new_err("expected a built-in integer"));
    }
    value
        .extract::<u64>()
        .map_err(|_| PyValueError::new_err("expected an unsigned 64-bit value"))
}
fn boolean(value: &Bound<'_, PyAny>) -> PyResult<bool> {
    if !value.is_exact_instance_of::<pyo3::types::PyBool>() {
        return Err(PyTypeError::new_err("expected bool"));
    }
    value.extract()
}
fn sequence<'py>(value: &Bound<'py, PyAny>, max: usize) -> PyResult<Vec<Bound<'py, PyAny>>> {
    if !value.is_exact_instance_of::<PyList>() && !value.is_exact_instance_of::<PyTuple>() {
        return Err(PyTypeError::new_err("expected built-in list or tuple"));
    }
    if value.len()? > max {
        return Err(PyValueError::new_err("sequence limit exceeded"));
    }
    value.try_iter()?.collect()
}
fn pairs(value: &Bound<'_, PyAny>, max: usize) -> PyResult<Vec<(i64, i64)>> {
    sequence(value, max)?
        .iter()
        .map(|v| {
            let p = sequence(v, 2)?;
            if p.len() != 2 {
                return Err(PyValueError::new_err("expected pair"));
            }
            Ok((int(&p[0])?, int(&p[1])?))
        })
        .collect()
}

pub(crate) fn view_value(
    py: Python<'_>,
    value: middy::events::ObservationValue,
) -> PyResult<Py<PyAny>> {
    match value {
        middy::events::ObservationValue::Velocity(value) => {
            Ok(Py::new(py, VelocityObservation { value })?.into_any())
        }
        middy::events::ObservationValue::Mpe(value) => {
            Ok(Py::new(py, ChannelState { value })?.into_any())
        }
        middy::events::ObservationValue::Timecode(value) => {
            Ok(Py::new(py, AssemblyResult { value })?.into_any())
        }
        _ => Err(PyTypeError::new_err("profile view value expected")),
    }
}
