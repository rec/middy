//! Python connection, clock and exception adapters for shared Rust workflow loops.
pub(crate) mod native_routing;
use middy::{
    drivers::{Receiver, Sender},
    events::{Cancellation, InputItem, Payload, PlaybackClock},
    midi,
    routing::{Delivery, Dispatch},
};
use pyo3::exceptions::{PyKeyboardInterrupt, PyOSError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyMemoryView, PyString};
use std::{cell::RefCell, collections::BTreeMap, io, time::Duration};

struct Calls<'py> {
    py: Python<'py>,
    failure: RefCell<Option<PyErr>>,
}
impl<'py> Calls<'py> {
    fn new(py: Python<'py>) -> Self {
        Self {
            py,
            failure: RefCell::new(None),
        }
    }
    fn convert<T>(&self, result: PyResult<T>) -> midi::Result<T> {
        result.map_err(|error| {
            let kind = if error.is_instance_of::<PyKeyboardInterrupt>(self.py) {
                io::ErrorKind::Interrupted
            } else {
                io::ErrorKind::Other
            };
            let message = error
                .value(self.py)
                .str()
                .map(|s| s.to_string())
                .unwrap_or_else(|_| error.to_string());
            if self.failure.borrow().is_none() {
                *self.failure.borrow_mut() = Some(error);
            }
            io::Error::new(kind, message).into()
        })
    }
    fn check(&self) -> midi::Result<()> {
        if let Some(error) = self.failure.borrow().as_ref() {
            let kind = if error.is_instance_of::<PyKeyboardInterrupt>(self.py) {
                io::ErrorKind::Interrupted
            } else {
                io::ErrorKind::Other
            };
            return Err(io::Error::new(kind, error.to_string()).into());
        }
        self.convert(self.py.check_signals())
    }
    fn finish<T>(&self, result: midi::Result<T>, propagate_expected: bool) -> PyResult<T> {
        if let Some(error) = self.failure.borrow_mut().take() {
            if (propagate_expected || !expected(self.py, &error))
                && !error.is_instance_of::<PyKeyboardInterrupt>(self.py)
            {
                return Err(error);
            }
        }
        result.map_err(|e| PyValueError::new_err(e.to_string()))
    }
}
fn expected(py: Python<'_>, error: &PyErr) -> bool {
    error.is_instance_of::<crate::errors::MidiError>(py)
        || error.is_instance_of::<PyOSError>(py)
        || error.is_instance_of::<PyValueError>(py)
}
struct Output<'a, 'py> {
    calls: &'a Calls<'py>,
    object: Bound<'py, PyAny>,
}
struct Input<'a, 'py> {
    calls: &'a Calls<'py>,
    object: Bound<'py, PyAny>,
}
impl Receiver for Input<'_, '_> {
    fn follows_ports(&self) -> bool {
        self.object
            .getattr("_input")
            .and_then(|state| state.getattr("connection"))
            .is_ok_and(|connection| {
                // An implicit open on the first receive follows port selection.
                connection.is_none()
                    || connection
                        .getattr("_all")
                        .and_then(|value| value.is_truthy())
                        .unwrap_or(false)
            })
    }

    fn supports_routing_batches(&self) -> bool {
        self.object.is_exact_instance_of::<crate::testing::Input>()
            || self
                .calls
                .py
                .import("middy._clients")
                .and_then(|module| module.getattr("Input"))
                .is_ok_and(|class| self.object.get_type().is(class))
    }

