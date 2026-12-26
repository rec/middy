//! Frozen observations and a pure, per-source control interpreter.
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use middy::controls;
use pyo3::prelude::*;
use pyo3::types::PyTuple;

macro_rules! enums {
    ($($name:ident { $($variant:ident),* };)*) => {
        $(
            #[doc = controls_doc!($name)]
            #[pyclass(eq, frozen, from_py_object, module = "middy.controls")]
            #[derive(Clone, Copy, Debug, PartialEq, Eq)]
            pub(crate) enum $name { $($variant),* }
            impl From<$name> for controls::$name {
                fn from(value: $name) -> Self {
                    match value { $($name::$variant => Self::$variant),* }
                }
            }
            impl From<controls::$name> for $name {
                fn from(value: controls::$name) -> Self {
                    match value { $(controls::$name::$variant => Self::$variant),* }
                }
            }
        )*
        fn register_enums(module: &Bound<'_, PyModule>) -> PyResult<()> {
            $(module.add_class::<$name>()?;)*
            Ok(())
        }
    };
}

enums! {
    ParameterFamily { Rpn, Nrpn };
    StepDirection { Increment, Decrement };
    DiagnosticKind { MissingCoarse, MissingSelection, IncompleteSelection, SelectionInvalidated, StateReset };
}

macro_rules! observations {
    ($($name:ident { $($field:ident: $ty:ty),* };)*) => {
        $(
            #[doc = controls_doc!($name)]
            #[pyclass(frozen, module = "middy.controls")]
            struct $name { value: controls::$name }
            #[pymethods]
            impl $name {
                $(#[getter] #[doc = controls_doc!($name.$field)] fn $field(&self) -> $ty { self.value.$field.into() })*
                fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
                    let fields = vec![$(format!("{}={}", stringify!($field), self.$field().into_pyobject(py)?.as_any().repr()?)),*];
                    Ok(format!("{}({})", stringify!($name), fields.join(", ")))
                }
                fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
                    other.extract::<PyRef<'_, Self>>().is_ok_and(|other| self.value == other.value)
                }
                fn __hash__(&self) -> u64 {
                    let mut hasher = DefaultHasher::new();
                    self.value.hash(&mut hasher);
                    hasher.finish()
                }
                #[classattr]
                fn __match_args__(py: Python<'_>) -> PyResult<Bound<'_, PyTuple>> {
                    PyTuple::new(py, [$(stringify!($field)),*])
                }
            }
        )*
        fn register_observations(module: &Bound<'_, PyModule>) -> PyResult<()> {
            $(module.add_class::<$name>()?;)*
            Ok(())
        }
    };
}

observations! {
    ParameterState { coarse: Option<u8>, fine: Option<u8> };
    ControlObservation { channel: u8, controller: u8, value: u16, resolution: u8, first_index: usize, last_index: usize };
    ParameterObservation { channel: u8, family: ParameterFamily, parameter: u16, value: u16, resolution: u8, first_index: usize, last_index: usize };
    ParameterStepObservation { channel: u8, family: ParameterFamily, parameter: u16, direction: StepDirection, first_index: usize, last_index: usize };
    Diagnostic { kind: DiagnosticKind, channel: Option<u8>, controller: Option<u8>, first_index: usize, last_index: usize };
}

pub(crate) fn parameter_family(value: &Bound<'_, PyAny>) -> PyResult<controls::ParameterFamily> {
    Ok(value.extract::<ParameterFamily>()?.into())
}

pub(crate) fn parameter_state_object(
    py: Python<'_>,
    value: controls::ParameterState,
) -> PyResult<Py<PyAny>> {
    Ok(Py::new(py, ParameterState { value })?.into_any())
}

