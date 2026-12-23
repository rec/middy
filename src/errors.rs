use std::io::{self, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};

use pyo3::create_exception;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;

/// Callers must invalidate affected ownership when a native call unwinds.
pub fn native_call<T>(operation: &str, call: impl FnOnce() -> T) -> PyResult<T> {
    catch_unwind(AssertUnwindSafe(call)).map_err(|payload| {
        let detail = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("unknown panic");
        NativePanicError::new_err(format!(
            "native MIDI {operation} panicked; recreate affected resources: {detail}"
        ))
    })
}

pub fn failed_error() -> pyo3::PyErr {
    StateError::new_err("MIDI resource failed; create a new client")
}

/// Diagnostics must not turn cleanup failures into another unwind.
pub fn report_failure(message: &str) {
    let _ = writeln!(io::stderr().lock(), "middy: {message}");
}

create_exception!(
    middy.midi,
    MidiError,
    PyRuntimeError,
    "A native MIDI operation failed."
);
create_exception!(
    middy.midi,
    InitError,
    MidiError,
    "The MIDI backend could not initialize."
);
create_exception!(
    middy.midi,
    CapabilityError,
    MidiError,
    "The requested transport capability is unavailable."
);

pub fn transport_error(error: middy::transport::Error, operation: &str) -> pyo3::PyErr {
    use middy::transport::Error;
    match error {
        Error::Capability(message) => CapabilityError::new_err(message),
        Error::Invalid(message) => pyo3::exceptions::PyValueError::new_err(message),
        Error::Busy | Error::Closed => StateError::new_err(error.to_string()),
        Error::CallbackThread => CallbackThreadError::new_err(error.to_string()),
        Error::Resource(message) => ResourceError::new_err(message),
        Error::Worker(message) => WorkerError::new_err(message),
        Error::Timeout(message) => WorkerTimeoutError::new_err(message),
        Error::CompoundSend {
            completed_messages,
            total_messages,
            cause,
        } => Python::attach(|py| {
            match PyModule::import(py, "middy.midi")
                .and_then(|module| module.getattr("CompoundSendError"))
                .and_then(|class| {
                    class.call1((cause.to_string(), completed_messages, total_messages))
                }) {
                Ok(error) => {
                    let error = PyErr::from_value(error);
                    error.set_cause(py, Some(transport_error(*cause, operation)));
                    error
                }
                Err(error) => error,
            }
        }),
        Error::Native(message) => match operation {
            "init" => InitError::new_err(message),
            "ports" => PortInfoError::new_err(message),
            "open" => ConnectError::new_err(message),
            "send" | "send_command" => SendError::new_err(message),
            _ => MidiError::new_err(message),
        },
    }
}

pub(crate) fn midi_error(error: &middy::midi::Error) -> PyErr {
    use middy::midi::Error;
    match error {
        Error::Init(e) => transport_error(e.clone(), "init"),
        Error::Connect(e) => transport_error(e.clone(), "open"),
        Error::Send(e) => transport_error(e.clone(), "send"),
        Error::Transport(e) => transport_error(e.clone(), "close"),
        Error::Io(e) => pyo3::exceptions::PyOSError::new_err(e.to_string()),
        Error::Value(e) => pyo3::exceptions::PyValueError::new_err(e.to_string()),
        Error::Closed | Error::Cancelled => StateError::new_err(error.to_string()),
        Error::Shared(e) => midi_error(e),
        Error::Cleanup { primary, cleanup } => Python::attach(|py| {
            let errors = vec![
                midi_error(primary).into_value(py),
                midi_error(cleanup).into_value(py),
            ];
            PyModule::import(py, "builtins")
                .and_then(|module| module.getattr("BaseExceptionGroup"))
                .and_then(|class| class.call1(("MIDI cleanup also failed", errors)))
                .map_or_else(std::convert::identity, PyErr::from_value)
        }),
        Error::BroadcastSend(failure) => Python::attach(|py| {
            let middy::midi::BroadcastSendError {
                completed_ports,
                failed_port,
                total_ports,
                cause,
            } = failure.as_ref();
            let result = (|| {
                let completed = completed_ports
                    .iter()
                    .map(|p| {
                        Py::new(
                            py,
                            crate::ports::PortInfo {
                                value: std::sync::Arc::new(p.clone()),
                            },
                        )
                    })
                    .collect::<PyResult<Vec<_>>>()?;
                let failed = Py::new(
                    py,
                    crate::ports::PortInfo {
                        value: std::sync::Arc::new(failed_port.clone()),
                    },
                )?;
                PyModule::import(py, "middy.midi")?
                    .getattr("BroadcastSendError")?
                    .call1((error.to_string(), completed, failed, *total_ports))
                    .map(PyErr::from_value)
            })();
            match result {
                Ok(error) => {
                    error.set_cause(py, Some(midi_error(cause)));
                    error
                }
                Err(error) => error,
            }
        }),
    }
}
create_exception!(
    middy.midi,
    PortInfoError,
    MidiError,
    "Port information could not be retrieved."
);
create_exception!(
    middy.midi,
    ConnectError,
    MidiError,
    "A MIDI connection could not be opened."
);
create_exception!(
    middy.midi,
    SendError,
    MidiError,
    "A MIDI message could not be sent."
);

create_exception!(
    middy.midi,
    StateError,
    MidiError,
    "MIDI ownership state prevents this operation."
);
create_exception!(
    middy.midi,
    CallbackThreadError,
    MidiError,
    "A blocking MIDI operation was attempted from a callback."
);
create_exception!(
    middy.midi,
    NativePanicError,
    MidiError,
    "A recoverable native MIDI panic occurred."
);
create_exception!(
    middy.midi,
    ResourceError,
    MidiError,
    "MIDI lifecycle resources could not be allocated."
);
create_exception!(
    middy.midi,
    WorkerError,
    MidiError,
    "The MIDI worker exited or communication failed."
);
pyo3::import_exception!(middy.midi, WorkerTimeoutError);
