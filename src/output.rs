use crate::callback::check_blocking_thread;
use crate::errors::{midi_error, native_call, transport_error, StateError};
use crate::lifecycle::{self, Managed, Resource};
use crate::packets::{extract_packet, Backend, Encoding};
use crate::ports::Port;
use crate::state::Client;
use middy::midi;
use middy::{drivers::RoutedBytes, transport};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyTuple};
use pyo3::{PyTraverseError, PyVisit};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// Binding to the same confirmed-output tracker used by Rust's Output.
#[pyclass(frozen, module = "middy._native")]
pub(crate) struct OutputState {
    value: Mutex<middy::midi::OutputState>,
    sending: AtomicBool,
    retired: AtomicBool,
}
impl OutputState {
    pub(crate) fn tracked(&self) -> MutexGuard<'_, middy::midi::OutputState> {
        self.value.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn begin(&self) -> Option<Sending<'_>> {
        self.try_begin().then(|| Sending(self))
    }
}

struct Sending<'a>(&'a OutputState);
impl Drop for Sending<'_> {
    fn drop(&mut self) {
        self.0.release();
    }
}
#[pymethods]
impl OutputState {
    #[new]
    fn new() -> Self {
        Self {
            value: Default::default(),
            sending: AtomicBool::new(false),
            retired: AtomicBool::new(false),
        }
    }
    fn try_begin(&self) -> bool {
        !self.sending.swap(true, Ordering::Acquire)
    }
    fn release(&self) {
        self.sending.store(false, Ordering::Release);
    }
    fn retire(&self, py: Python<'_>) {
        self.retired.store(true, Ordering::Release);
        // A detached send updates the tracker before close computes cleanup.
        if self.value.try_lock().is_err() {
            py.detach(|| drop(self.tracked()));
        }
    }
    fn feed(&self, packet: &[u8]) -> PyResult<()> {
        self.tracked().feed(packet).map_err(crate::files::os_error)
    }
    fn check_packets(&self, packets: Vec<Bound<'_, pyo3::types::PyBytes>>) -> PyResult<()> {
        self.tracked()
            .check_packets(packets.iter().map(|p| p.as_bytes()))
            .map_err(crate::files::os_error)
    }
    fn check_ump(&self, packet: PyRef<'_, crate::packets::UmpWords>) -> PyResult<()> {
        self.tracked()
            .check_ump(&packet.words)
            .map_err(crate::files::os_error)
    }
    fn feed_ump(&self, packet: PyRef<'_, crate::packets::UmpWords>) -> PyResult<()> {
        self.tracked()
            .feed_ump(&packet.words)
            .map_err(crate::files::os_error)
    }
    fn cleanup(&self, py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
        std::mem::take(&mut *self.tracked())
            .cleanup()
            .map(|packet| crate::testing::packet_object(py, packet))
            .collect()
    }
}

