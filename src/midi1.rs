//! Pure Python codec entry points. Never initializes native MIDI transport.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use middy::midi1;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::messages;

#[doc = midi1_doc!(DiagnosticKind)]
#[pyclass(eq, frozen, from_py_object, module = "middy.midi1")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DiagnosticKind {
    UnexpectedData,
    UndefinedStatus,
    UnexpectedEnd,
    InterruptedMessage,
    InterruptedSysEx,
    SysExTooLarge,
    TruncatedMessage,
    TruncatedSysEx,
}

#[doc = midi1_doc!(Diagnostic)]
#[pyclass(frozen, module = "middy.midi1")]
struct Diagnostic {
    value: midi1::Diagnostic,
}

#[pymethods]
impl Diagnostic {
    #[getter]
    #[doc = midi1_doc!(Diagnostic.kind)]
    fn kind(&self) -> DiagnosticKind {
        match self.value.kind {
            midi1::DiagnosticKind::UnexpectedData => DiagnosticKind::UnexpectedData,
            midi1::DiagnosticKind::UndefinedStatus => DiagnosticKind::UndefinedStatus,
            midi1::DiagnosticKind::UnexpectedEnd => DiagnosticKind::UnexpectedEnd,
            midi1::DiagnosticKind::InterruptedMessage => DiagnosticKind::InterruptedMessage,
            midi1::DiagnosticKind::InterruptedSysEx => DiagnosticKind::InterruptedSysEx,
            midi1::DiagnosticKind::SysExTooLarge => DiagnosticKind::SysExTooLarge,
            midi1::DiagnosticKind::TruncatedMessage => DiagnosticKind::TruncatedMessage,
            midi1::DiagnosticKind::TruncatedSysEx => DiagnosticKind::TruncatedSysEx,
        }
    }
    #[getter]
    #[doc = midi1_doc!(Diagnostic.offset)]
    fn offset(&self) -> usize {
        self.value.offset
    }
    #[getter]
    #[doc = midi1_doc!(Diagnostic.byte)]
    fn byte(&self) -> Option<u8> {
        self.value.byte
    }
    fn __repr__(&self) -> String {
        format!(
            "Diagnostic(kind=DiagnosticKind.{:?}, offset={}, byte={})",
            self.kind(),
            self.offset(),
            self.byte()
                .map_or_else(|| "None".into(), |byte| byte.to_string()),
        )
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|other| self.value == other.value)
    }
    fn __hash__(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.value.hash(&mut hasher);
        hasher.finish()
    }
}

#[doc = midi1_doc!(Decoder)]
#[pyclass(module = "middy.midi1")]
struct Decoder {
    value: midi1::Decoder,
}

#[pymethods]
impl Decoder {
    #[new]
    #[pyo3(signature = (*, sysex_limit=1_048_576))]
    fn new(#[pyo3(from_py_with = strict_limit)] sysex_limit: usize) -> PyResult<Self> {
        Ok(Self {
            value: midi1::Decoder::new(sysex_limit)
                .map_err(|error| PyValueError::new_err(error.to_string()))?,
        })
    }
    #[getter]
    #[doc = midi1_doc!(Decoder.sysex_limit)]
    fn sysex_limit(&self) -> usize {
        self.value.sysex_limit()
    }
    #[doc = midi1_doc!(Decoder.feed)]
    fn feed(&mut self, py: Python<'_>, data: &Bound<'_, PyAny>) -> PyResult<Vec<Py<PyAny>>> {
        if let Ok(bytes) = data.cast::<PyBytes>() {
            return self.decode_bytes(py, bytes.as_bytes());
        }
        let buffer = PyBuffer::<u8>::get(data)?;
        if buffer.dimensions() != 1 {
            return Err(PyTypeError::new_err(
                "data must be a one-dimensional unsigned-byte buffer",
            ));
        }
        let data = buffer.to_vec(py)?;
        self.decode_bytes(py, &data)
    }
    #[doc = midi1_doc!(Decoder.finish)]
    fn finish(&mut self, py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
        items_to_python(py, self.value.finish())
    }
    #[doc = midi1_doc!(Decoder.reset)]
    fn reset(&mut self) {
        self.value.reset();
    }
}

impl Decoder {
    fn decode_bytes(&mut self, py: Python<'_>, data: &[u8]) -> PyResult<Vec<Py<PyAny>>> {
        // Convert dense streams incrementally so the entire native message
        // vector never has to coexist with the Python result. The decoder
        // owns running status, offsets, partial messages and SysEx assembly.
        const BLOCK: usize = 4096;
        if data.len() <= BLOCK {
            return items_to_python(py, self.value.feed(data));
        }
        let mut result = Vec::new();
        for block in data.chunks(BLOCK) {
            result.extend(items_to_python(py, self.value.feed(block))?);
        }
        Ok(result)
    }
}

fn strict_limit(value: &Bound<'_, PyAny>) -> PyResult<usize> {
    usize::try_from(messages::integer(
        &crate::units::normalize(value, "byte", "integer")?,
        "sysex_limit",
    )?)
    .map_err(|_| PyValueError::new_err("sysex_limit must be positive"))
}

#[pyfunction]
#[doc = midi1_doc!(encode)]
fn encode<'py>(py: Python<'py>, message: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
    Ok(PyBytes::new(py, &messages::encode_message(message)?))
}

#[pyfunction]
#[doc = midi1_doc!(expand)]
fn expand(py: Python<'_>, command: &Bound<'_, PyAny>) -> PyResult<Vec<Py<PyAny>>> {
    let payload = crate::event_values::with_metadata(
        command,
        middy::events::Payload::Command(messages::extract_command(command)?),
    )?;
    let middy::events::Payload::Command(value) = payload else {
        unreachable!()
    };
    midi1::expand(&value)
        .map_err(|e| PyValueError::new_err(e.to_string()))?
        .into_iter()
        .map(|message| crate::event_values::to_python(py, middy::events::Payload::Message(message)))
        .collect()
}

pub fn prepare_command<'py>(
    py: Python<'py>,
    command: &middy::messages::AnyCommand,
) -> PyResult<Bound<'py, pyo3::types::PyTuple>> {
    use middy::messages::PrimitiveMessage;
    let packets = midi1::expand(command)
        .and_then(|messages| {
            messages
                .iter()
                .map(PrimitiveMessage::encode)
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|error| PyValueError::new_err(error.to_string()))?;
    pyo3::types::PyTuple::new(py, packets.iter().map(|bytes| PyBytes::new(py, bytes)))
}

fn items_to_python(py: Python<'_>, items: Vec<midi1::DecodeItem>) -> PyResult<Vec<Py<PyAny>>> {
    items
        .into_iter()
        .map(|item| match item {
            midi1::DecodeItem::Message(message) => messages::to_python(py, message),
            midi1::DecodeItem::Diagnostic(value) => {
                Ok(Py::new(py, Diagnostic { value })?.into_any())
            }
        })
        .collect()
}

pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<DiagnosticKind>()?;
    module.add_class::<Diagnostic>()?;
    module.add_class::<Decoder>()?;
    module.add_function(wrap_pyfunction!(encode, module)?)?;
    module.add_function(wrap_pyfunction!(expand, module)?)?;
    Ok(())
}
