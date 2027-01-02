//! Authored strings use reccy's parser; numeric inputs retain native validation.
use pyo3::exceptions::{PyOverflowError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyFloat, PyInt, PyString};
use std::time::{Duration, Instant};

pub fn normalize<'py>(
    value: &Bound<'py, PyAny>,
    unit: &str,
    kind: &str,
) -> PyResult<Bound<'py, PyAny>> {
    if value.is_instance_of::<PyString>() {
        value
            .py()
            .import("middy._units")?
            .getattr(kind)?
            .call1((value, unit))
    } else {
        Ok(value.clone())
    }
}

pub fn nanoseconds(value: &Bound<'_, PyAny>) -> PyResult<u64> {
    crate::files::uint(&normalize(value, "nanosecond", "integer")?)
}

pub fn ticks(value: &Bound<'_, PyAny>) -> PyResult<u64> {
    crate::files::uint(&normalize(value, "tick", "integer")?)
}

pub fn byte_offset(value: &Bound<'_, PyAny>) -> PyResult<u64> {
    crate::files::uint(&normalize(value, "byte", "integer")?)
}

pub fn semitones(value: &Bound<'_, PyAny>) -> PyResult<i64> {
    crate::messages::strict_integer(&normalize(value, "semitone", "integer")?)
}

pub fn rational(value: &Bound<'_, PyAny>, unit: &str) -> PyResult<middy::events::Rational> {
    if !value.is_instance_of::<PyString>() {
        return Ok(value
            .extract::<PyRef<'_, crate::event_values::Rational>>()?
            .value);
    }
    let (numerator, denominator) = value
        .py()
        .import("middy._units")?
        .getattr("rational")?
        .call1((value, unit))?
        .extract::<(i128, i128)>()?;
    middy::events::Rational::new(numerator, denominator)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

#[pyfunction]
pub fn checked_input_seconds(value: &Bound<'_, PyAny>, parameter: &str) -> PyResult<f64> {
    input_duration(value, parameter).map(|(seconds, _)| seconds)
}

pub(crate) fn input_timeout(value: &Bound<'_, PyAny>) -> PyResult<Duration> {
    input_duration(value, "receive timeout").map(|(_, duration)| duration)
}

pub(crate) fn recording_timeout(value: &Bound<'_, PyAny>) -> PyResult<Duration> {
    input_duration(value, "timeout").map(|(_, duration)| duration)
}

fn checked_timeout(timeout: f64, parameter: &str) -> PyResult<Duration> {
    if !timeout.is_finite() || timeout < 0.0 {
        return Err(PyValueError::new_err(format!(
            "{parameter} must be finite and nonnegative"
        )));
    }
    let out_of_range = || PyValueError::new_err(format!("{parameter} exceeds clock range"));
    let duration = Duration::try_from_secs_f64(timeout).map_err(|_| out_of_range())?;
    Instant::now()
        .checked_add(duration)
        .ok_or_else(out_of_range)?;
    Ok(duration)
}

fn input_duration(value: &Bound<'_, PyAny>, parameter: &str) -> PyResult<(f64, Duration)> {
    let convert_overflow = |error: PyErr| {
        if error.is_instance_of::<PyOverflowError>(value.py()) {
            PyValueError::new_err(format!("{parameter} exceeds clock range"))
        } else {
            error
        }
    };
    let value = normalize(value, "second", "real").map_err(convert_overflow)?;
    if value.is_instance_of::<PyBool>()
        || !(value.is_instance_of::<PyInt>() || value.is_instance_of::<PyFloat>())
    {
        return Err(PyValueError::new_err(format!(
            "{parameter} must be seconds or a unit expression"
        )));
    }
    let seconds = value.extract().map_err(convert_overflow)?;
    Ok((seconds, checked_timeout(seconds, parameter)?))
}

pub fn bytes(value: &Bound<'_, PyAny>) -> PyResult<usize> {
    crate::files::limit(&normalize(value, "byte", "integer")?)
}

pub fn bpm_value(value: &Bound<'_, PyAny>) -> PyResult<middy::events::Rational> {
    let (numerator, denominator) = value
        .py()
        .import("middy._units")?
        .getattr("bpm_ratio")?
        .call1((value,))?
        .extract::<(i128, i128)>()
        .map_err(|error| {
            if error.is_instance_of::<PyOverflowError>(value.py()) {
                PyValueError::new_err("BPM exceeds the supported range")
            } else {
                error
            }
        })?;
    middy::events::Rational::new(numerator, denominator)
        .map_err(|error| PyValueError::new_err(error.to_string()))
}

pub fn duration(value: &Bound<'_, PyAny>) -> PyResult<u64> {
    // PyO3 applies from_py_with only to supplied arguments. Binding defaults
    // therefore use native nanoseconds, with public seconds in text_signature.
    crate::files::uint(
        &value
            .py()
            .import("middy._units")?
            .getattr("duration")?
            .call1((value,))?,
    )
}

pub fn field<'py>(value: &Bound<'py, PyAny>, name: &str) -> PyResult<Bound<'py, PyAny>> {
    let unit = match name {
        "ticks" | "tick" | "resolution_ticks" => "tick",
        "semitones" => "semitone",
        "cents" => "cent",
        "hours" => "hour",
        "minutes" => "minute",
        "seconds" => "second",
        "frames" => "frame",
        _ => return Ok(value.clone()),
    };
    normalize(value, unit, "integer")
}
