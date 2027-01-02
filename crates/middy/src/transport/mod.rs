#[doc = transport_doc!(all)]
pub mod all;
#[cfg(feature = "routing-trace")]
mod benchmark;
#[cfg(feature = "routing-trace")]
#[doc(hidden)]
pub use benchmark::callback_relay;
mod ffi;
mod ingress;
mod native;
pub(crate) mod scanner;
pub(crate) mod selection;
#[cfg(all(test, target_os = "macos"))]
mod short_send_benchmark;
pub mod subprocess;
mod worker;

use std::error::Error as StdError;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use native::{Native, Receiver};
// Python may release the interpreter lock while waiting for the worker reply.
#[doc(hidden)]
pub use worker::SendReply;
use worker::Worker;
pub(crate) use worker::{ensure_control_thread, CallbackScope};

#[doc = transport_doc!(Result)]
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = transport_doc!(Error)]
pub enum Error {
    #[doc = transport_doc!(Capability)]
    Capability(String),
    #[doc = transport_doc!(Invalid)]
    Invalid(String),
    #[doc = transport_doc!(Native)]
    Native(String),
    #[doc = transport_doc!(Busy)]
    Busy,
    #[doc = transport_doc!(Closed)]
    Closed,
    #[doc = transport_doc!(CallbackThread)]
    CallbackThread,
    #[doc = transport_doc!(Worker)]
    Worker(String),
    #[doc = transport_doc!(Timeout)]
    Timeout(String),
    #[doc = transport_doc!(Resource)]
    Resource(String),
    #[doc = transport_doc!(CompoundSend)]
    CompoundSend {
        #[doc = transport_doc!(completed_messages)]
        completed_messages: Option<usize>,
        #[doc = transport_doc!(total_messages)]
        total_messages: usize,
        #[doc = fields_doc!(cause)]
        cause: Box<Error>,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Capability(text) | Self::Invalid(text) | Self::Resource(text) => {
                f.write_str(text)
            }
            Self::Native(text) | Self::Worker(text) | Self::Timeout(text) => f.write_str(text),
            Self::Busy => f.write_str("native client command queue is full"),
            Self::Closed => f.write_str("native client thread has stopped"),
            Self::CallbackThread => {
                f.write_str("transport operations are forbidden inside MIDI callbacks")
            }
            Self::CompoundSend {
                completed_messages,
                total_messages,
                cause,
            } => {
                write!(f, "compound MIDI send failed (completed {completed_messages:?} of {total_messages} messages): {cause}")
            }
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::CompoundSend { cause, .. } => Some(cause.as_ref()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[doc = midi_doc!(Encoding)]
pub enum Encoding {
    #[default]
    #[doc = transport_doc!(Midi1Bytes)]
    Midi1Bytes,
    #[doc = transport_doc!(Ump)]
    Ump,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
#[doc = midi_doc!(Backend)]
pub enum Backend {
    #[doc = transport_doc!(CoreMidi)]
    CoreMidi = 1,
    #[doc = transport_doc!(AlsaSeq)]
    AlsaSeq = 2,
    #[doc = transport_doc!(AlsaRaw)]
    AlsaRaw = 3,
    #[doc = transport_doc!(WinMm)]
    WinMm = 5,
    #[doc = transport_doc!(AlsaRawUmp)]
    AlsaRawUmp = 0x1000,
    #[doc = transport_doc!(AlsaSeqUmp)]
    AlsaSeqUmp = 0x1001,
    #[doc = transport_doc!(CoreMidiUmp)]
    CoreMidiUmp = 0x1002,
    #[doc = transport_doc!(WindowsMidiServices)]
    WindowsMidiServices = 0x1003,
}

impl Backend {
    pub(crate) fn from_id(id: i32) -> Option<Self> {
        BACKENDS.into_iter().find(|backend| *backend as i32 == id)
    }

    #[doc = fields_doc!(encoding)]
    pub fn encoding(self) -> Encoding {
        match self {
            Self::CoreMidi | Self::AlsaSeq | Self::AlsaRaw | Self::WinMm => Encoding::Midi1Bytes,
            _ => Encoding::Ump,
        }
    }
}

#[cfg(any(target_os = "macos", feature = "inline-forward"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InlineRelay {
    Callback,
    RoutingThread,
}

#[cfg(any(target_os = "macos", feature = "inline-forward"))]
impl InlineRelay {
    fn for_backend(backend: Backend) -> Option<Self> {
        match backend {
            Backend::CoreMidi | Backend::AlsaSeq => Some(Self::Callback),
            Backend::WinMm => Some(Self::RoutingThread),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[doc = midi_doc!(TimestampMode)]
pub enum TimestampMode {
    #[default]
    #[doc = transport_doc!(Absolute)]
    Absolute,
    #[doc = transport_doc!(Off)]
    Off,
}

#[doc = midi_doc!(compiled_backends)]
pub fn compiled_backends() -> Result<Vec<Backend>> {
    let mut mask = 0;
    // SAFETY: the bridge writes one u32 and does not retain its address.
    native::status(unsafe { ffi::md_available(&mut mask) })?;
    Ok(BACKENDS
        .iter()
        .enumerate()
        .filter_map(|(index, backend)| (mask & (1 << index) != 0).then_some(*backend))
        .collect())
}

#[derive(Clone, Copy, Debug)]
#[doc = transport_doc!(InputOptions)]
pub struct InputOptions {
    #[doc = fields_doc!(encoding)]
    pub encoding: Encoding,
    #[doc = fields_doc!(backend)]
    pub backend: Option<Backend>,
    #[doc = transport_doc!(timestamps)]
    pub timestamps: TimestampMode,
    /// Bounds library-owned packets, including a running receive callback.
    pub packet_limit: usize,
    /// Bounds library-owned receive bytes, including running callbacks.
    /// Application-retained data and native buffers are excluded.
    pub receive_byte_limit: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct ReceiveLimits {
    packets: usize,
    bytes: usize,
}
impl Default for ReceiveLimits {
    fn default() -> Self {
        Self {
            packets: 128,
            bytes: 8 * 1024 * 1024,
        }
    }
}
impl InputOptions {
    pub(crate) fn receive_limits(self) -> Result<ReceiveLimits> {
        if self.packet_limit == 0 || self.receive_byte_limit == 0 {
            return Err(Error::Invalid("receive limits must be positive".into()));
        }
        Ok(ReceiveLimits {
            packets: self.packet_limit,
            bytes: self.receive_byte_limit,
        })
    }
}

impl Default for InputOptions {
    fn default() -> Self {
        let limits = ReceiveLimits::default();
        Self {
            encoding: Encoding::Midi1Bytes,
            backend: None,
            timestamps: TimestampMode::Absolute,
            packet_limit: limits.packets,
            receive_byte_limit: limits.bytes,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
#[doc = transport_doc!(OutputOptions)]
pub struct OutputOptions {
    #[doc = fields_doc!(encoding)]
    pub encoding: Encoding,
    #[doc = fields_doc!(backend)]
    pub backend: Option<Backend>,
}

fn resolve_backend(encoding: Encoding, selected: Option<Backend>) -> Result<Backend> {
    let backend = selected.unwrap_or_else(|| default_backend(encoding));
    if backend.encoding() != encoding {
        return Err(Error::Capability(
            "backend and encoding do not match".into(),
        ));
    }
    if !compiled_backends()?.contains(&backend) {
        return Err(Error::Capability(
            "requested native backend is not compiled; no fallback was selected".into(),
        ));
    }
    Ok(backend)
}

#[derive(Clone, Debug)]
#[doc = midi_doc!(Port)]
pub struct Port {
    pub(crate) input: bool,
    owner: Weak<()>,
    generation: u64,
    index: usize,
    backend: Backend,
    backend_id: u64,
    name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PortKey {
    pub name: String,
    pub id: u64,
}
impl PortKey {
    fn ambiguous(&self) -> Error {
        Error::Invalid(format!(
            "ambiguous MIDI port {:?} with backend ID {}; connect a discovery snapshot to select one endpoint",
            self.name, self.id
        ))
    }
    pub(crate) fn resolve<'a>(&self, ports: &'a [Port]) -> Result<Option<&'a Port>> {
        let mut matches = ports
            .iter()
            .filter(|p| p.name == self.name && p.backend_id == self.id);
        let port = matches.next();
        if matches.next().is_some() {
            return Err(self.ambiguous());
        }
        Ok(port)
    }
}
pub(crate) fn port_keys(ports: &[Port]) -> Vec<PortKey> {
    ports
        .iter()
        .map(|p| PortKey {
            name: p.name.clone(),
            id: p.backend_id,
        })
        .collect()
}

impl Port {
    #[doc = midi_doc!(Port.name)]
    pub fn name(&self) -> &str {
        &self.name
    }
    #[doc = midi_doc!(Port.backend)]
    pub fn backend(&self) -> Backend {
        self.backend
    }
    #[doc = midi_doc!(Port.backend_id)]
    pub fn backend_id(&self) -> u64 {
        self.backend_id
    }
}

impl PartialEq for Port {
    fn eq(&self, other: &Self) -> bool {
        Weak::ptr_eq(&self.owner, &other.owner)
            && self.generation == other.generation
            && self.index == other.index
    }
}
impl Eq for Port {}

#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = transport_doc!(Packet)]
pub enum Packet {
    #[doc = transport_doc!(Bytes)]
    Bytes(Vec<u8>),
    #[doc = transport_doc!(Ump)]
    Ump(Vec<u32>),
}

/// Backend Absolute nanoseconds, including any backend-defined host fallback.
/// This is not UTC. No equivalence across connections or backends is asserted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedPacket {
    /// Admission order, including packets subsequently dropped by a bounded stage.
    pub sequence: u64,
    #[doc = transport_doc!(timestamp_ns)]
    pub timestamp_ns: Option<i64>,
    #[doc = fields_doc!(clock)]
    pub clock: Clock,
    #[doc = transport_doc!(packet)]
    pub packet: Packet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc = transport_doc!(Clock)]
pub struct Clock {
    id: u64,
    #[doc = fields_doc!(backend)]
    pub backend: Backend,
    #[doc = transport_doc!(mode)]
    pub mode: TimestampMode,
}

#[derive(Default)]
pub(super) struct FailureState {
    pub error: Mutex<Option<Error>>,
    pub operation: Mutex<String>,
}

struct PacketActivity {
    origin: Instant,
    latest: AtomicU64,
}
impl PacketActivity {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            latest: AtomicU64::new(0),
        }
    }

    fn observe(&self, arrival: Instant) {
        let nanos =
            u64::try_from(arrival.duration_since(self.origin).as_nanos()).unwrap_or(u64::MAX);
        // Zero represents an input that has never observed a packet.
        self.latest
            .fetch_max(nanos.saturating_add(1), Ordering::Relaxed);
    }

    fn last_packet_time(&self) -> Option<Instant> {
        let nanos = self.latest.load(Ordering::Relaxed).checked_sub(1)?;
        Some(self.origin + Duration::from_nanos(nanos))
    }
}

#[doc = transport_doc!(Input)]
pub struct Input {
    failure: Arc<FailureState>,
    worker: Worker<Native>,
    clock: Clock,
    limits: ReceiveLimits,
}
#[doc = transport_doc!(Output)]
pub struct Output {
    failure: Arc<FailureState>,
    worker: Worker<Native>,
    pub(crate) encoding: Encoding,
    pub(crate) backend: Backend,
}

/// Owns the client until close returns it. Drop retires delivery immediately;
/// native teardown is performed by the client thread without joining it here.
pub struct InputConnection {
    health: Option<native::LocalHealth>,
    failure: Arc<FailureState>,
    worker: Option<Worker<Native>>,
    receiver: Arc<Receiver>,
    clock: Clock,
    limits: ReceiveLimits,
}
#[doc = transport_doc!(OutputConnection)]
pub struct OutputConnection {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    relay: Option<InlineSender>,
    direct: Option<Arc<native::DirectSender>>,
    failure: Arc<FailureState>,
    worker: Worker<Native>,
    encoding: Encoding,
    backend: Backend,
}

/// Read-only worker failure information, retained independently of native handles.
#[derive(Clone)]
pub struct WorkerDiagnostics {
    failure: Arc<FailureState>,
}
impl WorkerDiagnostics {
    #[doc = transport_doc!(operation)]
    pub fn operation(&self) -> String {
        self.failure
            .operation
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    #[doc = fields_doc!(failure)]
    pub fn failure(&self) -> Option<Error> {
        self.failure
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}
/// Receive diagnostics remain readable after a connection is closed.
#[derive(Clone)]
pub struct InputDiagnostics {
    failure: WorkerDiagnostics,
    receiver: Arc<Receiver>,
}
impl InputDiagnostics {
    #[doc = midi_doc!(Input.last_packet_time)]
    pub fn last_packet_time(&self) -> Option<Instant> {
        self.receiver.activity.last_packet_time()
    }
    #[doc = transport_doc!(worker_failure)]
    pub fn worker_failure(&self) -> Option<Error> {
        self.failure.failure()
    }
    #[doc = fields_doc!(dropped_packets)]
    pub fn dropped_packets(&self) -> u64 {
        self.receiver
            .dropped
            .load(Ordering::Relaxed)
            .saturating_add(self.receiver.transport_dropped.load(Ordering::Relaxed))
    }
    #[doc = transport_doc!(callback_panicked)]
    pub fn callback_panicked(&self) -> bool {
        self.receiver.panicked.load(Ordering::Acquire)
    }

    // Python recording must account for losses after in-flight packets drain.
    // The callback runs inside the recording boundary and can block ingress.
    #[doc(hidden)]
    pub fn recording_cutoff(&self, complete: impl FnOnce(u64) + Send + 'static) {
        self.receiver.ingress.cutoff(complete);
    }
}

impl Input {
    #[doc = transport_doc!(worker_diagnostics)]
    pub fn worker_diagnostics(&self) -> WorkerDiagnostics {
        WorkerDiagnostics {
            failure: Arc::clone(&self.failure),
        }
    }

    #[doc = midi_doc!(Input.worker_failure)]
    pub fn worker_failure(&self) -> Option<Error> {
        self.failure
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    #[doc = transport_doc!(Input.new)]
    pub fn new(options: InputOptions) -> Result<Self> {
        let limits = options.receive_limits()?;
        let backend = resolve_backend(options.encoding, options.backend)?;
        let clock = Clock {
            id: 0,
            backend,
            mode: options.timestamps,
        };
        let worker = Worker::spawn(move || Native::new(true, backend), Native::initialize)?;
        Ok(Self {
            failure: Arc::new(FailureState::default()),
            worker,
            clock,
            limits,
        })
    }

    #[doc = transport_doc!(new_subprocess)]
    pub fn new_subprocess(
        options: InputOptions,
        subprocess: subprocess::SubprocessOptions,
    ) -> Result<Self> {
        let limits = options.receive_limits()?;
        let backend = options
            .backend
            .unwrap_or_else(|| default_backend(options.encoding));
        if backend.encoding() != options.encoding {
            return Err(Error::Capability(
                "backend and encoding do not match".into(),
            ));
        }
        let failure = Arc::new(FailureState::default());
        let shared = Arc::clone(&failure);
        let worker = Worker::spawn_subprocess(
            move || {
                Native::subprocess(
                    true,
                    backend,
                    options.timestamps,
                    limits,
                    subprocess,
                    shared,
                )
            },
            Native::initialize,
        )?;
        Ok(Self {
            failure,
            worker,
            clock: Clock {
                id: 0,
                backend,
                mode: options.timestamps,
            },
            limits,
        })
    }
    #[doc = midi_doc!(Input.ports)]
    pub fn ports(&self) -> Result<Vec<Port>> {
        self.worker.call(Native::ports)
    }

    #[doc = midi_doc!(Input.connect)]
    pub fn connect(
        self,
        port: &Port,
        callback: impl FnMut(ReceivedPacket) + Send + 'static,
    ) -> Result<InputConnection> {
        self.open(
            Some(port.clone()),
            "",
            Arc::new(PacketActivity::new()),
            Arc::default(),
            callback,
        )
    }

    #[doc = midi_doc!(Input.create_virtual)]
    pub fn create_virtual(
        self,
        name: &str,
        callback: impl FnMut(ReceivedPacket) + Send + 'static,
    ) -> Result<InputConnection> {
        self.open(
            None,
            name,
            Arc::new(PacketActivity::new()),
            Arc::default(),
            callback,
        )
    }

    #[doc = transport_doc!(connect_typed)]
    pub fn connect_typed(
        self,
        port: &Port,
        stream: String,
        sysex_limit: usize,
        callback: impl FnMut(crate::live::Item) + Send + 'static,
    ) -> Result<InputConnection> {
        self.open_typed(Some(port.clone()), "", stream, sysex_limit, callback)
    }
    #[doc = transport_doc!(create_virtual_typed)]
    pub fn create_virtual_typed(
        self,
        name: &str,
        stream: String,
        sysex_limit: usize,
        callback: impl FnMut(crate::live::Item) + Send + 'static,
    ) -> Result<InputConnection> {
        self.open_typed(None, name, stream, sysex_limit, callback)
    }
    fn open_typed(
        self,
        port: Option<Port>,
        name: &str,
        stream: String,
        limit: usize,
        mut callback: impl FnMut(crate::live::Item) + Send + 'static,
    ) -> Result<InputConnection> {
        let mut decoder =
            crate::live::Decoder::new(stream.clone(), self.clock.backend.encoding(), limit)
                .map_err(|_| {
                    Error::Invalid("source must be nonempty and decoder limit positive".into())
                })?;
        let enabled = self.clock.mode == TimestampMode::Absolute;
        let clock = crate::events::Clock::new(
            crate::events::fresh_identity("native")
                .map_err(|_| Error::Resource("clock identity space exhausted".into()))?,
            1,
            1_000_000_000,
            if enabled {
                "backend_absolute"
            } else {
                "disabled"
            }
            .into(),
            None,
        )
        .expect("validated native clock")
        .with_transport(self.clock.backend, self.clock.mode);
        self.open(
            port,
            name,
            Arc::new(PacketActivity::new()),
            Arc::default(),
            move |packet| match decoder.feed_parts(
                &packet.packet,
                &clock,
                packet.timestamp_ns,
                Some(packet.sequence),
            ) {
                Ok(items) => {
                    for item in items {
                        callback(item);
                    }
                }
                Err(e) => callback(crate::live::Item::Diagnostic(crate::live::Diagnostic {
                    stream: stream.clone(),
                    packet: packet.sequence,
                    kind: crate::live::DiagnosticKind::Malformed,
                    lost: 0,
                    reason: e.to_string(),
                })),
            },
        )
    }

    fn open(
        self,
        port: Option<Port>,
        name: &str,
        activity: Arc<PacketActivity>,
        ingress: Arc<ingress::Ingress>,
        callback: impl FnMut(ReceivedPacket) + Send + 'static,
    ) -> Result<InputConnection> {
        let name = native::port_name(name)?;
        let clock = Clock {
            id: NEXT_CLOCK.fetch_add(1, Ordering::Relaxed),
            ..self.clock
        };
        let receiver = Arc::new(Receiver::new(
            clock,
            self.limits,
            activity,
            ingress,
            callback,
        ));
        let context = Arc::clone(&receiver);
        let failure = Arc::clone(&self.failure);
        let health = self.worker.call(move |native| {
            native.open_input(port.as_ref(), &name, context, failure)?;
            Ok(native.local_health())
        })?;
        Ok(InputConnection {
            health,
            failure: self.failure,
            worker: Some(self.worker),
            receiver,
            clock,
            limits: self.limits,
        })
    }
}

impl Output {
    #[doc = transport_doc!(worker_diagnostics)]
    pub fn worker_diagnostics(&self) -> WorkerDiagnostics {
        WorkerDiagnostics {
            failure: Arc::clone(&self.failure),
        }
    }

    #[doc = midi_doc!(Output.worker_failure)]
    pub fn worker_failure(&self) -> Option<Error> {
        self.failure
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    #[doc = transport_doc!(Output.new)]
    pub fn new(options: OutputOptions) -> Result<Self> {
        let backend = resolve_backend(options.encoding, options.backend)?;
        let worker = Worker::spawn(move || Native::new(false, backend), Native::initialize)?;
        Ok(Self {
            failure: Arc::new(FailureState::default()),
            worker,
            encoding: options.encoding,
            backend,
        })
    }
    #[doc = transport_doc!(new_subprocess)]
    pub fn new_subprocess(
        options: OutputOptions,
        subprocess: subprocess::SubprocessOptions,
    ) -> Result<Self> {
        let backend = options
            .backend
            .unwrap_or_else(|| default_backend(options.encoding));
        if backend.encoding() != options.encoding {
            return Err(Error::Capability(
                "backend and encoding do not match".into(),
            ));
        }
        let failure = Arc::new(FailureState::default());
        let shared = Arc::clone(&failure);
        let worker = Worker::spawn_subprocess(
            move || {
                Native::subprocess(
                    false,
                    backend,
                    TimestampMode::Off,
                    ReceiveLimits::default(),
                    subprocess,
                    shared,
                )
            },
            Native::initialize,
        )?;
        Ok(Self {
            failure,
            worker,
            encoding: options.encoding,
            backend,
        })
    }
    #[doc = midi_doc!(Output.ports)]
    pub fn ports(&self) -> Result<Vec<Port>> {
        self.worker.call(Native::ports)
    }
    #[doc = midi_doc!(Output.connect)]
    pub fn connect(self, port: &Port) -> Result<OutputConnection> {
        self.open(Some(port.clone()), "", direct_requested())
    }
    #[doc = midi_doc!(Output.create_virtual)]
    pub fn create_virtual(self, name: &str) -> Result<OutputConnection> {
        self.open(None, name, direct_requested())
    }
    fn open(self, port: Option<Port>, name: &str, experimental: bool) -> Result<OutputConnection> {
        let name = native::port_name(name)?;
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        let relay = port.is_some()
            && self.encoding == Encoding::Midi1Bytes
            && InlineRelay::for_backend(self.backend).is_some();
        let direct = self.worker.call(move |native| {
            native.open_output(port.as_ref(), &name)?;
            #[cfg(any(target_os = "macos", feature = "inline-forward"))]
            let experimental = experimental || relay;
            Ok(if experimental {
                native.enable_direct()
            } else {
                None
            })
        })?;
        Ok(OutputConnection {
            #[cfg(any(target_os = "macos", feature = "inline-forward"))]
            relay: direct.clone().filter(|_| relay).map(InlineSender),
            direct: direct.filter(|_| experimental),
            failure: self.failure,
            worker: self.worker,
            encoding: self.encoding,
            backend: self.backend,
        })
    }
}

fn direct_requested() -> bool {
    std::env::var_os("MIDDY_EXPERIMENTAL_DIRECT_SEND").as_deref() == Some(std::ffi::OsStr::new("1"))
}

#[cfg(any(target_os = "macos", feature = "inline-forward"))]
#[doc(hidden)]
pub struct InlineSender(Arc<native::DirectSender>);

#[cfg(any(target_os = "macos", feature = "inline-forward"))]
impl InlineSender {
    pub fn try_send(&self, bytes: &[u8]) -> Option<Result<()>> {
        if !is_direct_short(bytes) {
            return None;
        }
        native::relay_send(|| self.0.try_send(bytes))
    }
}

#[cfg(any(target_os = "macos", feature = "inline-forward"))]
impl OutputConnection {
    #[doc(hidden)]
    pub fn inline_sender(&self) -> Option<InlineSender> {
        self.relay.as_ref().map(|s| InlineSender(s.0.clone()))
    }
    #[doc(hidden)]
    pub fn supports_inline_relay(&self) -> bool {
        self.relay.is_some()
    }
    #[doc(hidden)]
    pub fn try_relay_send(&self, bytes: &[u8]) -> Option<Result<()>> {
        self.relay.as_ref()?.try_send(bytes)
    }
}

#[cfg(any(target_os = "macos", feature = "inline-forward"))]
impl InputConnection {
    #[doc(hidden)]
    pub fn enable_inline_relay(&self, inbox: &crate::drivers::InlineInbox) -> bool {
        if self.health.is_none() {
            return false;
        }
        match InlineRelay::for_backend(self.clock.backend) {
            Some(InlineRelay::Callback) => {
                self.receiver.enable_benchmark_relay();
                let receiver = self.receiver.clone();
                inbox.on_exit(move || receiver.disable_inline_relay());
                true
            }
            Some(InlineRelay::RoutingThread) => true,
            None => false,
        }
    }
}

impl InputConnection {
    #[doc = transport_doc!(worker_diagnostics)]
    pub fn worker_diagnostics(&self) -> WorkerDiagnostics {
        WorkerDiagnostics {
            failure: Arc::clone(&self.failure),
        }
    }

    #[doc = transport_doc!(worker_failure)]
    pub fn worker_failure(&self) -> Option<Error> {
        self.failure
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub(crate) fn check_health(&self) -> Result<()> {
        let worker = self.worker.as_ref().ok_or(Error::Closed)?;
        if let Some(health) = &self.health {
            worker.check_caller()?;
            health.check(0)
        } else {
            worker.call(|native| native.check_health())
        }
    }
    pub(super) fn probe_health(&self) -> Result<std::sync::mpsc::Receiver<Result<()>>> {
        self.worker
            .as_ref()
            .ok_or(Error::Closed)?
            .submit(|native| native.ping())
    }
    #[doc = transport_doc!(diagnostics)]
    pub fn diagnostics(&self) -> InputDiagnostics {
        InputDiagnostics {
            failure: WorkerDiagnostics {
                failure: Arc::clone(&self.failure),
            },
            receiver: Arc::clone(&self.receiver),
        }
    }
    #[doc = fields_doc!(clock)]
    pub fn clock(&self) -> Clock {
        self.clock
    }
    #[doc = fields_doc!(dropped_packets)]
    pub fn dropped_packets(&self) -> u64 {
        self.receiver
            .dropped
            .load(Ordering::Relaxed)
            .saturating_add(self.receiver.transport_dropped.load(Ordering::Relaxed))
    }
    #[doc = transport_doc!(callback_panicked)]
    pub fn callback_panicked(&self) -> bool {
        self.receiver.panicked.load(Ordering::Acquire)
    }
    #[doc = transport_doc!(close)]
    pub fn close(mut self) -> Result<Input> {
        self.receiver.retired.store(true, Ordering::SeqCst);
        let worker = self.worker.take().expect("live connection worker");
        worker.call(|native| {
            native.close_input()?;
            native.check_health()
        })?;
        Ok(Input {
            failure: Arc::clone(&self.failure),
            worker,
            clock: self.clock,
            limits: self.limits,
        })
    }
}

impl Drop for InputConnection {
    fn drop(&mut self) {
        self.receiver.retired.store(true, Ordering::SeqCst);
    }
}

impl OutputConnection {
    #[doc = transport_doc!(worker_diagnostics)]
    pub fn worker_diagnostics(&self) -> WorkerDiagnostics {
        WorkerDiagnostics {
            failure: Arc::clone(&self.failure),
        }
    }

    #[doc = transport_doc!(worker_failure)]
    pub fn worker_failure(&self) -> Option<Error> {
        self.failure
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Send a complete command in one owner-thread operation. No other send or
    /// close on this connection can run between its primitive messages. The
    /// failed message may have effects even when its backend returns an error.
    pub fn send_command(&self, command: &(impl crate::messages::Command + ?Sized)) -> Result<()> {
        if self.encoding == Encoding::Ump {
            use crate::ump::UmpValue;
            let mut words = Vec::new();
            for message in command
                .expand()
                .map_err(|e| Error::Invalid(e.to_string()))?
            {
                words.extend(
                    message
                        .encode_words()
                        .map_err(|e| Error::Invalid(e.to_string()))?,
                );
            }
            return self.send(&Packet::Ump(words));
        }
        let packets = crate::midi1::expand(command)
            .map_err(|_| Error::Invalid("command channel is unassigned".into()))?
            .iter()
            .map(|message| crate::midi1::encode(message).map(Packet::Bytes))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| Error::Invalid("message channel is unassigned".into()))?;
        self.send_prepared_batch(packets, SendReply::recv, None)
    }

    #[doc = transport_doc!(OutputConnection.send_byte_batch)]
    pub fn send_byte_batch(&self, packets: &[Vec<u8>]) -> Result<()> {
        self.send_byte_batch_with_timing(packets, SendReply::recv, None)
    }

    // Python can release the interpreter lock for a slow batch without
    // resubmitting any packets. Rust callers use send_byte_batch.
    #[doc(hidden)]
    pub fn send_byte_batch_with_timing(
        &self,
        packets: &[Vec<u8>],
        wait: impl FnOnce(SendReply) -> Result<()>,
        last_dispatch: Option<&mut Option<Instant>>,
    ) -> Result<()> {
        self.send_byte_batch_inner(packets, wait, last_dispatch, None)
    }

    pub(crate) fn send_routing_byte_batch(&self, packets: &[Vec<u8>]) -> Result<()> {
        self.send_byte_batch_inner(packets, SendReply::recv, None, self.direct.as_deref())
    }

    fn send_byte_batch_inner(
        &self,
        packets: &[Vec<u8>],
        wait: impl FnOnce(SendReply) -> Result<()>,
        last_dispatch: Option<&mut Option<Instant>>,
        direct: Option<&native::DirectSender>,
    ) -> Result<()> {
        if self.encoding != Encoding::Midi1Bytes
            || packets.is_empty()
            || packets
                .iter()
                .any(|packet| packet.is_empty() || packet.len() > i32::MAX as usize)
        {
            return Err(Error::Invalid("invalid prepared MIDI byte command".into()));
        }
        if let Some(direct) = direct.filter(|_| packets.iter().all(|p| is_direct_short(p))) {
            self.worker
                .check_caller()
                .map_err(|error| batch_error(packets.len(), error))?;
            if let Some(result) = direct.try_send_batch(packets) {
                return result.map_err(|error| batch_error(packets.len(), error));
            }
        }
        let packets = packets
            .iter()
            .map(|bytes| native::copy(bytes).map(Packet::Bytes))
            .collect::<Result<Vec<_>>>()?;
        // The worker publishes the last confirmed dispatch even on a partial
        // failure. Routing and compound commands need no timing allocation.
        let progress = last_dispatch.as_ref().map(|_| Arc::new(OnceLock::new()));
        let result = self.send_prepared_batch(packets, wait, progress.clone());
        if let (Some(at), Some(progress)) = (last_dispatch, progress) {
            *at = progress.get().copied();
        }
        result
    }

    fn send_prepared_batch(
        &self,
        packets: Vec<Packet>,
        wait: impl FnOnce(SendReply) -> Result<()>,
        progress: Option<Arc<OnceLock<Instant>>>,
    ) -> Result<()> {
        let total_messages = packets.len();
        let _pending = self.direct.as_ref().map(|d| d.reserve_worker());
        self.worker
            .submit(move |native| {
                let mut last_dispatch = None;
                let result = native
                    .send_packets_inner(&packets, progress.as_ref().map(|_| &mut last_dispatch));
                if let (Some(progress), Some(at)) = (progress, last_dispatch) {
                    let _ = progress.set(at);
                }
                result
            })
            .and_then(|reply| wait(SendReply::channel(reply)))
            .map_err(|cause| batch_error(total_messages, cause))
    }

    /// Backend acceptance, not physical delivery. A multi-packet UMP send can
    /// fail after accepting a prefix; its error reports that word count. No retry.
    pub fn send(&self, packet: &Packet) -> Result<()> {
        validate_packet(self.encoding, packet)?;
        let owned = match packet {
            Packet::Bytes(bytes) if bytes.len() <= 3 => {
                return self.send_short_with_wait(bytes, SendReply::recv);
            }
            Packet::Bytes(bytes) => Packet::Bytes(native::copy(bytes)?),
            Packet::Ump(words) => Packet::Ump(native::copy(words)?),
        };
        let _pending = self.direct.as_ref().map(|d| d.reserve_worker());
        self.worker.call(move |native| native.send(&owned))
    }

    // Python uses this to decide when to release the interpreter lock.
    // Rust callers should be independent of the transport's send strategy.
    #[doc(hidden)]
    pub fn uses_direct_send(&self) -> bool {
        self.direct.is_some()
    }

    // Python releases the interpreter lock while waiting for a slow send.
    // The worker reply protocol is internal to send.
    #[doc(hidden)]
    pub fn send_short_with_wait(
        &self,
        bytes: &[u8],
        wait: impl FnOnce(SendReply) -> Result<()>,
    ) -> Result<()> {
        if self.encoding != Encoding::Midi1Bytes || !(1..=3).contains(&bytes.len()) {
            return Err(Error::Invalid("invalid short MIDI 1 packet".into()));
        }
        if let Some(direct) = &self.direct {
            self.worker.check_caller()?;
            if is_direct_short(bytes) {
                if let Some(result) = direct.try_send(bytes) {
                    return result;
                }
            }
            let _pending = direct.reserve_worker();
            return self.worker.submit_short(bytes, Native::send_short)?.recv();
        }
        wait(self.worker.submit_short(bytes, Native::send_short)?)
    }
    #[doc = transport_doc!(close)]
    pub fn close(self) -> Result<Output> {
        self.worker.call(|native| {
            native.close_output()?;
            native.check_health()
        })?;
        Ok(Output {
            failure: self.failure,
            worker: self.worker,
            encoding: self.encoding,
            backend: self.backend,
        })
    }
}

fn is_direct_short(bytes: &[u8]) -> bool {
    (1..=3).contains(&bytes.len()) && bytes[0] != 0xf0
}

fn batch_error(total_messages: usize, cause: Error) -> Error {
    if matches!(cause, Error::CompoundSend { .. }) {
        return cause;
    }
    let completed_messages = matches!(cause, Error::Busy | Error::CallbackThread).then_some(0);
    Error::CompoundSend {
        completed_messages,
        total_messages,
        cause: Box::new(cause),
    }
}

/// Validate a raw send before consuming binding ownership or entering a driver.
pub fn validate_packet(encoding: Encoding, packet: &Packet) -> Result<()> {
    match (encoding, packet) {
        (Encoding::Midi1Bytes, Packet::Bytes(bytes))
            if !bytes.is_empty() && bytes.len() <= i32::MAX as usize =>
        {
            Ok(())
        }
        (Encoding::Ump, Packet::Ump(words)) => validate_ump(words),
        _ => Err(Error::Invalid(
            "packet encoding does not match this connection, or the packet is empty".into(),
        )),
    }
}

fn default_backend(encoding: Encoding) -> Backend {
    #[cfg(target_os = "macos")]
    {
        if encoding == Encoding::Midi1Bytes {
            Backend::CoreMidi
        } else {
            Backend::CoreMidiUmp
        }
    }
    #[cfg(target_os = "linux")]
    {
        if encoding == Encoding::Midi1Bytes {
            Backend::AlsaSeq
        } else {
            Backend::AlsaSeqUmp
        }
    }
    #[cfg(target_os = "windows")]
    {
        if encoding == Encoding::Midi1Bytes {
            Backend::WinMm
        } else {
            Backend::WindowsMidiServices
        }
    }
}

// Packet framing only, not a MIDI 2.0 semantic codec. Reserved types retain
// their UMP-assigned widths so a stream cannot end halfway through a packet.
fn validate_ump(words: &[u32]) -> Result<()> {
    if words.len() > i32::MAX as usize {
        return Err(Error::Invalid(
            "UMP word count exceeds the native limit".into(),
        ));
    }
    if words.is_empty() {
        return Err(Error::Invalid("UMP stream must not be empty".into()));
    }
    let mut offset = 0;
    while offset < words.len() {
        offset += UMP_WORDS[(words[offset] >> 28) as usize];
        if offset > words.len() {
            return Err(Error::Invalid("UMP stream ends inside a packet".into()));
        }
    }
    Ok(())
}

static NEXT_CLOCK: AtomicU64 = AtomicU64::new(1);

const BACKENDS: [Backend; 8] = [
    Backend::CoreMidi,
    Backend::CoreMidiUmp,
    Backend::AlsaSeq,
    Backend::AlsaSeqUmp,
    Backend::AlsaRaw,
    Backend::AlsaRawUmp,
    Backend::WinMm,
    Backend::WindowsMidiServices,
];
const UMP_WORDS: [usize; 16] = [1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4];

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[test]
    fn inline_relay_selects_callback_only_for_coremidi_and_alsa_sequencer() {
        for (backend, expected) in [
            (Backend::CoreMidi, Some(InlineRelay::Callback)),
            (Backend::AlsaSeq, Some(InlineRelay::Callback)),
            (Backend::WinMm, Some(InlineRelay::RoutingThread)),
            (Backend::AlsaRaw, None),
            (Backend::AlsaSeqUmp, None),
            (Backend::AlsaRawUmp, None),
            (Backend::CoreMidiUmp, None),
            (Backend::WindowsMidiServices, None),
        ] {
            assert_eq!(InlineRelay::for_backend(backend), expected, "{backend:?}");
        }
    }

    #[test]
    fn reopening_checks_the_fresh_catalog_before_choosing_an_endpoint() {
        let port = Port {
            input: true,
            owner: Weak::new(),
            generation: 1,
            index: 0,
            backend: Backend::CoreMidi,
            backend_id: 7,
            name: "Keys".into(),
        };
        let mut other = port.clone();
        other.backend_id = 8;
        other.index = 1;
        let key = PortKey {
            name: "Keys".into(),
            id: 7,
        };
        assert_eq!(
            key.resolve(&[other.clone(), port.clone()]).unwrap(),
            Some(&port)
        );
        assert!(key.resolve(std::slice::from_ref(&other)).unwrap().is_none());
        other.backend_id = 7;
        assert!(matches!(
            key.resolve(&[other, port]),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn convenience_selection_requires_a_unique_pattern_match() {
        let owner = Arc::new(());
        let ports: Vec<_> = ["Keyboard", "FLOW 8", "Café1", "Duplicate", "Duplicate"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| Port {
                input: true,
                owner: Arc::downgrade(&owner),
                generation: 1,
                index,
                backend: Backend::CoreMidi,
                backend_id: index as u64,
                name: name.into(),
            })
            .collect();
        let select = super::selection::select_port;
        assert_eq!(select(&ports, None).unwrap(), &ports[0]);
        assert_eq!(select(&ports, Some("FLOW*")).unwrap(), &ports[1]);
        assert_eq!(select(&ports, Some("*é1")).unwrap(), &ports[2]);
        assert_eq!(
            select(&ports, Some("Duplicate")).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
        assert_eq!(
            select(&ports, Some("*")).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
        assert_eq!(
            select(&ports, Some("flow")).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        assert_eq!(
            select(&[], None).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }

    #[test]
    fn ump_framing_preserves_wide_packets_and_rejects_truncation() {
        assert!(validate_ump(&[0x20903c64, 0x40903c00, 0xc0000000]).is_ok());
        assert!(validate_ump(&[0x40903c00]).is_err());
        assert!(validate_ump(&[0x50000000, 0, 0]).is_err());
        assert!(validate_ump(&[]).is_err());
    }

    #[test]
    fn protocol_mismatch_is_rejected_without_opening_a_device() {
        assert!(matches!(
            resolve_backend(Encoding::Ump, Some(Backend::CoreMidi)),
            Err(Error::Capability(_))
        ));
    }
}
