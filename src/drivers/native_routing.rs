//! Temporary native admission for an already open, decoded MIDI 1 input.
//! The caller keeps its connection and decoder. Competing reads, recording
//! and close hand the unread tail back to the ordinary Python queue.
use super::{Calls, Input, Output};
use crate::input::{AllInputConnection, InputConnection};
#[cfg(any(target_os = "macos", feature = "inline-forward"))]
use crate::output::InlineFailure;
use crate::output::{OutputConnection, OutputState};
use middy::drivers::{Receiver, RoutedBytes, RoutingInbox, RoutingRead, Sender, RECEIVE_OVERFLOW};
use middy::events::{self, InputItem, Payload};
use middy::messages::Message;
use middy::routing::{Delivery, Dispatch, Report, Router};
use middy::{midi, transport};
use pyo3::prelude::*;
use std::collections::{BTreeMap, HashSet};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
mod trace {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static INPUT: AtomicUsize = AtomicUsize::new(0);
    static OUTPUT: AtomicUsize = AtomicUsize::new(0);

    pub(super) fn input() {
        if middy::routing_trace::tracing() {
            INPUT.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn output() {
        if middy::routing_trace::tracing() {
            OUTPUT.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn counts() -> (usize, usize) {
        (
            INPUT.load(Ordering::Acquire),
            OUTPUT.load(Ordering::Acquire),
        )
    }
}

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
pub(crate) use trace::counts as fallback_counts;

enum Source {
    Single(Py<InputConnection>),
    Following(Py<AllInputConnection>),
}
impl Source {
    fn callback(&self) -> &crate::callback::Callback {
        match self {
            Self::Single(c) => c.get().resource.callback.as_deref(),
            Self::Following(c) => c.get().resource.callback.as_deref(),
        }
        .expect("input callback")
    }
}

#[pyclass(frozen, module = "middy._native")]
pub(crate) struct RoutingInput {
    source: Source,
    inbox: Arc<Inbox>,
}

#[pymethods]
impl RoutingInput {
    #[staticmethod]
    #[pyo3(signature=(native,decoder,port,channels,limit,byte_limit,pending))]
    fn start(
        native: &Bound<'_, PyAny>,
        decoder: &crate::live::PacketDecoder,
        port: Option<&crate::ports::PortInfo>,
        channels: Option<HashSet<Option<u8>>>,
        limit: usize,
        byte_limit: usize,
        pending: Vec<Bound<'_, PyAny>>,
    ) -> PyResult<Option<Self>> {
        let source = if let Ok(single) = native.extract::<Py<InputConnection>>() {
            Source::Single(single)
        } else {
            Source::Following(native.extract()?)
        };
        let queue = RoutingInbox::new(limit, byte_limit);
        let mut items = Vec::with_capacity(pending.len());
        for value in pending {
            // Loss diagnostics have already been counted by Python. Leave a
            // diagnostic boundary in the original queue for the normal driver.
            if value.is_instance_of::<crate::live::StreamDiagnostic>() {
                return Ok(None);
            }
            items.push(InputItem::Message(Box::new(
                crate::event_values::extract_with_profiles(&value)?,
            )));
        }
        queue.push(items, overflow);
        if queue.unavailable() {
            return Ok(None);
        }
        let inbox = Arc::new(Inbox {
            decoder: Arc::clone(&decoder.value),
            port: port.map(|p| p.value.clone()),
            channels,
            queue,
        });
        let following = matches!(&source, Source::Following(_));
        if !source
            .callback()
            .start_routing(Arc::clone(&inbox), following)
        {
            return Ok(None);
        }
        Ok(Some(Self { source, inbox }))
    }

    #[getter]
    fn failure(&self, py: Python<'_>) -> Option<PyErr> {
        let queue = &self.inbox.queue;
        if !queue.unavailable() {
            return None;
        }
        py.detach(|| queue.map_failure(Arc::clone))
            .map(|error| error.clone_ref(py))
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[getter]
    fn _inline_active(&self, py: Python<'_>) -> bool {
        py.detach(|| self.inbox.queue.inline().active())
    }

    fn finish(&self, py: Python<'_>) -> PyResult<(Vec<Py<PyAny>>, u64, Option<PyErr>)> {
        // An inline send can wait for a destination callback that needs Python.
        let (pending, lost, failure) = py.detach(|| {
            self.source.callback().end_routing();
            self.inbox.queue.finish()
        });
        let items = pending
            .into_iter()
            .map(|item| crate::live::item(py, item))
            .collect::<PyResult<_>>()?;
        Ok((items, lost, failure.map(|error| error.clone_ref(py))))
    }
}

pub(crate) struct Inbox {
    decoder: Arc<Mutex<events::PacketDecoder>>,
    port: Option<Arc<events::PortInfo>>,
    channels: Option<HashSet<Option<u8>>>,
    queue: RoutingInbox<Arc<PyErr>>,
}

fn overflow() -> Arc<PyErr> {
    Arc::new(crate::errors::ResourceError::new_err(RECEIVE_OVERFLOW))
}

impl Inbox {
    pub(crate) fn packet(&self, packet: transport::ReceivedPacket, clock: &events::Clock) {
        let result = self.decoder.lock().unwrap().feed_parts(
            &packet.packet,
            clock,
            packet.timestamp_ns,
            Some(packet.sequence),
        );
        match result {
            Ok(items) => {
                #[cfg(all(feature = "routing-trace", target_os = "macos"))]
                middy::routing_trace::decoded(
                    items
                        .iter()
                        .filter(|item| matches!(item, InputItem::Message(_)))
                        .count(),
                );
                self.decoded(items.into_iter());
            }
            Err(error) => self.queue.fail(Arc::new(crate::files::os_error(error))),
        }
    }
    pub(crate) fn decoded(&self, items: impl Iterator<Item = InputItem>) {
        let selected = items.filter_map(|mut item| {
            if let InputItem::Message(payload) = &mut item {
                if let Payload::Message(m) = payload.as_mut() {
                    if self
                        .channels
                        .as_ref()
                        .is_some_and(|c| !c.contains(&m.channel()))
                    {
                        return None;
                    }
                    if let Some(port) = &self.port {
                        *m = m
                            .clone()
                            .with_port(Arc::clone(port))
                            .expect("validated input port");
                    }
                }
            }
            Some(item)
        });
        self.queue.push(selected, overflow);
    }
}

// Keep the original Python exception for propagation after the Rust driver
// has accounted for any confirmed prefix and uncertain delivery.
#[derive(Clone, Default)]
struct Failure(Arc<Mutex<Option<RoutingError>>>);

enum RoutingError {
    Python(PyErr),
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    Inline(InlineFailure),
}

impl RoutingError {
    fn into_python(self, _py: Python<'_>) -> PyErr {
        match self {
            Self::Python(error) => error,
            #[cfg(any(target_os = "macos", feature = "inline-forward"))]
            Self::Inline(failure) => {
                let (error, completed) = match failure {
                    InlineFailure::Send(error, completed) => {
                        (crate::errors::midi_error(&error), completed)
                    }
                    InlineFailure::Track(error, completed) => {
                        (crate::files::os_error(error), completed)
                    }
                    InlineFailure::Panic(error) => (error, 0),
                };
                let report = events::PlaybackReport {
                    sent_events: completed as u64,
                    ..Default::default()
                };
                crate::playback::playback_result(_py, Err(error), report)
                    .err()
                    .expect("failed send")
            }
        }
    }
}

impl Failure {
    fn remember(&self, calls: &Calls<'_>) {
        if let Some(error) = calls.failure.take() {
            let previous = calls
                .py
                .detach(|| self.0.lock().unwrap().replace(RoutingError::Python(error)));
            drop(previous);
        }
    }
}

struct LiveInput {
    on_caller: bool,
    session: Py<RoutingInput>,
    object: Py<PyAny>,
    failure: Failure,
    signals: mpsc::Receiver<midi::Error>,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    inline: bool,
}
impl LiveInput {
    fn attached<T>(
        &self,
        op: impl FnOnce(&mut Input<'_, '_>) -> midi::Result<T>,
    ) -> midi::Result<T> {
        Python::attach(|py| {
            let calls = Calls::new(py);
            let result = op(&mut Input {
                calls: &calls,
                object: self.object.bind(py).clone(),
            });
            self.failure.remember(&calls);
            result
        })
    }
}

impl Receiver for LiveInput {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    fn inline_inbox(&self) -> Option<&middy::drivers::InlineInbox> {
        if !self.inline {
            return None;
        }
        let session = self.session.get();
        let Source::Single(connection) = &session.source else {
            return None;
        };
        let inbox = session.inbox.queue.inline();
        let resource = &connection.get().resource;
        resource
            .native
            .try_with_available(&resource.client, |connection| {
                connection.enable_inline_relay(inbox)
            })
            .filter(|enabled| *enabled)
            .map(|_| inbox)
    }

    fn follows_ports(&self) -> bool {
        matches!(&self.session.get().source, Source::Following(_))
    }

    fn supports_routing_batches(&self) -> bool {
        true
    }
    fn check_monitor(&self) -> midi::Result<()> {
        if let Ok(error) = self.signals.try_recv() {
            return Err(error);
        }
        let session = self.session.get();
        let closed = match &session.source {
            Source::Single(c) => c.get().closed(),
            Source::Following(c) => c.get().closed(),
        };
        if closed || session.inbox.queue.unavailable() {
            #[cfg(all(feature = "routing-trace", target_os = "macos"))]
            trace::input();
            return self.attached(|input| input.check_monitor());
        }
        Ok(())
    }
    fn dropped_packets(&self) -> midi::Result<u64> {
        Ok(match &self.session.get().source {
            Source::Single(c) => c.get().dropped_packets(),
            Source::Following(c) => c.get().dropped_packets(),
        })
    }
    fn receive(&mut self, timeout: Duration) -> midi::Result<Option<InputItem>> {
        let mut item = None;
        self.receive_routed(timeout, 1, &mut |next| {
            item = Some(next);
            Ok(false)
        })?;
        Ok(item)
    }

    fn receive_routed(
        &mut self,
        timeout: Duration,
        limit: usize,
        visit: &mut dyn FnMut(InputItem) -> midi::Result<bool>,
    ) -> midi::Result<()> {
        let queue = &self.session.get().inbox.queue;
        if self.on_caller {
            self.attached(|input| input.calls.check())?;
        }
        for index in 0..limit {
            let first = index == 0;
            let wait = if first { timeout } else { Duration::ZERO };
            let next = if self.on_caller && !wait.is_zero() {
                match queue.next(Duration::ZERO, false) {
                    RoutingRead::Empty => {
                        Python::attach(|py| py.detach(|| queue.next(wait, false)))
                    }
                    item => item,
                }
            } else {
                queue.next(wait, !first)
            };
            match next {
                RoutingRead::Item(item) => {
                    if !visit(item)? {
                        break;
                    }
                }
                RoutingRead::Finished if first => {
                    #[cfg(all(feature = "routing-trace", target_os = "macos"))]
                    trace::input();
                    return self.attached(|input| input.receive_routed(timeout, limit, visit));
                }
                RoutingRead::Empty | RoutingRead::Failed | RoutingRead::Finished => break,
            }
        }
        Ok(())
    }
}

struct LiveOutput {
    on_caller: bool,
    object: Py<PyAny>,
    connection: Option<(Py<OutputConnection>, Py<OutputState>)>,
    failure: Failure,
    limit: usize,
    bytes: usize,
    channel: Option<u8>,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    inline: Option<middy::routing::InlineSend>,
}
impl LiveOutput {
    fn connected(
        object: &Bound<'_, PyAny>,
    ) -> PyResult<Option<(Py<OutputConnection>, Py<OutputState>)>> {
        let state = object.getattr("_output")?;
        let native = state.getattr("_native")?;
        let tracker = state.getattr("send_lock")?;
        if !native.is_exact_instance_of::<OutputConnection>() {
            return Ok(None);
        }
        Ok(Some((native.extract()?, tracker.extract()?)))
    }

    fn send_error(&self, count: usize, completed: usize, error: PyErr) -> (usize, midi::Error) {
        Python::attach(|py| {
            if let Some(cause) = super::routing_failure(py, &error) {
                return (completed, cause);
            }
            let calls = Calls::new(py);
            // Expose the driver cause after accounting for a compound send's prefix.
            let error = if count > 1
                && error
                    .value(py)
                    .hasattr("completed_messages")
                    .unwrap_or(false)
            {
                error.cause(py).unwrap_or(error)
            } else {
                error
            };
            let report = events::PlaybackReport {
                sent_events: completed as u64,
                ..Default::default()
            };
            let err = calls
                .convert(crate::playback::playback_result(py, Err(error), report))
                .err()
                .expect("failed send");
            self.failure.remember(&calls);
            (completed, err)
        })
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    fn prepare_inline(&mut self, py: Python<'_>) {
        let Some((connection, state)) = &self.connection else {
            return;
        };
        if !connection.get().supports_inline_relay() {
            return;
        }
        let (connection, state) = (connection.clone_ref(py), state.clone_ref(py));
        let (channel, limit, bytes) = (self.channel, self.limit, self.bytes);
        let failure = self.failure.clone();
        self.inline = Some(Box::new(move |delivery| {
            let packets =
                RoutedBytes::prepare(std::slice::from_ref(delivery), channel, limit, bytes)?;
            let mut slot = failure.0.try_lock().ok()?;
            Some(
                connection
                    .get()
                    .route_inline(state.get(), &packets)?
                    .map_err(|error| {
                        let message = match &error {
                            InlineFailure::Send(error, _) => error.to_string(),
                            InlineFailure::Track(error, _) => error.to_string(),
                            InlineFailure::Panic(_) => "native MIDI send panicked".into(),
                        };
                        slot.replace(RoutingError::Inline(error));
                        std::io::Error::other(message).into()
                    }),
            )
        }));
    }
}
impl Sender for LiveOutput {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    fn inline_send(&mut self) -> Option<middy::routing::InlineSend> {
        self.inline.take()
    }

    fn routing_channel(&self) -> Option<u8> {
        self.channel
    }

    fn routing_identity(&self) -> Option<usize> {
        Some(self.object.as_ptr() as usize)
    }

    fn routing_limit(&self) -> usize {
        self.limit
    }

    fn send_routed_stamped(
        &mut self,
        deliveries: &[Delivery],
        dispatch: Dispatch<'_>,
    ) -> Result<bool, (usize, midi::Error)> {
        if let Some((connection, state)) = &self.connection {
            let route = |py: Option<Python<'_>>| {
                connection.get().route_group(
                    py,
                    state.get(),
                    deliveries,
                    self.channel,
                    self.bytes,
                    dispatch,
                )
            };
            let result = if self.on_caller {
                Python::attach(|py| route(Some(py)))
            } else {
                route(None)
            };
            if let Some(result) = result {
                return result.map_err(|(completed, error)| {
                    self.send_error(deliveries.len(), completed, error)
                });
            }
            return self.send_routed(deliveries).map(|()| true);
        }
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        trace::output();
        Python::attach(|py| {
            let calls = Calls::new(py);
            let object = self.object.bind(py);
            let result = Output {
                calls: &calls,
                object: object.clone(),
            }
            .send_routed_stamped(deliveries, dispatch);
            if result.is_ok() {
                self.connection = Self::connected(object).ok().flatten();
            }
            self.failure.remember(&calls);
            result
        })
    }

    fn send_routed(&mut self, deliveries: &[Delivery]) -> Result<(), (usize, midi::Error)> {
        if let Some((connection, state)) = &self.connection {
            let packets = RoutedBytes::prepare(deliveries, self.channel, self.limit, self.bytes);
            if let Some(result) = packets.and_then(|packets| {
                if self.on_caller {
                    Python::attach(|py| connection.get().route(Some(py), state.get(), &packets))
                } else {
                    connection.get().route(None, state.get(), &packets)
                }
            }) {
                return result.map_err(|(completed, error)| {
                    self.send_error(deliveries.len(), completed, error)
                });
            }
        }
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        trace::output();
        Python::attach(|py| {
            let calls = Calls::new(py);
            let object = self.object.bind(py);
            let result = Output {
                calls: &calls,
                object: object.clone(),
            }
            .send_routed(deliveries);
            if result.is_ok() && self.connection.is_none() {
                self.connection = Self::connected(object).ok().flatten();
            }
            self.failure.remember(&calls);
            result
        })
    }
    fn send(&mut self, message: Payload) -> midi::Result<()> {
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        trace::output();
        Python::attach(|py| {
            let calls = Calls::new(py);
            let result = Output {
                calls: &calls,
                object: self.object.bind(py).clone(),
            }
            .send(message);
            self.failure.remember(&calls);
            result
        })
    }
}

pub(super) fn run(
    py: Python<'_>,
    router: &mut Router,
    receiver: &Input<'_, '_>,
    outputs: &BTreeMap<String, Output<'_, '_>>,
    (duration, cancel): (Option<Duration>, Option<&events::Cancellation>),
    transform: Option<(&Bound<'_, PyAny>, bool)>,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))] inline: bool,
) -> PyResult<Option<Report>> {
    if duration == Some(Duration::ZERO)
        || cancel.is_some_and(|c| c.cancelled())
        || router.snapshot().stopped
    {
        return Ok(None);
    }
    let clients = py.import("middy._clients")?;
    if !receiver.object.get_type().is(clients.getattr("Input")?) {
        return Ok(None);
    }
    let failure = Failure::default();
    let mut bindings = BTreeMap::new();
    for (name, output) in outputs {
        let object = &output.object;
        if !object.get_type().is(clients.getattr("Output")?)
            || object.getattr("subprocess")?.is_truthy()?
            || object
                .getattr("encoding")?
                .extract::<crate::packets::Encoding>()?
                != crate::packets::Encoding::Midi1Bytes
        {
            return Ok(None);
        }
        let output = LiveOutput {
            on_caller: transform.is_some(),
            connection: LiveOutput::connected(object)?,
            object: object.clone().unbind(),
            limit: output.routing_limit(),
            bytes: object
                .getattr("sequence_byte_limit")?
                .extract()
                .unwrap_or(usize::MAX),
            channel: object.getattr("channel")?.extract()?,
            failure: failure.clone(),
            #[cfg(any(target_os = "macos", feature = "inline-forward"))]
            inline: None,
        };
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        let output = {
            let mut output = output;
            if inline && transform.is_none() {
                output.prepare_inline(py);
            }
            output
        };
        bindings.insert(name.clone(), output);
    }
    crate::callback::check_blocking_thread()?;
    let Some(session) = receiver
        .object
        .call_method0("_start_routing")?
        .extract::<Option<Py<RoutingInput>>>()?
    else {
        return Ok(None);
    };
    let (interrupt, signals) = mpsc::channel();
    let mut input = LiveInput {
        on_caller: transform.is_some(),
        session,
        object: receiver.object.clone().unbind(),
        failure: failure.clone(),
        signals,
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        inline,
    };
    // Keep the interpreter while draining queued input. Detaching for
    // every callback can lose a full interpreter time slice on each key.
    let mut callback_error = None;
    let result = if let Some((callback, pair_notes)) = transform {
        let calls = Calls::new(py);
        let result = middy::routing::run_transformed(
            router,
            &mut input,
            &mut bindings,
            duration,
            cancel,
            pair_notes,
            &mut |message| calls.convert(super::transform_message(callback, message)),
        );
        callback_error = calls.failure.take();
        Ok(result)
    } else {
        py.detach(|| {
            // Plain forwarding can dispatch on a worker even while the caller
            // waits for the interpreter to check signals.
            std::thread::scope(|scope| {
                let (done, wait) = mpsc::channel::<()>();
                let worker = std::thread::Builder::new()
                    .name("middy-routing".into())
                    .spawn_scoped(scope, || {
                        let _completion = done;
                        middy::routing::run(router, &mut input, &mut bindings, duration, cancel)
                    })
                    .map_err(crate::files::os_error)?;
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    wait.recv_timeout(Duration::from_millis(50))
                {
                    let check = Python::attach(|py| {
                        let calls = Calls::new(py);
                        let result = calls.check();
                        failure.remember(&calls);
                        result
                    });
                    if let Err(error) = check {
                        let _ = interrupt.send(error);
                        break;
                    }
                }
                worker.join().map_err(|_| {
                    crate::errors::NativePanicError::new_err("native MIDI routing panicked")
                })
            })
        })
    };
    receiver
        .object
        .call_method1("_end_routing", (&input.session,))?;
    if let Some(error) = callback_error {
        return Err(error);
    }
    let error = failure.0.lock().unwrap().take();
    if let Some(error) = error {
        return Err(error.into_python(py));
    }
    result?
        .map(Some)
        .map_err(|e| crate::errors::midi_error(&e.cause))
}

#[cfg(test)]
mod tests {
    use super::*;
    use middy::messages::PrimitiveMessage;

    #[cfg(target_os = "macos")]
    #[test]
    fn finishing_routing_allows_a_waiting_destination_to_enter_python() {
        use pyo3::types::{PyDict, PyList};
        use std::thread;

        const TIMEOUT: Duration = Duration::from_secs(5);
        const NAME: &str = "routing-finish-python-destination";
        middy_coremidi_fixture::enable();
        Python::initialize();
        Python::attach(|py| {
            crate::lifecycle::initialize(py).unwrap();
            let options = PyDict::new(py);
            options.set_item("identity", NAME).unwrap();
            let input = py
                .get_type::<crate::input::Input>()
                .call((), Some(&options))
                .unwrap();
            let callback = PyList::empty(py).getattr("append").unwrap();
            let source = input
                .call_method1("create_virtual", (NAME, callback, NAME))
                .unwrap();
            let decoder = crate::live::PacketDecoder {
                value: Arc::new(Mutex::new(
                    events::PacketDecoder::new(NAME.into(), transport::Encoding::Midi1Bytes, 1024)
                        .unwrap(),
                )),
            };
            let routing = RoutingInput::start(&source, &decoder, None, None, 4, 1024, vec![])
                .unwrap()
                .unwrap();
            let native = source.extract::<Py<InputConnection>>().unwrap();
            let callback = Arc::clone(native.get().resource.callback.as_ref().unwrap());
            let (locked, holding_lock) = mpsc::channel();
            let (finishing, wait_for_finish) = mpsc::channel();
            let send = thread::spawn(move || {
                let mut entered = false;
                let mut destination = None;
                // Model the routing queue lock held during a synchronous send.
                let tick = Payload::from(middy::messages::TimingClock::new().unwrap());
                callback.deliver_ready(
                    std::iter::once(InputItem::Message(Box::new(tick))),
                    |inbox, items| {
                        inbox.queue.push(
                            items.inspect(|_| {
                                locked.send(()).unwrap();
                                wait_for_finish.recv_timeout(TIMEOUT).unwrap();
                                let (attached, done) = mpsc::channel();
                                let callback = Arc::clone(&callback);
                                destination = Some(thread::spawn(move || {
                                    Python::attach(|py| {
                                        // Like GC traversal, this touches the callback state.
                                        assert!(callback.failure(py).is_none());
                                        let _ = attached.send(());
                                    })
                                }));
                                entered = done.recv_timeout(TIMEOUT).is_ok();
                            }),
                            overflow,
                        )
                    },
                    |_, _| unreachable!(),
                );
                destination.unwrap().join().unwrap();
                entered
            });
            py.detach(move || holding_lock.recv_timeout(TIMEOUT).unwrap());
            finishing.send(()).unwrap();
            let (pending, lost, failure) = routing.finish(py).unwrap();
            assert_eq!(pending.len(), 1);
            assert_eq!(lost, 0);
            assert!(failure.is_none());
            source.call_method0("close").unwrap();
            assert!(py.detach(move || send.join().unwrap()));
        });
    }

    #[test]
    fn packed_admission_obeys_both_limits_after_channel_filtering() {
        Python::initialize();
        let clock =
            events::Clock::new("source".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
        for (limit, byte_limit) in [(1, 100), (10, 5)] {
            let inbox = Inbox {
                decoder: Arc::new(Mutex::new(
                    events::PacketDecoder::new(
                        "keys".into(),
                        transport::Encoding::Midi1Bytes,
                        1024,
                    )
                    .unwrap(),
                )),
                port: None,
                channels: Some(HashSet::from([Some(2)])),
                queue: RoutingInbox::new(limit, byte_limit),
            };
            let items = inbox
                .decoder
                .lock()
                .unwrap()
                .feed_parts(
                    &transport::Packet::Bytes(vec![0x90, 60, 90, 0x91, 61, 90, 62, 90]),
                    &clock,
                    Some(0),
                    Some(0),
                )
                .unwrap();
            inbox.decoded(items.into_iter());
            let (mut items, _, failure) = inbox.queue.finish();
            assert_eq!(items.len(), 1);
            let Some(InputItem::Message(payload)) = items.pop_front() else {
                panic!("expected a note")
            };
            let Payload::Message(message) = payload.as_ref() else {
                panic!("expected MIDI 1")
            };
            assert_eq!(message.encode().unwrap(), [0x91, 61, 90]);
            Python::attach(|py| {
                assert!(failure
                    .unwrap()
                    .is_instance_of::<crate::errors::ResourceError>(py))
            });
        }
    }
}