#[pyclass(frozen, module = "middy._native")]
pub struct Output {
    subprocess: Option<transport::subprocess::SubprocessOptions>,
    state: Arc<Client<transport::Output>>,
    identity: String,
    diagnostics: transport::WorkerDiagnostics,
    snapshot: AtomicU64,
    encoding: Encoding,
}
#[pymethods]
impl Output {
    #[new]
    #[pyo3(signature = (*, identity, encoding=Encoding::Midi1Bytes, backend=None, worker_program=None, worker_args=None, worker_timeout=5.0))]
    fn new(
        py: Python<'_>,
        identity: String,
        encoding: Encoding,
        backend: Option<Backend>,
        worker_program: Option<std::path::PathBuf>,
        worker_args: Option<Vec<std::ffi::OsString>>,
        worker_timeout: f64,
    ) -> PyResult<Self> {
        check_blocking_thread()?;
        lifecycle::initialize(py)?;
        let subprocess = worker_program
            .map(|program| -> PyResult<_> {
                Ok(transport::subprocess::SubprocessOptions {
                    program,
                    args: worker_args.unwrap_or_default(),
                    timeout: std::time::Duration::try_from_secs_f64(worker_timeout).map_err(
                        |_| PyValueError::new_err("worker timeout must be finite and nonnegative"),
                    )?,
                })
            })
            .transpose()?;
        let native = py
            .detach(|| {
                native_call("create output", || {
                    let options = transport::OutputOptions {
                        encoding: encoding.native(),
                        backend: backend.map(Backend::native),
                    };
                    if let Some(subprocess) = &subprocess {
                        transport::Output::new_subprocess(options, subprocess.clone())
                    } else {
                        transport::Output::new(options)
                    }
                })
            })?
            .map_err(|e| transport_error(e, "init"))?;
        let diagnostics = native.worker_diagnostics();
        Ok(Self {
            subprocess,
            diagnostics,
            state: Arc::new(Client::new(native)),
            identity,
            snapshot: AtomicU64::new(0),
            encoding,
        })
    }
    #[getter]
    fn worker_failure(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.diagnostics.failure().map(|e| {
            transport_error(e, &self.diagnostics.operation())
                .into_value(py)
                .into_any()
        })
    }
    fn ports(&self, py: Python<'_>) -> PyResult<Vec<Port>> {
        py.detach(|| {
            self.state.with_available(|native| {
                let ports = native.ports().map_err(|e| transport_error(e, "ports"))?;
                let snapshot = self.snapshot.fetch_add(1, Ordering::Relaxed) + 1;
                Ok(ports
                    .into_iter()
                    .enumerate()
                    .map(|(index, native)| {
                        Port::new(native, &self.identity, snapshot, index, false)
                    })
                    .collect())
            })
        })
    }
    fn connect(slf: Py<Self>, py: Python<'_>, port: &Port) -> PyResult<Py<OutputConnection>> {
        let port = port.native.clone();
        OutputConnection::open(py, slf, false, false, move |native| match port {
            Some(port) => native
                .connect(&port)
                .map(SenderPort::Single)
                .map_err(middy::midi::Error::Connect),
            None => Err(middy::midi::Error::Connect(transport::Error::Invalid(
                "port is not a native snapshot from this client".into(),
            ))),
        })
    }
    #[pyo3(signature=(patterns, *, reconnect_window=None))]
    fn connect_matching(
        slf: Py<Self>,
        py: Python<'_>,
        patterns: Option<Vec<String>>,
        reconnect_window: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<OutputConnection>> {
        let reconnect_window = reconnect_window.map(crate::units::duration).transpose()?;
        let subprocess = slf.get().subprocess.clone();
        OutputConnection::open(py, slf, true, reconnect_window.is_some(), move |native| {
            let group = if let Some(window) = reconnect_window {
                midi::OutputGroup::recovering(
                    native,
                    patterns,
                    subprocess,
                    Duration::from_nanos(window),
                )
            } else {
                midi::OutputGroup::new(native, patterns.unwrap_or_default(), subprocess)
            }?;
            Ok(SenderPort::Group(Box::new(group)))
        })
    }
    fn create_virtual(
        slf: Py<Self>,
        py: Python<'_>,
        name: String,
    ) -> PyResult<Py<OutputConnection>> {
        OutputConnection::open(py, slf, false, false, move |native| {
            native
                .create_virtual(&name)
                .map(SenderPort::Single)
                .map_err(middy::midi::Error::Connect)
        })
    }
}
#[pyclass(frozen, weakref, module = "middy._native")]
pub struct OutputConnection {
    resource: Arc<Managed<transport::Output, Sender>>,
    client: Py<Output>,
    diagnostics: Option<transport::WorkerDiagnostics>,
    encoding: Encoding,
    failure: std::sync::Mutex<Option<Arc<middy::midi::Error>>>,
    group_failure: OnceLock<Arc<OnceLock<Arc<midi::Error>>>>,
    recovery: Option<RecoverySnapshot>,
}

type RecoverySnapshot = Arc<Mutex<midi::RecoveryReport>>;

pub(crate) struct Sender {
    port: SenderPort,
    mpe: Option<middy::mpe::PlaybackState>,
    recovery: Option<RecoverySnapshot>,
}

enum SenderPort {
    Single(transport::OutputConnection),
    Group(Box<middy::midi::OutputGroup>),
    Test(middy::testing::PacketOutput),
}
#[cfg(any(target_os = "macos", feature = "inline-forward"))]
pub(crate) enum InlineFailure {
    Send(Arc<middy::midi::Error>, usize),
    Track(std::io::Error, usize),
    Panic(PyErr),
}

pub(crate) enum PreparedWire {
    Packet(transport::Packet),
    Batch(Vec<Vec<u8>>),
}
impl SenderPort {
    fn send_failure_is_terminal(&self) -> bool {
        match self {
            Self::Single(_) => true,
            Self::Group(group) => group.failure().is_some(),
            Self::Test(sink) => sink.snapshot().failure.is_some(),
        }
    }

