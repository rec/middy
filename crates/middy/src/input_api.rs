//! Typed input, background recording and serial callback delivery.
use super::{
    checked_deadline,
    inbox::{RoutingInbox, RoutingRead},
    invalid,
    recording::Session,
    report, Core, RoutingFailure,
};
use crate::transport::all::AllItem;
use crate::{
    archive::{Record, Recorder, RecordingReport},
    events::{Clock, Payload, ReceivedPacket},
    live::Item,
    midi,
    output::{Sequence, Single},
    playback::Cancellation,
    transport::{self, Port},
};
use std::{
    collections::VecDeque,
    io,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type Callback<T> = Box<dyn FnMut(Item<T>) + Send>;
type Receive<T> = fn(&mut Core, Option<Instant>) -> Option<io::Result<Item<T>>>;
type FollowItem<T> = fn(AllItem) -> transport::Result<Item<T>>;

/// Port selectors accepted by Input::with_port and Output::with_port:
/// one string or an iterable of strings.
pub trait PortPatterns<Kind> {
    // This trait lets with_port accept one name or many. The owned vector
    // is internal storage, not a conversion callers need to perform.
    #[doc(hidden)]
    fn into_patterns(self) -> Vec<String>;
}
impl<S: AsRef<str>> PortPatterns<Single> for S {
    fn into_patterns(self) -> Vec<String> {
        vec![self.as_ref().to_owned()]
    }
}
impl<I: IntoIterator> PortPatterns<Sequence> for I
where
    I::Item: AsRef<str>,
{
    fn into_patterns(self) -> Vec<String> {
        self.into_iter().map(|p| p.as_ref().to_owned()).collect()
    }
}

#[doc = midi_doc!(Input)]
pub struct Input<T: Send + 'static = Payload> {
    core: Arc<Mutex<Core>>,
    next: Receive<T>,
    follow_item: FollowItem<T>,
    size: fn(&Item<T>) -> usize,
    callback: Option<Callback<T>>,
    pub(super) callback_mode: bool,
    dispatch: Option<Dispatch>,
    delivery: Arc<Delivery<T>>,
    routing: Option<Arc<RoutingInbox<RoutingFailure>>>,
    stream: Option<String>,
    clock: Option<Clock>,
    iteration_finished: bool,
    recording: Option<Arc<Session>>,
    recording_report: Option<RecordingReport>,
}
struct Dispatch {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Option<Arc<midi::Error>>>,
}
struct Delivery<T> {
    state: Mutex<State<T>>,
    changed: Condvar,
}
struct State<T> {
    pending: VecDeque<(Item<T>, usize)>,
    bytes: usize,
    closed: bool,
    failure: Option<Arc<midi::Error>>,
}
impl<T> Default for State<T> {
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            bytes: 0,
            closed: false,
            failure: None,
        }
    }
}
/// Borrowed iteration including diagnostics and one terminal failure.
pub struct InputItems<'a, T: Send + 'static = Payload> {
    input: &'a mut Input<T>,
    finished: bool,
}
#[doc = midi_doc!(AttachedRecording)]
pub struct AttachedRecording(Arc<Recorder>);
impl AttachedRecording {
    #[doc = midi_doc!(AttachedRecording.records)]
    pub fn records(&self) -> Option<Vec<Record>> {
        self.0.records()
    }
    #[doc = midi_doc!(AttachedRecording.take_records)]
    pub fn take_records(&self) -> Option<Vec<Record>> {
        self.0.take_records()
    }
    #[doc = midi_doc!(AttachedRecording.failure)]
    pub fn failure(&self) -> Option<String> {
        self.0.failure()
    }
    #[doc = midi_doc!(AttachedRecording.pressure)]
    pub fn pressure(&self) -> Option<crate::metrics::Pressure> {
        self.0.pressure()
    }
}
/// Attached recording controls, corresponding to Python start keywords.
#[derive(Clone, Debug)]
pub struct RecordingOptions {
    #[doc = midi_doc!(label)]
    pub label: String,
    #[doc = midi_doc!(best_effort)]
    pub best_effort: bool,
    #[doc = fields_doc!(overwrite)]
    pub overwrite: bool,
    #[doc = fields_doc!(payload_limit)]
    pub payload_limit: usize,
    #[doc = fields_doc!(descriptor_limit)]
    pub descriptor_limit: usize,
    #[doc = midi_doc!(record_limit)]
    pub record_limit: usize,
    #[doc = fields_doc!(byte_limit)]
    pub byte_limit: usize,
    #[doc = midi_doc!(metrics)]
    pub metrics: bool,
}
impl Default for RecordingOptions {
    fn default() -> Self {
        Self {
            label: String::new(),
            best_effort: false,
            overwrite: false,
            payload_limit: 1_048_576,
            descriptor_limit: crate::archive::DEFAULT_DESCRIPTOR_LIMIT,
            record_limit: 128,
            byte_limit: 8_388_608,
            metrics: false,
        }
    }
}
impl RecordingOptions {
    // The Python binding checks for path-only settings before recording.
    // This partial check alone cannot validate a memory recording.
    #[doc(hidden)]
    pub fn validate_memory(&self) -> io::Result<()> {
        for (setting, nondefault) in [
            ("overwrite", self.overwrite),
            ("best_effort", self.best_effort),
            (
                "descriptor_limit",
                self.descriptor_limit != crate::archive::DEFAULT_DESCRIPTOR_LIMIT,
            ),
        ] {
            if nondefault {
                return Err(invalid(&format!(
                    "{setting} applies only to path destinations"
                )));
            }
        }
        Ok(())
    }
}
impl Default for Input<Payload> {
    fn default() -> Self {
        Self::new()
    }
}
impl Input<Payload> {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    pub(crate) fn inline_queue(&self) -> Option<&crate::drivers::InlineInbox> {
        let inbox = self.routing.as_ref()?.inline();
        let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
        core.connection
            .as_ref()?
            .enable_inline_relay(inbox)
            .then_some(inbox)
    }
    #[doc = midi_doc!(Input.forward_to)]
    pub fn forward_to(
        &mut self,
        output: &mut impl midi::PlaybackOutput,
        options: crate::routing::ForwardOptions<'_>,
    ) -> Result<crate::routing::Report, crate::RoutingError> {
        self.forward(output, options, None)
    }