    fn single_source(&self) -> midi::Result<Option<(String, middy::events::Clock)>> {
        let Some(source) = self
            .calls
            .convert(self.object.getattr_opt("_monitor_source"))?
        else {
            return Ok(None);
        };
        let source = self
            .calls
            .convert(source.extract::<Option<(String, PyRef<'_, crate::packets::Clock>)>>())?;
        Ok(source.map(|(stream, clock)| (stream, clock.value.clone())))
    }
    fn dropped_packets(&self) -> midi::Result<u64> {
        self.calls.convert(
            self.object
                .getattr("dropped_packets")
                .and_then(|v| v.extract()),
        )
    }
    fn check_monitor(&self) -> midi::Result<()> {
        self.calls.check()?;
        let failure = self.calls.convert(self.object.getattr("failure"))?;
        if !failure.is_none() {
            return self.calls.convert(Err(PyErr::from_value(failure)));
        }
        if self
            .calls
            .convert(
                self.object
                    .getattr_opt("closed")
                    .and_then(|v| v.map(|v| v.is_truthy()).transpose()),
            )?
            .unwrap_or(false)
        {
            return self
                .calls
                .convert(Err(crate::errors::StateError::new_err("input is closed")));
        }
        Ok(())
    }
    fn receive(&mut self, timeout: Duration) -> midi::Result<Option<InputItem>> {
        self.calls.check()?;
        let kwargs = PyDict::new(self.calls.py);
        self.calls
            .convert(kwargs.set_item("timeout", timeout.as_secs_f64()))?;
        let value = self
            .calls
            .convert(self.object.call_method("receive", (), Some(&kwargs)))?;
        if value.is_none() {
            // An empty testing.Input polls immediately. Let a Python thread
            // cancel the workflow even when no receive call blocks.
            self.calls.py.detach(std::thread::yield_now);
            return Ok(None);
        }
        self.item(&value).map(Some)
    }

    fn receive_routed(
        &mut self,
        timeout: Duration,
        limit: usize,
        visit: &mut dyn FnMut(InputItem) -> midi::Result<bool>,
    ) -> midi::Result<()> {
        if limit == 1 || self.object.is_exact_instance_of::<crate::testing::Input>() {
            for index in 0..limit {
                let next = if index == 0 {
                    self.receive(timeout)?
                } else {
                    self.calls.check()?;
                    let input = self.object.cast::<crate::testing::Input>().unwrap();
                    let mut input = self
                        .calls
                        .convert(input.try_borrow_mut().map_err(PyErr::from))?;
                    Receiver::receive_short(&mut input.value)?
                };
                let Some(item) = next else {
                    break;
                };
                if !visit(item)? {
                    break;
                }
            }
            return Ok(());
        }
        // Only exact built-in live inputs can reach this path. Leave the
        // unread tail in the queue when admission stops partway through.
        self.calls.check()?;
        let items = self.calls.convert(
            self.object
                .call_method1("_routing_items", (timeout.as_secs_f64(),)),
        )?;
        let result: midi::Result<()> = (|| {
            for value in self.calls.convert(items.try_iter())?.take(limit) {
                if !visit(self.item(&self.calls.convert(value)?)?)? {
                    break;
                }
            }
            Ok(())
        })();
        let closed = items.call_method0("close");
        result?;
        self.calls.convert(closed).map(|_| ())
    }
}
impl Input<'_, '_> {
    fn item(&self, value: &Bound<'_, PyAny>) -> midi::Result<InputItem> {
        if let Ok(d) = value.extract::<PyRef<'_, crate::live::StreamDiagnostic>>() {
            return Ok(InputItem::Diagnostic(d.value.clone()));
        }
        self.calls
            .convert(crate::event_values::extract_with_profiles(value))
            .map(|v| InputItem::Message(Box::new(v)))
    }
}
impl Sender for Output<'_, '_> {
    fn routing_channel(&self) -> Option<u8> {
        if !self.is_builtin() {
            return None;
        }
        self.object
            .getattr("channel")
            .ok()?
            .extract()
            .ok()
            .flatten()
    }

    fn routing_identity(&self) -> Option<usize> {
        Some(self.object.as_ptr() as usize)
    }