    fn send(&mut self, packet: &transport::Packet) -> middy::midi::Result<()> {
        match self {
            Self::Single(c) => c.send(packet).map_err(middy::midi::Error::Send),
            Self::Group(c) => c.send(packet),
            Self::Test(sink) => sink.send(packet.clone()).map_err(middy::midi::Error::Send),
        }
    }
    fn send_byte_batch(&mut self, packets: &[Vec<u8>]) -> middy::midi::Result<()> {
        match self {
            Self::Single(c) => c.send_byte_batch(packets).map_err(middy::midi::Error::Send),
            Self::Group(c) => c.send_byte_batch(packets),
            Self::Test(sink) => sink
                .send_byte_batch(packets)
                .map_err(middy::midi::Error::Send),
        }
    }
    fn close(self, recovery: Option<&RecoverySnapshot>) -> middy::midi::Result<transport::Output> {
        match self {
            Self::Single(c) => c.close().map_err(middy::midi::Error::Transport),
            Self::Group(c) => {
                if let Some(recovery) = recovery {
                    let (closed, report) = c.close_with_report();
                    *recovery.lock().unwrap_or_else(|p| p.into_inner()) = report;
                    closed
                } else {
                    c.close()
                }
            }
            Self::Test(_) => unreachable!("test outputs have no native client"),
        }
    }
}
impl Sender {
    pub(crate) fn testing(sink: middy::testing::PacketOutput) -> Self {
        Self {
            port: SenderPort::Test(sink),
            mpe: None,
            recovery: None,
        }
    }

    pub(crate) fn test_sink(&mut self) -> &mut middy::testing::PacketOutput {
        let SenderPort::Test(sink) = &mut self.port else {
            unreachable!("only test outputs capture packets")
        };
        sink
    }

    pub(crate) fn send(&mut self, packet: &transport::Packet) -> middy::midi::Result<()> {
        self.port.send(packet)
    }

    pub(crate) fn send_mpe(
        &mut self,
        message: &middy::events::Payload,
        wire: &PreparedWire,
        start: Option<u8>,
        end: bool,
        encoding: transport::Encoding,
    ) -> middy::midi::Result<()> {
        if let Some(members) = start {
            if let SenderPort::Group(group) = &mut self.port {
                group.pin()?;
            }
            self.mpe = Some(middy::mpe::PlaybackState::new(members, encoding));
        }
        if let Some(state) = &mut self.mpe {
            state.attempt(message);
        }
        match wire {
            PreparedWire::Batch(packets) => self.port.send_byte_batch(packets)?,
            PreparedWire::Packet(packet) => self.send(packet)?,
        }
        if end {
            self.mpe = None;
            if let SenderPort::Group(group) = &mut self.port {
                group.unpin();
            }
        } else if let Some(state) = &mut self.mpe {
            state.confirm(message);
        }
        Ok(())
    }

    pub(crate) fn finish_mpe(
        &mut self,
        mut tracked: Option<&mut middy::midi::OutputState>,
    ) -> middy::midi::Result<()> {
        let result = self.mpe.take().map_or(Ok(()), |state| {
            let packets = state.cleanup()?;
            match &mut self.port {
                SenderPort::Group(group) => group.cleanup_pinned(&packets),
                port => {
                    let mut failure = None;
                    for packet in &packets {
                        let sent = (|| {
                            if let Some(state) = tracked.as_deref_mut() {
                                state.check_packet(packet)?;
                            }
                            port.send(packet)?;
                            if let Some(state) = tracked.as_deref_mut() {
                                state.feed_packet(packet)?;
                            }
                            Ok(())
                        })();
                        if let Err(error) = sent {
                            failure.get_or_insert(error);
                        }
                    }
                    failure.map_or(Ok(()), Err)
                }
            }
        });
        if let SenderPort::Group(group) = &mut self.port {
            group.unpin();
        }
        result
    }

    fn close(mut self) -> middy::midi::Result<transport::Output> {
        let result = self.finish_mpe(None);
        let closed = self.port.close(self.recovery.as_ref());
        result.and(closed)
    }
}
#[pyfunction]
pub(crate) fn silence_packets<'py>(
    py: Python<'py>,
    encoding: Encoding,
    channels: &Bound<'py, PyAny>,
    group: &Bound<'py, PyAny>,
) -> PyResult<Vec<Py<PyAny>>> {
    let group = crate::files::uint(group)?;
    let group = i64::try_from(group)
        .map_err(|_| pyo3::exceptions::PyValueError::new_err("group must be in 1..=16"))?;
    middy::midi::silence_packets(
        encoding.native(),
        group,
        || {
            Ok(channels.try_iter()?.map(|channel| {
                let channel = crate::files::uint(&channel?)?;
                i64::try_from(channel).map_err(|_| {
                    pyo3::exceptions::PyValueError::new_err("channel must be in 1..=16")
                })
            }))
        },
        |error| pyo3::exceptions::PyValueError::new_err(error.to_string()),
    )?
    .into_iter()
    .map(|packet| crate::testing::packet_object(py, packet))
    .collect()
}
#[pymethods]
impl OutputConnection {
    #[getter]
    fn recovery(&self, py: Python<'_>) -> PyResult<RecoveryReport> {
        let Some(snapshot) = &self.recovery else {
            return Ok(RecoveryReport::new());
        };
        let mut current = None;
        self.resource
            .native
            .cleanup(&self.resource.client, py, |native| {
                if let SenderPort::Group(group) = &native.port {
                    current = Some(group.recovery());
                }
            })?;
        Ok(RecoveryReport {
            value: current.unwrap_or_else(|| {
                snapshot
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .to_owned()
            }),
        })
    }