    /// Transform selected messages before remapping and sending them.
    /// Return a payload, an optional payload, an array or a vector of payloads.
    /// Matched note releases bypass the closure unless pair_notes is false.
    pub fn forward_to_with<R: crate::routing::ForwardMessages>(
        &mut self,
        output: &mut impl midi::PlaybackOutput,
        options: crate::routing::ForwardOptions<'_>,
        mut transform: impl FnMut(Payload) -> midi::Result<R>,
    ) -> Result<crate::routing::Report, crate::RoutingError> {
        self.forward(
            output,
            options,
            Some(&mut |event| transform(event).map(R::into_messages)),
        )
    }

    fn forward(
        &mut self,
        output: &mut impl midi::PlaybackOutput,
        options: crate::routing::ForwardOptions<'_>,
        transform: Option<&mut crate::routing::Transform<'_>>,
    ) -> Result<crate::routing::Report, crate::RoutingError> {
        let stream = self
            .stream()
            .map(str::to_owned)
            .map_err(|cause| crate::RoutingError {
                report: Box::default(),
                cause,
            })?;
        let encoding = self
            .core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .options
            .encoding;
        crate::routing::forward_to(self, stream, encoding, output, options, transform)
    }

    pub(crate) fn begin_routing(&mut self) {
        if self.routing.is_some() || self.callback_mode || self.dispatch.is_some() {
            return;
        }
        let delivery = self
            .delivery
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if delivery.closed || !delivery.pending.is_empty() || delivery.failure.is_some() {
            return;
        }
        drop(delivery);
        self.routing = self
            .core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .begin_routing();
    }