    fn routing_limit(&self) -> usize {
        if !self.is_builtin()
            || !self
                .object
                .getattr("encoding")
                .and_then(|e| e.extract::<crate::packets::Encoding>().map_err(PyErr::from))
                .is_ok_and(|e| e == crate::packets::Encoding::Midi1Bytes)
        {
            return 1;
        }
        let limit = |name| {
            self.object
                .getattr(name)
                .and_then(|v| v.extract::<usize>())
                .unwrap_or(usize::MAX)
        };
        limit("sequence_event_limit")
            .min(limit("sequence_byte_limit") / 3)
            .clamp(1, 128)
    }

    fn send_routed(&mut self, deliveries: &[Delivery]) -> Result<(), (usize, midi::Error)> {
        let mut completed = 0;
        let mut closed = false;
        let result = (|| {
            self.calls.check()?;
            closed = self
                .calls
                .convert(
                    self.object
                        .getattr_opt("closed")
                        .and_then(|v| v.map(|v| v.is_truthy()).transpose()),
                )?
                .unwrap_or(false);
            if let [delivery] = deliveries {
                return self.send(delivery.message.clone());
            }
            let py = self.calls.py;
            let args = self.calls.convert(
                deliveries
                    .iter()
                    .map(|d| crate::event_values::to_python(py, d.message.clone()))
                    .collect::<PyResult<Vec<_>>>()
                    .and_then(|values| pyo3::types::PyTuple::new(py, values)),
            )?;
            // Positional messages are immediate even with source timestamps.
            let result = self.object.call_method1("send", args);
            if let Err(error) = &result {
                if let Ok(report) = error.value(py).getattr("report").and_then(|r| {
                    r.cast_into::<crate::playback::PlaybackReport>()
                        .map_err(PyErr::from)
                }) {
                    completed = report.borrow().value.sent_events as usize;
                }
            }
            self.calls.convert(result)?;
            Ok(())
        })();
        result.map_err(|error| {
            if closed {
                return (completed, midi::Error::Closed);
            }
            let mut failure = self.calls.failure.borrow_mut();
            if let Some(cause) = failure
                .as_ref()
                .and_then(|e| e.cause(self.calls.py))
                .and_then(|e| routing_failure(self.calls.py, &e))
            {
                // This delivery belongs to the router's recovery queue. Do
                // not poison the next driver's check with its Python wrapper.
                *failure = None;
                return (completed, cause);
            }
            (completed, error)
        })
    }

    fn send_routed_stamped(
        &mut self,
        deliveries: &[Delivery],
        dispatch: Dispatch<'_>,
    ) -> Result<bool, (usize, midi::Error)> {
        self.try_send_group(deliveries, dispatch)
            .unwrap_or_else(|| self.send_routed(deliveries).map(|()| true))
    }

    fn send_management(&mut self, message: middy::ci::Management) -> midi::Result<()> {
        self.calls.check()?;
        let message = self
            .calls
            .convert(crate::ci::to_python(self.calls.py, message))?;
        self.send_python(message)
    }
    fn send(&mut self, message: Payload) -> midi::Result<()> {
        self.calls.check()?;
        let message = self
            .calls
            .convert(crate::event_values::to_python(self.calls.py, message))?;
        self.send_python(message)
    }
}
fn routing_failure(py: Python<'_>, error: &PyErr) -> Option<midi::Error> {
    let failure = error.value(py).getattr("_routing_failure").ok()?;
    let cause = failure.cast::<crate::output::RoutingFailure>().ok()?;
    Some(midi::Error::Shared(cause.get().0.clone()))
}

impl Output<'_, '_> {
    fn is_live(&self) -> bool {
        self.calls
            .py
            .import("middy._clients")
            .and_then(|module| module.getattr("Output"))
            .is_ok_and(|class| self.object.get_type().is(class))
    }