    #[getter]
    fn worker_failure(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        if let Some(error) = self.group_failure.get().and_then(|failure| failure.get()) {
            return Some(midi_error(error).into_value(py).into_any());
        }
        let failure = self
            .failure
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(error) = failure {
            return Some(midi_error(&error).into_value(py).into_any());
        }
        let diagnostics = self.diagnostics.as_ref()?;
        diagnostics.failure().map(|e| {
            transport_error(e, &diagnostics.operation())
                .into_value(py)
                .into_any()
        })
    }

    fn try_send_simultaneous(
        &self,
        py: Python<'_>,
        packets: Vec<Vec<u8>>,
        dispatch: &crate::playback::BatchDispatch,
    ) -> PyResult<bool> {
        let mut submitted = false;
        self.send_value(Some(py), &packets, false, |native, packets, _| {
            let SenderPort::Group(group) = &mut native.port else {
                return Ok(());
            };
            let mut last = None;
            let Some(result) = group.try_send_simultaneous(packets, &mut last) else {
                return Ok(());
            };
            submitted = true;
            if let Some(at) = last {
                dispatch.confirm_at(at);
            }
            result
        })?;
        Ok(submitted)
    }

    #[pyo3(signature = (packets, *, dispatch=None))]
    fn send_byte_batch(
        &self,
        py: Python<'_>,
        packets: Vec<Vec<u8>>,
        dispatch: Option<&crate::playback::BatchDispatch>,
    ) -> PyResult<()> {
        check_blocking_thread()?;
        let bounded = self.encoding.native() == transport::Encoding::Midi1Bytes
            && self.client.get().subprocess.is_none()
            // Bound the command preparation as well as the wait.
            && (1..=128).contains(&packets.len())
            && packets
                .iter()
                .all(|packet| (1..=3).contains(&packet.len()) && packet[0] != 0xf0);
        self.send_value(Some(py), &packets, bounded, |native, packets, token| {
            if let SenderPort::Single(port) = &native.port {
                let mut last_dispatch = None;
                let timing = dispatch.map(|_| &mut last_dispatch);
                let result = if let Some(py) = token.filter(|_| !port.uses_direct_send()) {
                    port.send_byte_batch_with_timing(
                        packets,
                        |reply| wait_for_worker_send(py, reply),
                        timing,
                    )
                } else {
                    let send = || {
                        port.send_byte_batch_with_timing(
                            packets,
                            transport::SendReply::recv,
                            timing,
                        )
                    };
                    match token {
                        Some(py) => py.detach(send),
                        None => send(),
                    }
                };
                if let (Some(dispatch), Some(at)) = (dispatch, last_dispatch) {
                    dispatch.confirm_at(at);
                }
                return result.map_err(middy::midi::Error::Send);
            }
            let mut send = || native.port.send_byte_batch(packets);
            match token {
                Some(py) => py.detach(send),
                None => send(),
            }
        })
    }

    /// Return None before dispatch when the general playback path is required.
    #[pyo3(signature = (message, channel, byte_limit, state))]
    fn try_send_immediate(
        &self,
        py: Python<'_>,
        message: &Bound<'_, PyAny>,
        channel: Option<u8>,
        byte_limit: &Bound<'_, pyo3::types::PyInt>,
        state: &OutputState,
    ) -> PyResult<Option<crate::playback::PlaybackReport>> {
        check_blocking_thread()?;
        if self.encoding.native() != transport::Encoding::Midi1Bytes
            || self.client.get().subprocess.is_some()
            // Avoid encoding a long SysEx twice when falling back.
            || message.is_instance_of::<crate::messages::SysEx>()
        {
            return Ok(None);
        }
        let Some(bytes) = crate::live::prepare_bytes(message, channel)? else {
            return Ok(None);
        };
        if bytes.len() > 3 {
            return Ok(None);
        }
        if byte_limit.lt(bytes.len())? {
            return Err(PyValueError::new_err(
                "untimed playback exceeds the sequence byte limit",
            ));
        }
        // As in scheduled playback, sample lateness before tracker and driver work.
        let deadline = std::time::Instant::now();
        let lateness = deadline.elapsed().as_nanos() as u64;
        state
            .tracked()
            .check_packets(std::iter::once(bytes.as_ref()))
            .map_err(crate::files::os_error)?;
        self.send_short(py, &bytes)?;
        state.feed(&bytes)?;
        crate::playback::output_immediate_report(
            py,
            lateness,
            Some(DeliveryOutcome::Sent),
            false,
            false,
            None,
        )
        .map(Some)
    }