    pub(crate) fn receive_routing_item(
        &mut self,
        timeout: Duration,
        short_only: bool,
    ) -> midi::Result<Option<Item>> {
        if let Some(inbox) = &self.routing {
            transport::ensure_control_thread().map_err(midi::Error::Transport)?;
            checked_deadline(timeout, "receive timeout")?;
            match inbox.next(timeout, short_only) {
                RoutingRead::Item(item) => return Ok(Some(item)),
                RoutingRead::Empty => return Ok(None),
                RoutingRead::Failed | RoutingRead::Finished => self.end_routing(),
            }
        }
        self.receive_inner(Some(timeout), None, short_only)
    }
    #[doc = midi_doc!(Input.new)]
    pub fn new() -> Self {
        Self::decoded(Core::new())
    }
    pub(super) fn decoded(core: Core) -> Self {
        Self::from_core(
            core,
            Core::next_item,
            super::decoded_size,
            |item| match item {
                AllItem::Decoded(item) => Ok(item),
                AllItem::Raw(..) => Err(transport::Error::Invalid(
                    "raw event in decoded input".into(),
                )),
            },
        )
    }
    #[doc = midi_doc!(raw)]
    pub fn raw(mut self) -> midi::Result<Input<ReceivedPacket>> {
        let core = self.take_core()?;
        if core.decoder.is_some() || core.closed || self.callback.is_some() {
            return Err(invalid("select raw mode before opening or configuring callbacks").into());
        }
        if core.channels.is_some() {
            return Err(invalid("channel filtering requires decoded input").into());
        }
        let mut core = core;
        core.raw = true;
        Ok(Input::from_core(
            core,
            Core::next_raw,
            super::raw_size,
            |item| match item {
                AllItem::Raw(item, clock) => Ok(Core::raw_item(item, clock)),
                AllItem::Decoded(_) => Err(transport::Error::Invalid(
                    "decoded event in raw input".into(),
                )),
            },
        ))
    }
    /// Select exactly one channel, excluding messages without a channel.
    pub fn with_channel(mut self, channel: i64) -> midi::Result<Self> {
        let core = self.take_core()?.with_channel(channel)?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
    /// Select exact channels; include None for messages without a channel.
    /// An empty selection excludes all messages; diagnostics still pass through.
    pub fn with_channels(
        mut self,
        channels: impl IntoIterator<Item = Option<i64>>,
    ) -> midi::Result<Self> {
        let core = self.take_core()?.with_channels(channels)?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
    #[doc = midi_doc!(Input.start_recording)]
    pub fn start_recording(
        &mut self,
        path: Option<&Path>,
        options: &RecordingOptions,
    ) -> midi::Result<AttachedRecording> {
        self.attach_recorder(path, options).map(AttachedRecording)
    }
    pub(super) fn attach_recorder(
        &mut self,
        path: Option<&Path>,
        options: &RecordingOptions,
    ) -> midi::Result<Arc<Recorder>> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        if path.is_none() {
            options.validate_memory()?;
        }
        if self.closed() {
            let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
            let delivery = self
                .delivery
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if core.closed
                || path.is_some()
                || (delivery.failure.is_none()
                    && core.consumer_failure().is_none()
                    && core.worker_failure().is_none())
            {
                return Err(midi::Error::Closed);
            }
        }
        self.clock()?;
        let (clock, stream) = {
            let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
            if core.closed {
                return Err(midi::Error::Closed);
            }
            if core.active_recording() {
                return Err(invalid("recording is already active").into());
            }
            (
                core.clock.clone().expect("opened clock"),
                core.stream.clone().expect("opened stream"),
            )
        };
        let descriptors = vec![
            Record::Clock(clock.clone()),
            Record::Stream {
                id: stream,
                label: options.label.clone(),
                clock_identity: path.map(|_| clock.identity().into()),
            },
        ];
        let recorder = Arc::new(if let Some(path) = path {
            Recorder::create(path, descriptors, options)?
        } else {
            Recorder::memory_with(
                descriptors,
                options.payload_limit,
                options.record_limit,
                options.byte_limit,
                options.metrics,
            )?
        });
        let attached = {
            let mut core = self.core.lock().unwrap_or_else(|p| p.into_inner());
            let delivery = self
                .delivery
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            core.attach_recording(
                recorder.clone(),
                delivery.pending.iter().map(|(item, _)| item),
                delivery.failure.as_deref(),
            )
        };
        let session = match attached {
            Ok(session) => session,
            Err(error) => {
                recorder.fail(error.to_string());
                if let Err(cleanup) = recorder.stop(Duration::from_secs(5)) {
                    report(&cleanup);
                }
                return Err(error);
            }
        };
        self.recording_report = self.recording_report();
        self.recording = Some(session);
        if let Err(error) = self.start_dispatch() {
            recorder.fail(error.to_string());
            {
                let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
                core.all_queue
                    .0
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .recording = None;
                core.seal_closed_recording();
            }
            if let Err(cleanup) = finish_closed_recording(&self.core) {
                report(&cleanup);
            }
            return Err(error);
        }
        Ok(recorder)
    }
}
impl<T: Send + 'static> Input<T> {
    fn from_core(
        core: Core,
        next: Receive<T>,
        size: fn(&Item<T>) -> usize,
        follow_item: FollowItem<T>,
    ) -> Self {
        let recording = core.recording.as_ref().map(|a| a.session.clone());
        Self {
            core: Arc::new(Mutex::new(core)),
            next,
            follow_item,
            size,
            callback: None,
            callback_mode: false,
            dispatch: None,
            delivery: Arc::new(Delivery {
                state: Mutex::new(State::default()),
                changed: Condvar::new(),
            }),
            routing: None,
            stream: None,
            clock: None,
            iteration_finished: false,
            recording,
            recording_report: None,
        }
    }
    fn take_core(&mut self) -> midi::Result<Core> {
        if self.dispatch.is_some() {
            return Err(invalid("input is already dispatching").into());
        }
        Ok(std::mem::take(
            &mut *self.core.lock().unwrap_or_else(|p| p.into_inner()),
        ))
    }
    /// Follow all ports matching any exact name or case-sensitive wildcard pattern (only `*`).
    /// Accepts one string or an iterable of strings. New matches connect automatically;
    /// an empty collection selects no ports. Empty strings are invalid.
    /// Omitting this option follows all inputs. Use connect(&port) to open
    /// one endpoint from a discovery snapshot.
    pub fn with_port<K>(mut self, patterns: impl PortPatterns<K>) -> midi::Result<Self> {
        let core = self.take_core()?.with_port(patterns.into_patterns())?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
    #[doc = fields_doc!(with_subprocess)]
    pub fn with_subprocess(mut self, enabled: bool) -> midi::Result<Self> {
        let core = self.take_core()?.with_subprocess(enabled)?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
    #[doc = fields_doc!(with_subprocess_options)]
    pub fn with_subprocess_options(
        mut self,
        options: transport::subprocess::SubprocessOptions,
    ) -> midi::Result<Self> {
        let core = self.take_core()?.with_subprocess_options(options)?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
    #[doc = midi_doc!(with_transport)]
    pub fn with_transport(mut self, options: transport::InputOptions) -> midi::Result<Self> {
        let core = self.take_core()?.with_transport(options)?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
    /// Set packet count, filtered event count, bytes per queue and assembled SysEx bytes.
    /// Explicit receive limits take precedence over the capacity fields in transport options.
    pub fn with_receive_limits(
        mut self,
        packets: usize,
        events: usize,
        bytes: usize,
        sysex: usize,
    ) -> midi::Result<Self> {
        let core = self
            .take_core()?
            .with_receive_limits(packets, events, bytes, sysex)?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
    /// Configure a serial callback before opening. Terminal errors are retained
    /// by the input. Panic stops input permanently.
    /// Call `open` to follow matching ports or `connect` for one port snapshot.
    /// Return promptly: a slow handler delays other sources on this input.
    /// Close drains outstanding callback work and waits for the handler to return.
    pub fn with_callback(
        mut self,
        callback: impl FnMut(Item<T>) + Send + 'static,
    ) -> midi::Result<Self> {
        {
            let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
            if core.decoder.is_some() || core.closed || self.callback.is_some() {
                return Err(invalid("configure one callback before opening input").into());
            }
        }
        self.callback_mode = true;
        self.callback = Some(Box::new(callback));
        Ok(self)
    }
    #[doc = midi_doc!(Input.ports)]
    pub fn ports(&mut self) -> midi::Result<Vec<Port>> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        self.core.lock().unwrap_or_else(|p| p.into_inner()).ports()
    }
    #[doc = midi_doc!(Input.open)]
    pub fn open(mut self) -> midi::Result<Self> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        self.configure_follow_callback();
        self.core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .open_all()?;
        self.cache_metadata();
        self.start_dispatch()?;
        Ok(self)
    }

    #[doc = midi_doc!(Input.connect)]
    pub fn connect(mut self, port: &Port) -> midi::Result<Self> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        self.core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .open_connection(Some(port), "")?;
        self.cache_metadata();
        self.start_dispatch()?;
        Ok(self)
    }
    #[doc = midi_doc!(Input.create_virtual)]
    pub fn create_virtual(mut self, name: &str) -> midi::Result<Self> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        self.core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .open_connection(None, name)?;
        self.cache_metadata();
        self.start_dispatch()?;
        Ok(self)
    }
    fn cache_metadata(&mut self) {
        let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
        self.stream = core.stream.clone();
        self.clock = core.clock.clone();
    }
    fn configure_follow_callback(&mut self) {
        if let Some(mut callback) = self.callback.take() {
            let convert = self.follow_item;
            self.core
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .all_callback = Some(Box::new(move |item| {
                invoke_callback(&mut callback, convert(item)?)
            }));
        }
    }
    pub(crate) fn follows_ports(&self) -> bool {
        let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
        core.clock.is_none() || core.all_diagnostics.is_some()
    }
    pub(crate) fn single_source(&self) -> Option<(String, Clock)> {
        let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
        core.all_diagnostics.as_ref()?.single_source()
    }
    #[doc = midi_doc!(Input.closed)]
    pub fn closed(&self) -> bool {
        let closed = self
            .delivery
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .closed;
        if closed {
            return true;
        }
        let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
        core.closed || core.consumer_failure().is_some() || core.worker_failure().is_some()
    }
    #[doc = midi_doc!(Input.failure)]
    pub fn failure(&self) -> Option<Arc<midi::Error>> {
        let failure = self
            .delivery
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .failure
            .clone();
        failure.or_else(|| {
            let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
            core.consumer_failure()
                .or_else(|| core.worker_failure())
                .map(Arc::new)
        })
    }
    #[doc = midi_doc!(Input.stream)]
    pub fn stream(&mut self) -> midi::Result<&str> {
        if self.stream.is_none() {
            let mut core = self.core.lock().unwrap_or_else(|p| p.into_inner());
            self.stream = Some(core.stream()?.to_owned());
        }
        Ok(self.stream.as_deref().expect("assigned input identity"))
    }
    #[doc = midi_doc!(Input.clock)]
    pub fn clock(&mut self) -> midi::Result<&Clock> {
        if self.clock.is_none() {
            self.configure_follow_callback();
            {
                let mut core = self.core.lock().unwrap_or_else(|p| p.into_inner());
                if core.clock.is_none() {
                    if core.closed {
                        return Err(midi::Error::Closed);
                    }
                    transport::ensure_control_thread().map_err(midi::Error::Transport)?;
                    core.open()?;
                }
            }
            self.cache_metadata();
            if !self.closed() {
                self.start_dispatch()?;
            }
        }
        Ok(self.clock.as_ref().expect("opened clock"))
    }
    #[doc = midi_doc!(Input.dropped_packets)]
    pub fn dropped_packets(&self) -> u64 {
        self.core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .dropped_packets()
    }
    #[doc = midi_doc!(Input.last_packet_time)]
    pub fn last_packet_time(&self) -> Option<Instant> {
        let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(connection) = &core.all_connection {
            return connection.diagnostics().last_packet_time();
        }
        if let Some(connection) = &core.connection {
            return connection.diagnostics().last_packet_time();
        }
        core.last_packet_time
    }
    #[doc = midi_doc!(Input.recording_report)]
    pub fn recording_report(&self) -> Option<RecordingReport> {
        self.recording
            .as_ref()
            .and_then(|session| session.report())
            .or(self.recording_report.as_ref())
            .cloned()
    }
    #[doc = midi_doc!(Input.stop_recording)]
    pub fn stop_recording(&mut self, timeout: Duration) -> midi::Result<RecordingReport> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        let deadline = checked_deadline(timeout, "timeout")?;
        let session = self
            .recording
            .as_ref()
            .filter(|session| session.report().is_none())
            .ok_or_else(|| invalid("no recording is attached"))?;
        session.request_cutoff();
        if let Ok(mut core) = self.core.try_lock() {
            core.seal_empty_recording_boundary();
        }
        let report = session.finish(deadline)?;
        self.recording_report = Some(report.clone());
        self.recording = None;
        if let Ok(mut core) = self.core.try_lock() {
            core.release_completed_recording();
        }
        Ok(report)
    }
    #[doc = midi_doc!(check_health)]
    pub fn check_health(&self) -> midi::Result<()> {
        let delivery = self
            .delivery
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(error) = &delivery.failure {
            return Err(midi::Error::Shared(Arc::clone(error)));
        }
        let closed = delivery.closed;
        drop(delivery);
        if self.routing.as_ref().is_some_and(|inbox| {
            inbox.unavailable()
                && inbox.map_failure(|error| matches!(error, RoutingFailure::Overflow))
                    == Some(true)
        }) {
            return Err(midi::Error::Shared(Arc::new(super::event_overflow())));
        }
        let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(error) = core.consumer_failure().or_else(|| core.worker_failure()) {
            return Err(midi::Error::Shared(Arc::new(error)));
        }
        if closed || core.closed {
            return Err(midi::Error::Closed);
        }
        core.check_connection_health()
    }