    fn try_send_group(
        &self,
        deliveries: &[Delivery],
        dispatch: Dispatch<'_>,
    ) -> Option<Result<bool, (usize, midi::Error)>> {
        if !self.is_live() {
            return None;
        }
        if let Err(error) = self.calls.check() {
            return Some(Err((0, error)));
        }
        let py = self.calls.py;
        let result = (|| {
            let state = self.object.getattr("_output")?;
            if state.getattr("closed")?.is_truthy()? {
                return Ok(None);
            }
            let mut connection = state.getattr("_native")?;
            if connection.is_none()
                && (self.object.getattr("recover")?.is_truthy()?
                    || !self.object.getattr("port")?.is_none())
            {
                self.object.call_method0("open")?;
                connection = state.getattr("_native")?;
            }
            let Ok(connection) = connection.cast::<crate::output::OutputConnection>() else {
                return Ok(None);
            };
            let tracker = state
                .getattr("send_lock")?
                .cast_into::<crate::output::OutputState>()?;
            Ok(connection.get().route_group(
                Some(py),
                tracker.get(),
                deliveries,
                self.object.getattr("channel")?.extract()?,
                self.object
                    .getattr("sequence_byte_limit")?
                    .extract()
                    .unwrap_or(usize::MAX),
                dispatch,
            ))
        })();
        match result {
            Ok(result) => result.map(|result| {
                result.map_err(|(completed, error)| self.group_failure(completed, error))
            }),
            Err(error) => Some(Err(self.group_failure(0, error))),
        }
    }

    fn group_failure(&self, completed: usize, error: PyErr) -> (usize, midi::Error) {
        let py = self.calls.py;
        if let Some(cause) = routing_failure(py, &error) {
            return (completed, cause);
        }
        let report = middy::events::PlaybackReport {
            sent_events: completed as u64,
            ..Default::default()
        };
        let cause = self
            .calls
            .convert(crate::playback::playback_result(py, Err(error), report))
            .err()
            .expect("failed group send");
        (completed, cause)
    }

    fn is_builtin(&self) -> bool {
        ["middy._clients", "middy.testing"].iter().any(|module| {
            self.calls
                .py
                .import(*module)
                .and_then(|m| m.getattr("Output"))
                .is_ok_and(|class| self.object.get_type().is(class))
        })
    }