    fn send(&self, py: Python<'_>, packet: &Bound<'_, PyAny>) -> PyResult<()> {
        check_blocking_thread()?;
        let short = self.encoding.native() == transport::Encoding::Midi1Bytes
            && self.client.get().subprocess.is_none();
        if short {
            if let Ok(bytes) = packet.cast::<PyBytes>() {
                let bytes = bytes.as_bytes();
                if (1..=3).contains(&bytes.len()) {
                    return self.send_short(py, bytes);
                }
            }
        }
        let packet = extract_packet(packet)?;
        transport::validate_packet(self.encoding.native(), &packet)
            .map_err(|e| transport_error(e, "send"))?;
        if short {
            if let transport::Packet::Bytes(bytes) = &packet {
                if bytes.len() <= 3 {
                    return self.send_short(py, bytes);
                }
            }
        }
        self.send_value(Some(py), &packet, false, |native, packet, _| {
            native.send(packet)
        })
    }

    #[pyo3(signature=(packet, *, cancel=None))]
    fn send_immediate(
        &self,
        py: Python<'_>,
        packet: &Bound<'_, PyAny>,
        cancel: Option<&crate::playback::Cancellation>,
    ) -> PyResult<Option<DeliveryOutcome>> {
        check_blocking_thread()?;
        let packet = extract_packet(packet)?;
        transport::validate_packet(self.encoding.native(), &packet)
            .map_err(|e| transport_error(e, "send"))?;
        let mut outcome = None;
        self.send_value(Some(py), &packet, true, |native, packet, token| {
            if cancel.is_some_and(|cancel| cancel.value.cancelled()) {
                return Ok(());
            }
            if let (Some(py), SenderPort::Group(group)) = (token, &mut native.port) {
                if let Some(result) = group
                    .try_send_immediate_with_wait(packet, |reply| wait_for_worker_send(py, reply))
                {
                    outcome = Some(result?.into());
                    return Ok(());
                }
            }
            let mut send = || match &mut native.port {
                SenderPort::Group(group) => group.send_immediate(packet),
                _ => {
                    native.send(packet)?;
                    Ok(midi::DeliveryOutcome::Sent)
                }
            };
            let result = match token {
                Some(py) => py.detach(send),
                None => send(),
            }?;
            outcome = Some(result.into());
            Ok(())
        })?;
        Ok(outcome)
    }
    fn send_mpe(
        &self,
        py: Python<'_>,
        message: &Bound<'_, PyAny>,
        prepared: &Bound<'_, PyAny>,
        start: Option<u8>,
        end: bool,
    ) -> PyResult<()> {
        check_blocking_thread()?;
        let payload = crate::event_values::payload(message)?;
        let wire = if prepared.is_instance_of::<PyTuple>() {
            PreparedWire::Batch(prepared.extract()?)
        } else {
            PreparedWire::Packet(extract_packet(prepared)?)
        };
        let encoding = self.encoding.native();
        self.send_value(Some(py), &wire, false, move |native, wire, _| {
            native.send_mpe(&payload, wire, start, end, encoding)
        })
    }

    #[pyo3(signature=(state))]
    fn finish_mpe(&self, py: Python<'_>, state: Option<&OutputState>) -> PyResult<()> {
        let mut outcome = Ok(());
        self.resource
            .native
            .cleanup(&self.resource.client, py, |native| {
                outcome = native.finish_mpe(state.map(OutputState::tracked).as_deref_mut());
            })?;
        outcome.map_err(|error| midi_error(&error))
    }
    fn send_cleanup(&self, py: Python<'_>, packet: &Bound<'_, PyAny>) -> PyResult<()> {
        let packet = extract_packet(packet)?;
        let mut outcome = Ok(());
        self.resource
            .native
            .cleanup(&self.resource.client, py, |native| {
                outcome = native.send(&packet);
            })?;
        outcome.map_err(|error| midi_error(&error))
    }
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        check_blocking_thread()?;
        py.detach(|| self.resource.close())
    }
    #[getter]
    fn closed(&self) -> bool {
        self.resource.native.closed()
            || self
                .group_failure
                .get()
                .is_some_and(|failure| failure.get().is_some())
            || self
                .diagnostics
                .as_ref()
                .is_some_and(|diagnostics| diagnostics.failure().is_some())
    }
    fn __enter__(slf: Py<Self>) -> PyResult<Py<Self>> {
        slf.get().resource.native.check_failed()?;
        if slf.get().closed() {
            return Err(StateError::new_err("MIDI connection is closed"));
        }
        Ok(slf)
    }
    fn __exit__(
        &self,
        py: Python<'_>,
        _exc_type: &Bound<'_, PyAny>,
        _exc_value: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        self.close(py)
    }
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.client)
    }
    fn __clear__(&self) {
        lifecycle::defer(self.resource.clone());
    }
}
impl OutputConnection {
    pub(crate) fn route_group(
        &self,
        py: Option<Python<'_>>,
        state: &OutputState,
        deliveries: &[middy::routing::Delivery],
        channel: Option<u8>,
        byte_limit: usize,
        dispatch: middy::routing::Dispatch<'_>,
    ) -> Option<Result<bool, (usize, PyErr)>> {
        self.group_failure.get()?;
        let _sending = state.begin()?;
        if state.retired.load(Ordering::Acquire) || self.closed() {
            return None;
        }
        let mut completed = 0;
        let mut sent = None;
        let result = self.send_value(py, &deliveries, false, |native, deliveries, _| {
            let SenderPort::Group(group) = &mut native.port else {
                return Ok(());
            };
            if native.mpe.is_some() {
                return Ok(());
            }
            match group.route(deliveries, channel, byte_limit, dispatch) {
                Some(Ok(delivered)) => sent = Some(delivered),
                Some(Err((count, error))) => {
                    completed = count;
                    return Err(error);
                }
                None => {}
            }
            Ok(())
        });
        match result {
            Ok(()) => sent.map(Ok),
            Err(error) => Some(Err((completed, error))),
        }
    }