    pub(crate) fn end_routing(&mut self) {
        if self.routing.take().is_some() {
            self.core
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .end_routing();
        }
    }
    #[doc = midi_doc!(Input.receive)]
    pub fn receive(
        &mut self,
        timeout: Option<Duration>,
        cancel: Option<&Cancellation>,
    ) -> midi::Result<Option<Item<T>>> {
        self.receive_inner(timeout, cancel, false)
    }

    fn receive_inner(
        &mut self,
        timeout: Option<Duration>,
        cancel: Option<&Cancellation>,
        short_only: bool,
    ) -> midi::Result<Option<Item<T>>> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        if self.callback_mode {
            return Err(invalid("receive and iteration are unavailable in callback mode").into());
        }
        let deadline = timeout
            .map(|t| checked_deadline(t, "receive timeout"))
            .transpose()?;
        loop {
            if cancel.is_some_and(Cancellation::cancelled) {
                return Err(midi::Error::Cancelled);
            }
            let mut state = self
                .delivery
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if short_only
                && state
                    .pending
                    .front()
                    .is_some_and(|(item, size)| *size > 3 || matches!(item, Item::Diagnostic(_)))
            {
                return Ok(None);
            }
            if let Some((item, size)) = state.pending.pop_front() {
                state.bytes -= size;
                return Ok(Some(item));
            }
            if let Some(error) = &state.failure {
                return Err(midi::Error::Shared(error.clone()));
            }
            if self.dispatch.is_some() {
                if state.closed {
                    return Err(midi::Error::Closed);
                }
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    return Ok(None);
                }
                let wait = deadline.map_or(Duration::from_millis(50), |d| {
                    d.saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(50))
                });
                drop(
                    self.delivery
                        .changed
                        .wait_timeout(state, wait)
                        .unwrap_or_else(|p| p.into_inner()),
                );
            } else {
                drop(state);
                let poll = deadline.map_or(Instant::now() + Duration::from_millis(50), |d| {
                    d.min(Instant::now() + Duration::from_millis(50))
                });
                let result = {
                    let mut core = self.core.lock().unwrap_or_else(|p| p.into_inner());
                    (self.next)(&mut core, Some(poll)).transpose()
                };
                // A direct poll can decode beyond the current batch. Preserve
                // the first item at the boundary, as on cancellation.
                let cancelled = cancel.is_some_and(Cancellation::cancelled);
                let boundary = short_only
                    && matches!(&result, Ok(Some(item)) if
                        matches!(item, Item::Diagnostic(_)) || (self.size)(item) > 3);
                if cancelled || boundary {
                    if let Ok(Some(item)) = result {
                        let size = (self.size)(&item);
                        let mut state = self
                            .delivery
                            .state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner());
                        state.bytes += size;
                        state.pending.push_back((item, size));
                    } else if let Err(error) = result {
                        self.retire_after_receive_error();
                        self.retain(error.into());
                    }
                    return if cancelled {
                        Err(midi::Error::Cancelled)
                    } else {
                        Ok(None)
                    };
                }
                match result {
                    Ok(Some(item)) => return Ok(Some(item)),
                    Err(error) => {
                        self.retire_after_receive_error();
                        let error = self.retain(error.into());
                        return Err(midi::Error::Shared(error));
                    }
                    Ok(None) => {
                        if let Some(error) = self.failure() {
                            return Err(midi::Error::Shared(error));
                        }
                        if self.closed() {
                            return Err(midi::Error::Closed);
                        }
                        if deadline.is_some_and(|d| Instant::now() >= d) {
                            return Ok(None);
                        }
                    }
                }
            }
        }
    }
    fn retire_after_receive_error(&self) {
        let mut core = self.core.lock().unwrap_or_else(|p| p.into_inner());
        if !core.preserve_recording_after_receive_error() {
            let _ = core.close();
        }
    }
    fn retain(&self, error: midi::Error) -> Arc<midi::Error> {
        let error = retained(error);
        let mut state = self
            .delivery
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        state.closed = true;
        state.failure.get_or_insert_with(|| error.clone());
        self.delivery.changed.notify_all();
        error
    }
    #[doc = midi_doc!(Input.items)]
    pub fn items(&mut self) -> InputItems<'_, T> {
        InputItems {
            input: self,
            finished: false,
        }
    }
    #[doc = midi_doc!(Input.batches)]
    pub fn batches(
        &mut self,
        max_items: usize,
    ) -> midi::Result<impl Iterator<Item = midi::Result<Vec<T>>> + '_> {
        ready_batches(max_items, |timeout| self.receive(timeout, None))
    }
    #[doc = midi_doc!(Input.close)]
    pub fn close(&mut self) -> midi::Result<()> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        self.end_routing();
        self.delivery
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .closed = true;
        let mut failure = None;
        let memory_recording = self
            .core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .recording
            .as_ref()
            .is_some_and(|a| a.recorder.is_memory());
        let mut finalized = false;
        if let Some(dispatch) = self.dispatch.take() {
            dispatch.stop.store(true, Ordering::Release);
            match dispatch.thread.join() {
                Ok(error) => {
                    failure = error;
                    finalized = true;
                }
                Err(_) => {
                    let error = self.retain(midi::Error::Transport(transport::Error::Worker(
                        "input dispatch thread panicked".into(),
                    )));
                    if let Some(attachment) = &self
                        .core
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .recording
                    {
                        attachment.fail(error.to_string());
                    }
                    failure = Some(error);
                }
            }
        }
        let closed = self.core.lock().unwrap_or_else(|p| p.into_inner()).close();
        if let Err(error) = closed {
            if let Some(attachment) = &self
                .core
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .recording
            {
                attachment.fail(error.to_string());
            }
            add_cleanup_error(&mut failure, self.retain(error));
        }
        if !finalized {
            match finish_closed_recording(&self.core) {
                Ok(Some(report)) if !report.complete && !memory_recording => {
                    add_cleanup_error(
                        &mut failure,
                        self.retain(io::Error::other(report.failure.unwrap_or_default()).into()),
                    );
                }
                Err(error) => {
                    add_cleanup_error(&mut failure, self.retain(error));
                }
                _ => {}
            }
        }
        if let Some(report) = self
            .recording
            .as_ref()
            .and_then(|session| session.report())
            .cloned()
        {
            self.recording_report = Some(report);
            self.recording = None;
        }
        self.delivery.changed.notify_all();
        if let Some(error) = failure {
            return Err(midi::Error::Shared(error));
        }
        Ok(())
    }
    fn start_dispatch(&mut self) -> midi::Result<()> {
        if self.dispatch.is_some() {
            return Ok(());
        }
        let (events, bytes, following) = {
            let mut core = self.core.lock().unwrap_or_else(|p| p.into_inner());
            let following = core.all_connection.is_some();
            if !self.callback_mode && (following || core.recording.is_none()) {
                return Ok(());
            }
            core.dispatching = true;
            (core.event_limit, core.queue.byte_limit, following)
        };
        let core = self.core.clone();
        let delivery = self.delivery.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let next = self.next;
        let size_of = self.size;
        let mut callback = self.callback.take();
        let run = move || {
            let mut close_error = None;
            let mut terminal_failure = None;
            loop {
                let mut input = core.lock().unwrap_or_else(|p| p.into_inner());
                input.release_completed_recording();
                if stopped.load(Ordering::Acquire) && !input.closed {
                    if let Err(error) = input.close() {
                        close_error = Some(retained(error));
                    }
                }
                if let Some(item) = next(&mut input, Some(Instant::now())) {
                    let item = match item {
                        Ok(item) => item,
                        Err(error) => {
                            let error = retained(error.into());
                            let mut state =
                                delivery.state.lock().unwrap_or_else(|p| p.into_inner());
                            state.failure.get_or_insert_with(|| error.clone());
                            state.closed = true;
                            terminal_failure = Some(error);
                            delivery.changed.notify_all();
                            break;
                        }
                    };
                    if let Some(callback) = &mut callback {
                        drop(input);
                        if let Err(error) = invoke_callback(callback, item) {
                            let error = Arc::new(midi::Error::Transport(error));
                            let mut state =
                                delivery.state.lock().unwrap_or_else(|p| p.into_inner());
                            state.closed = true;
                            state.failure.get_or_insert(error.clone());
                            terminal_failure = Some(error);
                            break;
                        }
                    } else {
                        // Keep the transfer atomic with memory recorder attachment.
                        let size = size_of(&item);
                        let mut state = delivery.state.lock().unwrap_or_else(|p| p.into_inner());
                        if state.failure.is_none() {
                            if state.pending.len() >= events
                                || size > bytes.saturating_sub(state.bytes)
                            {
                                state.closed = true;
                                state.failure = Some(Arc::new(super::event_overflow()));
                            } else {
                                state.bytes += size;
                                state.pending.push_back((item, size));
                            }
                        }
                    }
                    delivery.changed.notify_all();
                } else {
                    if input.closed {
                        break;
                    }
                    let queue = input.queue.clone();
                    let all_queue = input.all_queue.clone();
                    drop(input);
                    if following {
                        let state = all_queue.0.lock().unwrap_or_else(|p| p.into_inner());
                        if state.items.is_empty() && state.failure.is_none() {
                            drop(
                                all_queue
                                    .1
                                    .wait_timeout(state, Duration::from_millis(20))
                                    .unwrap_or_else(|p| p.into_inner()),
                            );
                        }
                    } else {
                        let state = queue.state.lock().unwrap_or_else(|p| p.into_inner());
                        if state.packets.is_empty()
                            && !matches!(
                                state.cutoff,
                                Some(super::recording::Boundary::Ready { .. })
                            )
                        {
                            drop(
                                queue
                                    .changed
                                    .wait_timeout(state, Duration::from_millis(20))
                                    .unwrap_or_else(|p| p.into_inner()),
                            );
                        }
                    }
                }
            }
            {
                let mut core = core.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(failure) = &terminal_failure {
                    if let Some(a) = &core.recording {
                        a.fail(failure.to_string());
                    }
                }
                if let Err(error) = core.close() {
                    add_cleanup_error(&mut close_error, retained(error));
                }
            }
            let memory_recording = core
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .recording
                .as_ref()
                .is_some_and(|a| a.recorder.is_memory());
            if let Some(error) = &close_error {
                if let Some(attachment) = &core.lock().unwrap_or_else(|p| p.into_inner()).recording
                {
                    attachment.fail(error.to_string());
                }
            }
            match finish_closed_recording(&core) {
                Ok(Some(report)) if !report.complete && !memory_recording => {
                    add_cleanup_error(
                        &mut close_error,
                        Arc::new(midi::Error::Io(io::Error::other(
                            report.failure.unwrap_or_default(),
                        ))),
                    );
                }
                Err(error) => {
                    add_cleanup_error(&mut close_error, retained(error));
                }
                _ => {}
            }
            let mut state = delivery.state.lock().unwrap_or_else(|p| p.into_inner());
            state.closed = true;
            if let Some(error) = &close_error {
                state.failure.get_or_insert_with(|| error.clone());
            }
            delivery.changed.notify_all();
            close_error
        };
        let thread = match thread::Builder::new()
            .name("middy input dispatch".into())
            .spawn(run)
        {
            Ok(thread) => thread,
            Err(error) => {
                self.core
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .dispatching = false;
                return Err(midi::Error::Io(error));
            }
        };
        self.dispatch = Some(Dispatch { stop, thread });
        Ok(())
    }
}
fn invoke_callback<T>(callback: &mut Callback<T>, item: Item<T>) -> transport::Result<()> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _scope = transport::CallbackScope::enter();
        callback(item);
    }));
    result.map_err(|_| {
        let error = transport::Error::Worker("input callback panicked".into());
        report(&error);
        error
    })
}
fn finish_closed_recording(core: &Mutex<Core>) -> midi::Result<Option<RecordingReport>> {
    let session = core
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .recording
        .as_ref()
        .map(|attachment| attachment.session.clone());
    let Some(session) = session else {
        return Ok(None);
    };
    let report = session.finish(Instant::now() + Duration::from_secs(5))?;
    core.lock()
        .unwrap_or_else(|p| p.into_inner())
        .release_completed_recording();
    Ok(Some(report))
}