pub(crate) fn to_python(
    py: Python<'_>,
    observations: Vec<controls::Observation>,
) -> PyResult<Vec<Py<PyAny>>> {
    observations
        .into_iter()
        .map(|observation| match observation {
            controls::Observation::Control(value) => {
                Ok(Py::new(py, ControlObservation { value })?.into_any())
            }
            controls::Observation::Parameter(value) => {
                Ok(Py::new(py, ParameterObservation { value })?.into_any())
            }
            controls::Observation::Step(value) => {
                Ok(Py::new(py, ParameterStepObservation { value })?.into_any())
            }
            controls::Observation::Diagnostic(value) => {
                Ok(Py::new(py, Diagnostic { value })?.into_any())
            }
        })
        .collect()
}

#[pyfunction]
#[pyo3(signature=(*,value))]
#[doc = controls_doc!(normalize_pitch_bend)]
fn normalize_pitch_bend(value: &Bound<'_, PyAny>) -> PyResult<f64> {
    controls::normalize_pitch_bend(crate::messages::integer(value, "value")?)
        .map_err(pyo3::exceptions::PyValueError::new_err)
}

#[pyfunction]
#[pyo3(signature=(*,value))]
#[doc = controls_doc!(pitch_bend_from_normalized)]
fn pitch_bend_from_normalized(value: &Bound<'_, PyAny>) -> PyResult<i16> {
    if value.is_instance_of::<pyo3::types::PyBool>() {
        return Err(pyo3::exceptions::PyTypeError::new_err(
            "value must be a number",
        ));
    }
    controls::pitch_bend_from_normalized(value.extract()?)
        .map_err(pyo3::exceptions::PyValueError::new_err)
}

#[pyfunction]
#[pyo3(signature=(*,numerator,denominator))]
#[doc = controls_doc!(pitch_bend_from_ratio)]
fn pitch_bend_from_ratio(
    numerator: &Bound<'_, PyAny>,
    denominator: &Bound<'_, PyAny>,
) -> PyResult<i16> {
    controls::pitch_bend_from_ratio(
        crate::messages::integer(numerator, "numerator")?,
        crate::messages::integer(denominator, "denominator")?,
    )
    .map_err(pyo3::exceptions::PyValueError::new_err)
}

pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(normalize_pitch_bend, module)?)?;
    module.add_function(wrap_pyfunction!(pitch_bend_from_normalized, module)?)?;
    module.add_function(wrap_pyfunction!(pitch_bend_from_ratio, module)?)?;
    register_helpers(module)?;
    register_enums(module)?;
    register_observations(module)?;
    Ok(())
}