    fn send_short(&self, py: Python<'_>, bytes: &[u8]) -> PyResult<()> {
        self.send_value(Some(py), &bytes, true, |native, bytes, token| {
            if let SenderPort::Single(port) = &native.port {
                if let Some(py) = token.filter(|_| port.uses_direct_send()) {
                    // A synchronous driver call has no bounded wait. Release
                    // the GIL before entering it, including for loopback.
                    return py
                        .detach(|| port.send_short_with_wait(bytes, transport::SendReply::recv))
                        .map_err(middy::midi::Error::Send);
                }
                return port
                    .send_short_with_wait(bytes, |reply| match token {
                        Some(py) => wait_for_worker_send(py, reply),
                        None => reply.recv(),
                    })
                    .map_err(middy::midi::Error::Send);
            }
            let mut send = || native.send(&transport::Packet::Bytes(bytes.to_vec()));
            match token {
                Some(py) => py.detach(send),
                None => send(),
            }
        })
    }

    fn send_value<P: Sync>(
        &self,
        py: Option<Python<'_>>,
        value: &P,
        bounded: bool,
        send: impl FnOnce(&mut Sender, &P, Option<Python<'_>>) -> middy::midi::Result<()> + Send,
    ) -> PyResult<()> {
        let mut failure = None;
        let result = self.resource.native.send_with_wait(
            &self.resource.client,
            py,
            value,
            bounded,
            |native, value, token| {
                if let Err(error) = send(native, value, token) {
                    let terminal = native.port.send_failure_is_terminal();
                    failure = Some((error, terminal));
                    if terminal {
                        return Err(crate::errors::SendError::new_err("MIDI send failed"));
                    }
                }
                Ok(())
            },
        );
        // Build Python progress exceptions after releasing the connection lock.
        match failure {
            Some((error, terminal)) => {
                let error = Arc::new(error);
                if terminal {
                    *self.failure.lock().unwrap_or_else(|p| p.into_inner()) =
                        Some(Arc::clone(&error));
                }
                let exception = midi_error(&error);
                if !terminal && error.routing_unavailable().is_some() {
                    // The Python playback layer wraps the exception. Retain the
                    // original cause for the shared router without parsing text.
                    Python::attach(|py| {
                        exception
                            .value(py)
                            .setattr("_routing_failure", Py::new(py, RoutingFailure(error))?)
                    })?;
                }
                Err(exception)
            }
            None => result,
        }
    }

    // None means no packet was submitted. The normal playback path handles
    // contention, cleanup limits and unsupported packets with its usual errors.
    pub(crate) fn route(
        &self,
        py: Option<Python<'_>>,
        state: &OutputState,
        packets: &RoutedBytes,
    ) -> Option<Result<(), (usize, PyErr)>> {
        let _sending = state.begin()?;
        let mut tracker = state.tracked();
        if state.retired.load(Ordering::Acquire) || self.closed() || !packets.preflight(&tracker) {
            return None;
        }
        if let Some(py) = py {
            // The transform driver dispatches one delivery at a time. Reuse
            // the bounded worker wait and release the GIL for direct sends.
            if self.group_failure.get().is_some() || packets.packets().count() != 1 {
                return None;
            }
            let bytes = packets.packets().next()?;
            return Some(
                self.send_short(py, bytes)
                    .map_err(|error| (0, error))
                    .and_then(|_| {
                        packets
                            .confirm(&mut tracker, 1)
                            .map_err(|e| (1, crate::files::os_error(e)))
                    }),
            );
        }
        let mut completed = 0;
        let mut group = false;
        let result = self.send_value(None, packets, false, |native, packets, _| {
            let result = match &native.port {
                SenderPort::Single(port) => packets.send(port),
                SenderPort::Group(_) => {
                    // Broadcast destinations own their trackers. Refresh membership for each event.
                    group = true;
                    for packet in packets.packets() {
                        native.send(&transport::Packet::Bytes(packet.to_vec()))?;
                        completed += 1;
                    }
                    return Ok(());
                }
                SenderPort::Test(_) => {
                    let packets = packets.packets().map(<[u8]>::to_vec).collect::<Vec<_>>();
                    if let [one] = packets.as_slice() {
                        native.send(&transport::Packet::Bytes(one.clone()))
                    } else {
                        native.port.send_byte_batch(&packets)
                    }
                }
            };
            completed = packets.completed(&result);
            result
        });
        if !group {
            if let Err(error) = packets.confirm(&mut tracker, completed) {
                return Some(Err((completed, crate::files::os_error(error))));
            }
        }
        Some(result.map_err(|error| (completed, error)))
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    pub(crate) fn supports_inline_relay(&self) -> bool {
        self.encoding.native() == transport::Encoding::Midi1Bytes
            && self.client.get().subprocess.is_none()
            && self.resource.native.try_with_available(&self.resource.client, |native| {
                matches!(&native.port, SenderPort::Single(port) if port.supports_inline_relay())
            }) == Some(true)
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    pub(crate) fn route_inline(
        &self,
        state: &OutputState,
        packets: &RoutedBytes,
    ) -> Option<Result<(), InlineFailure>> {
        let _sending = state.begin()?;
        let mut tracker = state.value.try_lock().ok()?;
        if state.retired.load(Ordering::Acquire) || !packets.preflight(&tracker) {
            return None;
        }
        let bytes = packets.packets().next()?;
        let result = self
            .resource
            .native
            .try_with_available(&self.resource.client, |native| {
                let SenderPort::Single(port) = &native.port else {
                    return None;
                };
                // Reserve terminal-error storage before submitting.
                let mut failure = self.failure.try_lock().ok()?;
                let result = match native_call("send", || port.try_relay_send(bytes)) {
                    Ok(result) => result?,
                    Err(error) => {
                        self.resource.native.fail(&self.resource.client);
                        return Some(Err(InlineFailure::Panic(error)));
                    }
                }
                .map_err(middy::midi::Error::Send);
                let completed = packets.completed(&result);
                let result = result.map_err(|error| {
                    self.resource.native.fail(&self.resource.client);
                    let error = Arc::new(error);
                    *failure = Some(Arc::clone(&error));
                    InlineFailure::Send(error, completed)
                });
                Some(match packets.confirm(&mut tracker, completed) {
                    Ok(()) => result,
                    Err(error) => Err(InlineFailure::Track(error, completed)),
                })
            })?;
        result
    }

    fn open(
        py: Python<'_>,
        client: Py<Output>,
        following: bool,
        recovering: bool,
        operation: impl FnOnce(transport::Output) -> middy::midi::Result<SenderPort> + Send,
    ) -> PyResult<Py<Self>> {
        check_blocking_thread()?;
        let encoding = client.get().encoding;
        let resource = Arc::new(Managed::new(
            Arc::clone(&client.get().state),
            None,
            |native: Sender| native.close().map_err(|e| midi_error(&e)),
        ));
        let connection = Py::new(
            py,
            Self {
                resource: Arc::clone(&resource),
                diagnostics: (!following).then(|| client.get().diagnostics.clone()),
                client,
                encoding,
                failure: std::sync::Mutex::new(None),
                group_failure: OnceLock::new(),
                recovery: recovering.then(|| Arc::new(Mutex::new(Default::default()))),
            },
        )?;
        lifecycle::register(resource.clone())?;
        let recovery = connection.get().recovery.clone();
        let group_failure = &connection.get().group_failure;
        let mut failure = None;
        let result = py.detach(|| {
            resource.connect(|native| {
                operation(native)
                    .map(|port| {
                        if let SenderPort::Group(group) = &port {
                            let _ = group_failure.set(group.failure_monitor());
                        }
                        Sender {
                            port,
                            mpe: None,
                            recovery,
                        }
                    })
                    .map_err(|error| {
                        failure = Some(error);
                        crate::errors::ConnectError::new_err("MIDI output open failed")
                    })
            })
        });
        if let Some(error) = failure {
            return Err(midi_error(&error));
        }
        result?;
        Ok(connection)
    }
}
#[pyclass(frozen, module = "middy._native")]
pub(crate) struct RoutingFailure(pub(crate) Arc<middy::midi::Error>);

#[derive(Clone, Copy, PartialEq, Eq)]
#[pyclass(eq, frozen, from_py_object, module = "middy._native")]
pub(crate) enum DeliveryOutcome {
    Sent,
    Buffered,
    Dropped,
    Uncertain,
}

impl From<midi::DeliveryOutcome> for DeliveryOutcome {
    fn from(outcome: midi::DeliveryOutcome) -> Self {
        match outcome {
            midi::DeliveryOutcome::Sent => Self::Sent,
            midi::DeliveryOutcome::Buffered => Self::Buffered,
            midi::DeliveryOutcome::Dropped => Self::Dropped,
            midi::DeliveryOutcome::Uncertain => Self::Uncertain,
        }
    }
}

impl From<DeliveryOutcome> for midi::DeliveryOutcome {
    fn from(outcome: DeliveryOutcome) -> Self {
        match outcome {
            DeliveryOutcome::Sent => Self::Sent,
            DeliveryOutcome::Buffered => Self::Buffered,
            DeliveryOutcome::Dropped => Self::Dropped,
            DeliveryOutcome::Uncertain => Self::Uncertain,
        }
    }
}

#[doc = midi_doc!(RecoveryReport)]
#[pyclass(frozen, module = "middy.midi")]
pub(crate) struct RecoveryReport {
    value: midi::RecoveryReport,
}

macro_rules! recovery_getters {
    ($($field:ident),* $(,)?) => {
        #[pymethods]
        impl RecoveryReport {
            #[new]
            fn new() -> Self {
                Self { value: midi::RecoveryReport::default() }
            }

            $(
                #[getter]
                #[doc = midi_doc!(RecoveryReport.$field)]
                fn $field(&self) -> u64 {
                    self.value.$field
                }
            )*
        }
    };
}

recovery_getters!(
    buffered,
    pending,
    replayed,
    dropped,
    uncertain,
    disconnections,
    reconnections,
    recovery_sent,
);

fn wait_for_worker_send(py: Python<'_>, reply: transport::SendReply) -> transport::Result<()> {
    wait_for_send(
        py,
        reply,
        transport::SendReply::recv_timeout,
        transport::SendReply::recv,
    )
}

fn wait_for_send<R: Send>(
    py: Python<'_>,
    reply: R,
    recv_timeout: impl FnOnce(&R, Duration) -> Option<transport::Result<()>>,
    recv: impl FnOnce(R) -> transport::Result<()> + Send,
) -> transport::Result<()> {
    // A GIL handoff for each short message can cost a whole Python switch
    // interval. If the driver stalls, wait for the same reply without Python.
    match recv_timeout(&reply, Duration::from_micros(100)) {
        Some(result) => result,
        None => py.detach(move || recv(reply)),
    }
}

impl Drop for OutputConnection {
    fn drop(&mut self) {
        lifecycle::defer(self.resource.clone());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::state::Connection;
    use std::sync::Mutex;

    #[test]
    fn slow_send_releases_python_and_retains_the_driver_error() {
        Python::initialize();
        let (sender, reply) = std::sync::mpsc::channel();
        Python::attach(|py| {
            let worker = std::thread::spawn(move || {
                Python::attach(|_| sender.send(Err(transport::Error::Busy)).unwrap());
            });
            assert!(matches!(
                wait_for_send(
                    py,
                    reply,
                    |reply, timeout| reply.recv_timeout(timeout).ok(),
                    |reply| reply.recv().unwrap_or(Err(transport::Error::Closed)),
                ),
                Err(transport::Error::Busy)
            ));
            py.detach(move || worker.join().unwrap());
        });
    }
    #[pyclass(frozen)]
    pub(crate) struct OutputDriver {
        connection: Connection<()>,
        client: Client<()>,
        pub(crate) messages: Mutex<Vec<Vec<u8>>>,
    }
    #[pymethods]
    impl OutputDriver {
        fn send(&self, py: Python<'_>, packet: &Bound<'_, PyAny>) -> PyResult<()> {
            check_blocking_thread()?;
            let packet = extract_packet(packet)?;
            transport::validate_packet(transport::Encoding::Midi1Bytes, &packet)
                .map_err(|e| transport_error(e, "send"))?;
            self.connection
                .send(&self.client, py, &packet, |(), packet| {
                    if let transport::Packet::Bytes(bytes) = packet {
                        self.messages.lock().unwrap().push(bytes.clone());
                    }
                    Ok(())
                })
        }
        fn close(&self, py: Python<'_>) -> PyResult<()> {
            check_blocking_thread()?;
            py.detach(|| self.connection.close(&self.client, |()| Ok(())))
        }
    }
    impl OutputDriver {
        pub(crate) fn new(py: Python<'_>) -> Py<Self> {
            let driver = Py::new(
                py,
                Self {
                    connection: Connection::new(),
                    client: Client::new(()),
                    messages: Mutex::new(Vec::new()),
                },
            )
            .unwrap();
            driver
                .get()
                .client
                .connect(&driver.get().connection, Ok)
                .unwrap();
            driver
        }
    }
}