fn retained(error: midi::Error) -> Arc<midi::Error> {
    match error {
        midi::Error::Shared(error) => error,
        error => Arc::new(error),
    }
}
fn add_cleanup_error(primary: &mut Option<Arc<midi::Error>>, cleanup: Arc<midi::Error>) {
    *primary = Some(match primary.take() {
        Some(primary) => Arc::new(midi::Error::Cleanup { primary, cleanup }),
        None => cleanup,
    });
}
pub(crate) fn ready_batches<T>(
    max_items: usize,
    mut receive: impl FnMut(Option<Duration>) -> midi::Result<Option<Item<T>>>,
) -> midi::Result<impl Iterator<Item = midi::Result<Vec<T>>>> {
    if max_items == 0 {
        return Err(invalid("batch limit must be positive").into());
    }
    let mut finished = false;
    let mut terminal = None;
    Ok(std::iter::from_fn(move || {
        if finished {
            return terminal.take().map(Err);
        }
        let mut batch = Vec::new();
        while batch.len() < max_items {
            let timeout = (!batch.is_empty()).then_some(Duration::ZERO);
            match receive(timeout) {
                Ok(Some(Item::Message(value))) => batch.push(*value),
                Ok(Some(Item::Diagnostic(_))) => {}
                Ok(None) => {
                    finished = batch.is_empty();
                    break;
                }
                Err(midi::Error::Closed) => {
                    finished = true;
                    break;
                }
                Err(error) => {
                    finished = true;
                    if batch.is_empty() {
                        return Some(Err(error));
                    }
                    terminal = Some(error);
                    break;
                }
            }
        }
        (!batch.is_empty()).then_some(Ok(batch))
    }))
}
impl<T: Send + 'static> Iterator for Input<T> {
    type Item = midi::Result<T>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.iteration_finished {
            return None;
        }
        loop {
            match self.receive(None, None) {
                Ok(Some(Item::Message(value))) => return Some(Ok(*value)),
                Ok(Some(Item::Diagnostic(_)) | None) => continue,
                Err(midi::Error::Closed) => return None,
                Err(e) => {
                    self.iteration_finished = true;
                    return Some(Err(e));
                }
            }
        }
    }
}
impl<T: Send + 'static> Iterator for InputItems<'_, T> {
    type Item = midi::Result<Item<T>>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        match self.input.receive(None, None) {
            Ok(Some(item)) => Some(Ok(item)),
            Ok(None) => None,
            Err(midi::Error::Closed) => {
                self.finished = true;
                None
            }
            Err(e) => {
                self.finished = true;
                Some(Err(e))
            }
        }
    }
}
impl<T: Send + 'static> Drop for Input<T> {
    fn drop(&mut self) {
        if let Some(dispatch) = &self.dispatch {
            dispatch.stop.store(true, Ordering::Release);
        }
        if let Err(error) = self.close() {
            report(&error);
        }
    }
}