    fn send_python(&self, message: Py<PyAny>) -> midi::Result<()> {
        let method = if self.is_live() {
            "_send_strict"
        } else {
            "send"
        };
        let report = self
            .calls
            .convert(self.object.call_method1(method, (message,)))?;
        if report
            .extract::<PyRef<'_, crate::playback::PlaybackReport>>()
            .is_ok_and(|report| report.value.cancelled)
        {
            return Err(midi::Error::Cancelled);
        }
        Ok(())
    }
}
struct Clock<'a, 'py> {
    calls: &'a Calls<'py>,
    now: Bound<'py, PyAny>,
    cancel: Bound<'py, PyAny>,
    last: u64,
}
impl PlaybackClock for Clock<'_, '_> {
    fn now_ns(&mut self) -> u64 {
        if let Ok(now) = self
            .calls
            .convert(self.now.call0().and_then(|n| n.extract()))
        {
            self.last = now;
        }
        self.last
    }
    fn wait_until(&mut self, deadline: u64, cancel: &Cancellation) -> io::Result<bool> {
        self.calls.check().map_err(io::Error::from)?;
        let seconds = (deadline.saturating_sub(self.last) as f64 / 1_000_000_000.0).min(0.05);
        self.calls
            .convert(self.cancel.call_method1("wait_for", (seconds,)))
            .map_err(io::Error::from)?;
        Ok(!cancel.cancelled())
    }
}

// A stream ID is available before opening. Subscribe before sending any request
// so an immediate reply cannot arrive before the first receive call.
fn reply_stream(receiver: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Some(connect) = receiver.getattr_opt("_ensure_connection")? {
        if receiver.getattr("closed")?.is_truthy()? {
            return Err(crate::errors::StateError::new_err("input is closed"));
        }
        connect.call0()?;
    }
    receiver.getattr("stream")?.extract()
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_identify(
    py: Python<'_>,
    receiver: Bound<'_, PyAny>,
    output: Bound<'_, PyAny>,
    device_id: u8,
    #[pyo3(from_py_with=crate::units::duration)] timeout: u64,
    #[pyo3(from_py_with=crate::files::limit)] message_limit: usize,
    #[pyo3(from_py_with=crate::units::bytes)] byte_limit: usize,
    #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
    cancel: Bound<'_, PyAny>,
    now: Bound<'_, PyAny>,
) -> PyResult<crate::universal::IdentityReport> {
    let stream = reply_stream(&receiver)?;
    let token = cancel
        .extract::<PyRef<'_, crate::playback::Cancellation>>()?
        .value
        .clone();
    let calls = Calls::new(py);
    let mut receiver = Input {
        calls: &calls,
        object: receiver,
    };
    let mut output = Output {
        calls: &calls,
        object: output,
    };
    let mut clock = Clock {
        calls: &calls,
        now,
        cancel,
        last: 0,
    };
    let result = middy::universal::identify_with(
        &mut receiver,
        &mut output,
        &stream,
        &middy::universal::IdentityOptions {
            device_id,
            timeout: Duration::from_nanos(timeout),
            message_limit,
            byte_limit,
            payload_limit,
            cancel: token,
        },
        &mut clock,
    );
    calls.finish(
        result.map(|value| crate::universal::IdentityReport { value }),
        false,
    )
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_sysex_dump(
    py: Python<'_>,
    receiver: Bound<'_, PyAny>,
    output: Bound<'_, PyAny>,
    model: Option<String>,
    scope: String,
    device_id: Option<u8>,
    #[pyo3(from_py_with=crate::units::duration)] timeout: u64,
    #[pyo3(from_py_with=crate::units::duration)] silence: u64,
    #[pyo3(from_py_with=crate::units::duration)] identity_timeout: u64,
    #[pyo3(from_py_with=crate::files::limit)] message_limit: usize,
    #[pyo3(from_py_with=crate::units::bytes)] byte_limit: usize,
    #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
    cancel: Bound<'_, PyAny>,
    now: Bound<'_, PyAny>,
) -> PyResult<crate::sysex::DumpReport> {
    let token = cancel
        .extract::<PyRef<'_, crate::playback::Cancellation>>()?
        .value
        .clone();
    let calls = Calls::new(py);
    let mut receiver = Input {
        calls: &calls,
        object: receiver,
    };
    let mut output = if output.is_none() {
        None
    } else {
        Some(Output {
            calls: &calls,
            object: output,
        })
    };
    let mut clock = Clock {
        calls: &calls,
        now,
        cancel,
        last: 0,
    };
    let options = middy::sysex::DumpOptions {
        scope,
        device_id,
        timeout: Duration::from_nanos(timeout),
        silence: Duration::from_nanos(silence),
        identity_timeout: Duration::from_nanos(identity_timeout),
        message_limit,
        byte_limit,
        payload_limit,
        cancel: token,
    };
    let mut stream_failed = false;
    let result = middy::sysex::dump_with(
        &mut receiver,
        output.as_mut(),
        |receiver| {
            let result = reply_stream(&receiver.object);
            stream_failed = result.is_err();
            calls.convert(result)
        },
        model.as_deref(),
        &options,
        &mut clock,
    );
    if stream_failed {
        return Err(calls
            .failure
            .into_inner()
            .expect("stream error was retained"));
    }
    calls.finish(
        result.map(|value| crate::sysex::DumpReport { value }),
        false,
    )
}

#[pyfunction]
pub(crate) fn run_tuning(
    py: Python<'_>,
    mut query: PyRefMut<'_, crate::tuning::Query>,
    receiver: Bound<'_, PyAny>,
    output: Bound<'_, PyAny>,
    cancel: Bound<'_, PyAny>,
    now: Bound<'_, PyAny>,
) -> PyResult<crate::tuning::QueryReport> {
    if query.value.snapshot().status != "ready" {
        return Err(PyValueError::new_err("query must be fresh"));
    }
    let stream = reply_stream(&receiver)?;
    query
        .value
        .check_receiver_stream(&stream)
        .map_err(|error| PyValueError::new_err(error.to_string()))?;
    let token = cancel
        .extract::<PyRef<'_, crate::playback::Cancellation>>()?
        .value
        .clone();
    let calls = Calls::new(py);
    let mut receiver = Input {
        calls: &calls,
        object: receiver,
    };
    let mut output = Output {
        calls: &calls,
        object: output,
    };
    let mut clock = Clock {
        calls: &calls,
        now,
        cancel,
        last: 0,
    };
    if let Err(error) = middy::tuning::query_with(
        &mut query.value,
        &mut receiver,
        &mut output,
        &mut clock,
        &token,
    ) {
        query.value.fail(&error.to_string());
    }
    calls.finish(
        Ok(crate::tuning::QueryReport {
            value: query.value.snapshot(),
        }),
        false,
    )
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_ci(
    py: Python<'_>,
    mut browser: PyRefMut<'_, crate::ci::Browser>,
    receiver: Bound<'_, PyAny>,
    output: Bound<'_, PyAny>,
    cancel: Bound<'_, PyAny>,
    now: Bound<'_, PyAny>,
    #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
    #[pyo3(from_py_with=crate::units::bytes)] byte_limit: usize,
) -> PyResult<crate::ci::BrowseReport> {
    if browser.value.snapshot().status != "ready" {
        return Err(PyValueError::new_err("browser must be fresh"));
    }
    if reply_stream(&receiver)? != browser.value.route().input() {
        return Err(PyValueError::new_err(
            "browser route must match the receiver stream",
        ));
    }
    let token = cancel
        .extract::<PyRef<'_, crate::playback::Cancellation>>()?
        .value
        .clone();
    let calls = Calls::new(py);
    let mut receiver = Input {
        calls: &calls,
        object: receiver,
    };
    let mut output = Output {
        calls: &calls,
        object: output,
    };
    let mut clock = Clock {
        calls: &calls,
        now,
        cancel,
        last: 0,
    };
    let options = middy::ci::Options {
        cancel: token,
        payload_limit,
        byte_limit,
    };
    let result = middy::ci::browse_with(
        &mut browser.value,
        &mut receiver,
        &mut output,
        &mut clock,
        &options,
    );
    calls
        .finish(result, true)
        .map(|value| crate::ci::BrowseReport { value })
}

#[doc = routing_doc!(run)]
#[pyfunction(name = "run")]
#[pyo3(signature=(router, receiver, outputs, *, duration=None, cancel=None))]
pub(crate) fn run_routing(
    py: Python<'_>,
    router: PyRefMut<'_, crate::routing::Router>,
    receiver: Bound<'_, PyAny>,
    outputs: Bound<'_, PyAny>,
    duration: Option<&Bound<'_, PyAny>>,
    cancel: Option<PyRef<'_, crate::playback::Cancellation>>,
) -> PyResult<crate::routing::Report> {
    run_routes(
        py,
        router,
        receiver,
        outputs,
        (duration, cancel),
        false,
        None,
    )
}

#[pyfunction]
#[pyo3(signature=(router, receiver, outputs, *, duration=None, cancel=None, transform=None, pair_notes=true))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn _run_forward(
    py: Python<'_>,
    router: PyRefMut<'_, crate::routing::Router>,
    receiver: Bound<'_, PyAny>,
    outputs: Bound<'_, PyAny>,
    duration: Option<&Bound<'_, PyAny>>,
    cancel: Option<PyRef<'_, crate::playback::Cancellation>>,
    transform: Option<&Bound<'_, PyAny>>,
    #[pyo3(from_py_with=crate::ump::boolean)] pair_notes: bool,
) -> PyResult<crate::routing::Report> {
    run_routes(
        py,
        router,
        receiver,
        outputs,
        (duration, cancel),
        true,
        transform.map(|callback| (callback, pair_notes)),
    )
}

fn run_routes(
    py: Python<'_>,
    mut router: PyRefMut<'_, crate::routing::Router>,
    receiver: Bound<'_, PyAny>,
    outputs: Bound<'_, PyAny>,
    (duration, cancel): (
        Option<&Bound<'_, PyAny>>,
        Option<PyRef<'_, crate::playback::Cancellation>>,
    ),
    _inline: bool,
    transform: Option<(&Bound<'_, PyAny>, bool)>,
) -> PyResult<crate::routing::Report> {
    let duration = duration
        .map(crate::units::duration)
        .transpose()?
        .map(Duration::from_nanos);
    let result = (|| {
        let calls = Calls::new(py);
        let mut bindings: BTreeMap<_, _> = router
            .value
            .destinations()
            .map(|destination| {
                Ok((
                    destination.to_owned(),
                    Output {
                        calls: &calls,
                        object: outputs.get_item(destination)?,
                    },
                ))
            })
            .collect::<PyResult<_>>()?;
        let mut receiver = Input {
            calls: &calls,
            object: receiver,
        };
        let cancel = cancel.as_ref().map(|c| &c.value);
        if transform.is_some_and(|(callback, _)| !callback.is_callable()) {
            return Err(PyTypeError::new_err(
                "forwarding transform must be callable",
            ));
        }
        if let Some(report) = native_routing::run(
            py,
            &mut router.value,
            &receiver,
            &bindings,
            (duration, cancel),
            transform,
            #[cfg(any(target_os = "macos", feature = "inline-forward"))]
            _inline,
        )? {
            return Ok(crate::routing::Report { value: report });
        }
        let result = if let Some((callback, pair_notes)) = transform {
            // A callback failure must stay available as the Python cause
            // without preventing the driver from sending cleanup releases.
            let transform_calls = Calls::new(py);
            let result = middy::routing::run_transformed(
                &mut router.value,
                &mut receiver,
                &mut bindings,
                duration,
                cancel,
                pair_notes,
                &mut |message| transform_calls.convert(transform_message(callback, message)),
            );
            if let Some(error) = transform_calls.failure.into_inner() {
                return Err(error);
            }
            result
        } else {
            middy::routing::run(
                &mut router.value,
                &mut receiver,
                &mut bindings,
                duration,
                cancel,
            )
        };
        if let Some(error) = calls.failure.borrow_mut().take() {
            return Err(error);
        }
        result
            .map(|value| crate::routing::Report { value })
            .map_err(|e| crate::errors::midi_error(&e.cause))
    })();
    match result {
        Ok(report) => Ok(report),
        Err(cause) => Err(crate::routing::failure(py, cause, router.value.snapshot())?),
    }
}

fn transform_message(callback: &Bound<'_, PyAny>, message: Payload) -> PyResult<Vec<Payload>> {
    let value = callback.call1((crate::event_values::to_python(callback.py(), message)?,))?;
    if value.is_none() {
        return Ok(Vec::new());
    }
    if value.is_instance_of::<crate::messages::Message>() {
        return Ok(vec![transform_payload(&value)?]);
    }
    if value.is_instance_of::<PyBytes>()
        || value.is_instance_of::<PyByteArray>()
        || value.is_instance_of::<PyMemoryView>()
        || value.is_instance_of::<PyString>()
        || value.is_instance_of::<crate::packets::UmpWords>()
    {
        return Err(PyTypeError::new_err(
            "forwarding transform requires decoded messages",
        ));
    }
    let mut messages = Vec::new();
    for (index, item) in value.try_iter()?.enumerate() {
        let item = item?;
        // The default single-output router has room for 128 deliveries.
        // Count None entries as well, so even an iterable of discarded
        // entries cannot keep a route busy indefinitely.
        if index == 128 {
            return Err(PyValueError::new_err(
                "forwarding transform exceeds 128 returned items",
            ));
        }
        if !item.is_none() {
            messages.push(transform_payload(&item)?);
        }
    }
    Ok(messages)
}

fn transform_payload(value: &Bound<'_, PyAny>) -> PyResult<Payload> {
    match crate::event_values::extract(value)? {
        Payload::Command(_) => Err(PyTypeError::new_err(
            "forwarding transform requires decoded messages",
        )),
        message => Ok(message),
    }
}

#[pyclass(module = "middy._core")]
pub(crate) struct DiscoveryPollState {
    value: middy::discovery::PollState,
    encoding: middy::transport::Encoding,
}
#[pymethods]
impl DiscoveryPollState {
    #[new]
    fn new(
        encoding: crate::packets::Encoding,
        #[pyo3(from_py_with=crate::files::limit)] port_limit: usize,
        #[pyo3(from_py_with=crate::files::limit)] detail_limit: usize,
        #[pyo3(from_py_with=crate::files::limit)] history_limit: usize,
    ) -> PyResult<Self> {
        Ok(Self {
            value: middy::discovery::PollState::new(port_limit, detail_limit, history_limit)
                .map_err(|e| PyValueError::new_err(e.to_string()))?,
            encoding: encoding.native(),
        })
    }
    fn poll(
        &mut self,
        py: Python<'_>,
        ports: Bound<'_, PyAny>,
    ) -> PyResult<crate::topology::Report> {
        if self.value.closed() {
            return Err(PyValueError::new_err("discovery poller is closed"));
        }
        let calls = Calls::new(py);
        let result = self.value.scan(|direction| {
            let values = calls.convert(ports.call1((direction,)))?;
            let mut endpoints = Vec::new();
            for value in calls.convert(values.try_iter())? {
                let port = calls.convert(value)?;
                let backend: crate::packets::Backend = calls.convert(
                    port.getattr("backend")
                        .and_then(|v| v.extract().map_err(Into::into)),
                )?;
                let id: u64 =
                    calls.convert(port.getattr("backend_id").and_then(|v| v.extract()))?;
                let name: String = calls.convert(port.getattr("name").and_then(|v| v.extract()))?;
                endpoints.push(middy::topology::Endpoint::new(
                    format!("{:?}", backend.native()),
                    self.encoding,
                    direction.into(),
                    id,
                    name,
                )?);
            }
            Ok(endpoints)
        });
        if let Some(error) = calls.failure.borrow_mut().take() {
            if !expected(py, &error) {
                return Err(error);
            }
        }
        let value = match result {
            Ok(report) => report,
            Err(error) => self.value.fail(&error.to_string()),
        };
        Ok(crate::topology::Report { value })
    }
    fn snapshot(&self) -> crate::topology::Report {
        crate::topology::Report {
            value: self.value.snapshot(),
        }
    }
    #[getter]
    fn closed(&self) -> bool {
        self.value.closed()
    }
    fn close(&mut self) {
        self.value.close();
    }
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_monitor(
    py: Python<'_>,
    mut monitor: PyRefMut<'_, crate::inspection::Monitor>,
    receiver: Bound<'_, PyAny>,
    callback: Bound<'_, PyAny>,
    duration: Bound<'_, PyAny>,
    cancel: Bound<'_, PyAny>,
    now: Bound<'_, PyAny>,
    metrics: bool,
) -> PyResult<crate::inspection::MonitorReport> {
    let duration = if duration.is_none() {
        None
    } else {
        Some(Duration::from_nanos(crate::units::duration(&duration)?))
    };
    let token = cancel
        .extract::<PyRef<'_, crate::playback::Cancellation>>()?
        .value
        .clone();
    let calls = Calls::new(py);
    let mut receiver = Input {
        calls: &calls,
        object: receiver,
    };
    let mut clock = Clock {
        calls: &calls,
        now,
        cancel,
        last: 0,
    };
    let result = middy::inspection::run_with(
        &mut monitor.value,
        &mut receiver,
        |entry| {
            if !callback.is_none() {
                calls.convert(callback.call1((crate::inspection::MonitorEntry {
                    value: entry.clone(),
                },)))?;
            }
            Ok(())
        },
        &mut clock,
        duration,
        &token,
        metrics,
    );
    calls
        .finish(result, true)
        .map(|value| crate::inspection::MonitorReport { value })
}