macro_rules! controllers {
    ($($name:ident),*) => {
        #[doc = controls_doc!(Controller)]
        #[pyclass(eq,frozen,from_py_object,module="middy.controls")]
        #[derive(Clone,Copy,PartialEq,Eq)]
        enum Controller {$($name),*}
        #[pymethods]
        impl Controller {
            #[getter]
            #[doc = controls_doc!(Controller.number)]
            fn number(&self)->u8 {match self {$(Self::$name=>controls::Controller::$name.number()),*}}
            #[pyo3(signature=(*,channel,value))]
            #[doc = controls_doc!(Controller.message)]
            fn message(&self,py:Python<'_>,channel:&Bound<'_,PyAny>,value:&Bound<'_,PyAny>)->PyResult<Py<PyAny>> {
                let channel = crate::messages::integer(channel,"channel")?;
                let value=middy::messages::ControlChange::new(self.number().into(), crate::messages::integer(value,"value")?).and_then(|m| m.with_channel(channel)).map_err(|error|pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
                crate::messages::to_python(py,middy::messages::AnyMessage::ControlChange(value))
            }
        }
    };
}
controllers!(
    BankSelectMsb,
    Modulation,
    Breath,
    Foot,
    PortamentoTime,
    DataEntryMsb,
    ChannelVolume,
    Balance,
    Pan,
    Expression,
    EffectControl1,
    EffectControl2,
    BankSelectLsb,
    DataEntryLsb,
    Hold1,
    Portamento,
    Sostenuto,
    SoftPedal,
    LegatoFootswitch,
    Hold2,
    SoundVariation,
    FilterResonance,
    ReleaseTime,
    AttackTime,
    Brightness,
    DecayTime,
    VibratoRate,
    VibratoDepth,
    VibratoDelay,
    PortamentoControl,
    ReverbSend,
    ChorusSend,
    DataIncrement,
    DataDecrement,
    NrpnLsb,
    NrpnMsb,
    RpnLsb,
    RpnMsb,
    AllSoundOff,
    ResetAllControllers,
    LocalControl,
    AllNotesOff,
    OmniOff,
    OmniOn,
    MonoMode,
    PolyMode
);

macro_rules! helpers {
    (rpn: {$($rpn:ident($($field:ident),*));*}; cc: {$($cc:ident($($arg:ident),*));*})=>{
        $(#[pyfunction]
        #[pyo3(signature=(*,$($field),*))]
        #[doc = controls_doc!($rpn)]
        fn $rpn(py:Python<'_>,$($field:&Bound<'_,PyAny>),*)->PyResult<Py<PyAny>> {
            let value=controls::$rpn($(crate::messages::integer($field,stringify!($field))?),*)
                .map_err(|error|pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
            crate::messages::parameter_set_to_python(py,value)
        })*
        $(#[pyfunction]
        #[pyo3(signature=(*,$($arg),*))]
        #[doc = controls_doc!($cc)]
        fn $cc(py:Python<'_>,$($arg:&Bound<'_,PyAny>),*)->PyResult<Py<PyAny>> {
            let value=controls::$cc($(crate::messages::integer($arg,stringify!($arg))?),*)
                .map_err(|error|pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
            crate::messages::to_python(py,middy::messages::AnyMessage::ControlChange(value))
        })*
        fn register_helpers(module:&Bound<'_,PyModule>)->PyResult<()> {
            $(module.add_function(wrap_pyfunction!($rpn,module)?)?;)*
            $(module.add_function(wrap_pyfunction!($cc,module)?)?;)*
            module.add_class::<Controller>()?;
            module.add_function(wrap_pyfunction!(local_control,module)?)?;
            module.add_function(wrap_pyfunction!(tuning_program,module)?)?;
            Ok(())
        }
    };
}
helpers! {
    rpn: {pitch_bend_sensitivity(channel,semitones,cents);channel_fine_tuning(channel,value);
    channel_coarse_tuning(channel,semitones);tuning_bank(channel,bank);modulation_depth_range(channel,value)};
    cc: {all_sound_off(channel);reset_all_controllers(channel);all_notes_off(channel);omni_off(channel);omni_on(channel);mono_mode(channel,channels);poly_mode(channel)}
}
#[pyfunction]
#[pyo3(signature=(*,channel,program=0))]
#[doc = controls_doc!(tuning_program)]
fn tuning_program(
    py: Python<'_>,
    channel: &Bound<'_, PyAny>,
    #[pyo3(from_py_with = crate::messages::strict_integer)] program: i64,
) -> PyResult<Py<PyAny>> {
    let value = controls::tuning_program(crate::messages::integer(channel, "channel")?, program)
        .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
    crate::messages::parameter_set_to_python(py, value)
}

#[pyfunction]
#[pyo3(signature=(*,channel,enabled))]
#[doc = controls_doc!(local_control)]
fn local_control(
    py: Python<'_>,
    channel: &Bound<'_, PyAny>,
    enabled: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    if !enabled.is_exact_instance_of::<pyo3::types::PyBool>() {
        return Err(pyo3::exceptions::PyTypeError::new_err(
            "enabled must be a bool",
        ));
    }
    let value = controls::local_control(
        crate::messages::integer(channel, "channel")?,
        enabled.extract()?,
    )
    .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
    crate::messages::to_python(py, middy::messages::AnyMessage::ControlChange(value))
}