#[cfg(test)]
mod recording_tests {
    use super::*;
    use crate::{live::Decoder, messages::AnyMessage, transport::Encoding};
    use std::sync::mpsc;

    #[test]
    fn stopping_polls_without_the_decode_lock_and_retries_the_same_prefix() {
        let mut core = Core::new().with_receive_limits(4, 4, 16, 1024).unwrap();
        core.stream = Some("test-input".into());
        core.clock =
            Some(Clock::new("test-clock".into(), 1, 1_000_000_000, "test".into(), None).unwrap());
        core.decoder = Some(Decoder::new("test-input".into(), Encoding::Midi1Bytes, 1024).unwrap());
        let queue = core.queue.clone();
        let queue_packet = |sequence, bytes: &[u8]| {
            queue.push(super::super::Ingress {
                packet: transport::Packet::Bytes(bytes.to_vec()),
                sequence,
                timestamp: None,
            })
        };
        let mut input = Input::decoded(core);
        let recording = input
            .start_recording(None, &RecordingOptions::default())
            .unwrap();
        let core = input.core.clone();
        let held = core.lock().unwrap();
        queue_packet(0, &[0x90, 60, 90]);

        let (polled, result) = mpsc::channel();
        let stop = thread::spawn(move || {
            let result = input.stop_recording(Duration::ZERO);
            polled.send((input, result)).unwrap();
        });
        let polled = result.recv_timeout(Duration::from_secs(2));
        queue_packet(1, &[0x90, 62, 90]);
        queue_packet(2, &[0; 17]);
        drop(held);
        let (mut input, result) = polled.unwrap();
        stop.join().unwrap();
        assert!(matches!(result, Err(midi::Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut));
        assert!(input.recording_report().is_none());
        assert!(
            input
                .stop_recording(Duration::from_secs(2))
                .unwrap()
                .complete
        );
        assert_eq!(input.dropped_packets(), 1);
        let notes: Vec<_> = recording
            .records()
            .unwrap()
            .into_iter()
            .filter_map(|record| match record {
                Record::Event(event) => match *event {
                    Payload::Message(AnyMessage::NoteOn(note)) => Some(note.note()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(notes, [60]);
    }
}
