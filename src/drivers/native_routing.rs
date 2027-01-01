//! Temporary native admission for an already open, decoded MIDI 1 input.
//! The caller keeps its connection and decoder. Competing reads, recording
//! and close hand the unread tail back to the ordinary Python queue.
use super::{Calls, Input, Output};
use crate::input::{AllInputConnection, InputConnection};
use crate::output::{OutputConnection, OutputState};
use middy::drivers::{Receiver, RoutedBytes, RoutingInbox, RoutingRead, Sender, RECEIVE_OVERFLOW};
use middy::events::{self, InputItem, Payload};
use middy::messages::Message;
use middy::routing::{Delivery, Report, Router};
use middy::{midi, transport};
use pyo3::prelude::*;
use std::collections::{BTreeMap, HashSet};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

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
        if !source.callback().start_routing(Arc::clone(&inbox)) {
            return Ok(None);
        }
        Ok(Some(Self { source, inbox }))
    }

    #[getter]
    fn failure(&self, py: Python<'_>) -> Option<PyErr> {
        self.inbox.queue.map_failure(|error| error.clone_ref(py))
    }

    fn finish(&self, py: Python<'_>) -> PyResult<(Vec<Py<PyAny>>, u64, Option<PyErr>)> {
        self.source.callback().end_routing();
        let (pending, lost, failure) = self.inbox.queue.finish();
        let items = pending
            .into_iter()
            .map(|item| crate::live::item(py, item))
            .collect::<PyResult<_>>()?;
        Ok((items, lost, failure))
    }
}

pub(crate) struct Inbox {
    decoder: Arc<Mutex<events::PacketDecoder>>,
    port: Option<Arc<events::PortInfo>>,
    channels: Option<HashSet<Option<u8>>>,
    queue: RoutingInbox<PyErr>,
}

fn overflow() -> PyErr {
    crate::errors::ResourceError::new_err(RECEIVE_OVERFLOW)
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
            Err(error) => self.queue.fail(crate::files::os_error(error)),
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
struct Failure(Arc<Mutex<Option<PyErr>>>);
impl Failure {
    fn remember(&self, calls: &Calls<'_>) {
        if let Some(error) = calls.failure.take() {
            self.0.lock().unwrap().replace(error);
        }
    }
}

struct LiveInput {
    session: Py<RoutingInput>,
    object: Py<PyAny>,
    failure: Failure,
    signals: mpsc::Receiver<midi::Error>,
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
        for index in 0..limit {
            let first = index == 0;
            let wait = if first { timeout } else { Duration::ZERO };
            match queue.next(wait, !first) {
                RoutingRead::Item(item) => {
                    if !visit(item)? {
                        break;
                    }
                }
                RoutingRead::Finished if first => {
                    return self.attached(|input| input.receive_routed(timeout, limit, visit));
                }
                RoutingRead::Empty | RoutingRead::Failed | RoutingRead::Finished => break,
            }
        }
        Ok(())
    }
}

struct LiveOutput {
    object: Py<PyAny>,
    connection: Option<(Py<OutputConnection>, Py<OutputState>)>,
    failure: Failure,
    limit: usize,
    bytes: usize,
    channel: Option<u8>,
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
}
impl Sender for LiveOutput {
    fn routing_limit(&self) -> usize {
        self.limit
    }
    fn send_routed(&mut self, deliveries: &[Delivery]) -> Result<(), (usize, midi::Error)> {
        if let Some((connection, state)) = &self.connection {
            let packets = RoutedBytes::prepare(deliveries, self.channel, self.limit, self.bytes);
            if let Some(result) =
                packets.and_then(|packets| connection.get().route(state.get(), &packets))
            {
                return result.map_err(|(completed, error)| {
                    Python::attach(|py| {
                        if let Some(cause) = super::routing_failure(py, &error) {
                            return (completed, cause);
                        }
                        let calls = Calls::new(py);
                        // Simultaneous playback exposes the driver cause after
                        // applying the accepted prefix of a compound send.
                        let error = if deliveries.len() > 1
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
                });
            }
        }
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
    duration: Option<Duration>,
    cancel: Option<&events::Cancellation>,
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
        bindings.insert(
            name.clone(),
            LiveOutput {
                connection: LiveOutput::connected(object)?,
                object: object.clone().unbind(),
                limit: output.routing_limit(),
                bytes: object
                    .getattr("sequence_byte_limit")?
                    .extract()
                    .unwrap_or(usize::MAX),
                channel: object.getattr("channel")?.extract()?,
                failure: failure.clone(),
            },
        );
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
        session,
        object: receiver.object.clone().unbind(),
        failure: failure.clone(),
        signals,
    };
    // Keep signal handling on the calling thread. Waiting to reacquire the
    // GIL here must not stall MIDI dispatch when another Python thread is busy.
    let result = py.detach(|| {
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
    });
    receiver
        .object
        .call_method1("_end_routing", (&input.session,))?;
    if let Some(error) = failure.0.lock().unwrap().take() {
        return Err(error);
    }
    result?
        .map(Some)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use middy::messages::PrimitiveMessage;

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
