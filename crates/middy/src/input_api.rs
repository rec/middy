//! Typed input, background recording and serial callback delivery.
use super::{checked_deadline, invalid, report, Core};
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

/// A lazy input yielding decoded messages or a terminal error.
/// `raw()` selects unchanged packets. `items()` includes stream diagnostics.
/// By default it follows all visible ports of the selected backend/encoding,
/// including ports connected later. with_port filters names/patterns;
/// connect selects one discovery snapshot.
/// Callbacks and attached recording use the same bounded background dispatcher.
/// Raw input has no decoded recording or channel-filtering methods.
/// ```no_run
/// use middy::midi::Input;
/// for packet in Input::new().raw().unwrap() {
///     let packet = packet.unwrap();
///     println!("{:?}", packet.packet);
/// }
/// ```
/// ```compile_fail
/// use middy::midi::Input;
/// Input::new().raw().unwrap().with_channel(1);
/// ```
/// ```compile_fail
/// use middy::midi::Input;
/// Input::new().raw().unwrap().record(std::time::Duration::ZERO);
/// ```
/// ```compile_fail
/// use middy::midi::Input;
/// use std::path::Path;
/// Input::new().raw().unwrap().start_recording(Some(Path::new("rec.middy")), &Default::default());
/// ```
pub struct Input<T: Send + 'static = Payload> {
    core: Arc<Mutex<Core>>,
    next: Receive<T>,
    follow_item: FollowItem<T>,
    size: fn(&Item<T>) -> usize,
    callback: Option<Callback<T>>,
    pub(super) callback_mode: bool,
    dispatch: Option<Dispatch>,
    delivery: Arc<Delivery<T>>,
    stream: Option<String>,
    clock: Option<Clock>,
    iteration_finished: bool,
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
/// Access to an attached recording's status and captured records.
pub struct AttachedRecording(Arc<Recorder>);
impl AttachedRecording {
    pub fn records(&self) -> Option<Vec<Record>> {
        self.0.records()
    }
    pub fn take_records(&self) -> Option<Vec<Record>> {
        self.0.take_records()
    }
    pub fn failure(&self) -> Option<String> {
        self.0.failure()
    }
    pub fn pressure(&self) -> Option<crate::metrics::Pressure> {
        self.0.pressure()
    }
}
/// Attached recording controls, corresponding to Python start keywords.
#[derive(Clone, Debug)]
pub struct RecordingOptions {
    pub label: String,
    pub best_effort: bool,
    pub overwrite: bool,
    pub payload_limit: usize,
    pub descriptor_limit: usize,
    pub record_limit: usize,
    pub byte_limit: usize,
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
    /// Record independently of receive calls. None applies the record and byte limits to retained records;
    /// Some(path) uses a bounded background archive writer. Stop through the input
    /// to finalize diagnostics and detach while keeping the connection open.
    /// `best_effort`, `descriptor_limit`, and `overwrite` apply to path destinations.
    /// An existing file is replaced only if overwrite is enabled.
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
        self.stream()?;
        let (clock, stream) = {
            let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
            if core.closed {
                return Err(midi::Error::Closed);
            }
            if core.recording.is_some() {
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
            Recorder::memory_with_limits(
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
        if let Err(error) = attached {
            recorder.fail(error.to_string());
            if let Err(cleanup) = recorder.stop(Duration::from_secs(5)) {
                report(&cleanup);
            }
            return Err(error);
        }
        if let Err(error) = self.start_dispatch() {
            recorder.fail(error.to_string());
            if let Err(cleanup) = finish_recording(&self.core, Duration::from_secs(5)) {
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
            stream: None,
            clock: None,
            iteration_finished: false,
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
    /// Follow all ports matching any name substring or case-sensitive shell pattern.
    /// Accepts one string or an iterable of strings. New matches connect automatically;
    /// an empty collection selects no ports. Empty strings are invalid.
    /// Omitting this option follows all inputs. Use connect(&port) to open
    /// one endpoint from a discovery snapshot.
    pub fn with_port<K>(mut self, patterns: impl PortPatterns<K>) -> midi::Result<Self> {
        let core = self.take_core()?.with_port(patterns.into_patterns())?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
    pub fn with_subprocess(mut self, enabled: bool) -> midi::Result<Self> {
        let core = self.take_core()?.with_subprocess(enabled)?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
    pub fn with_subprocess_options(
        mut self,
        options: transport::subprocess::SubprocessOptions,
    ) -> midi::Result<Self> {
        let core = self.take_core()?.with_subprocess_options(options)?;
        self.core = Arc::new(Mutex::new(core));
        Ok(self)
    }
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
    pub fn ports(&mut self) -> midi::Result<Vec<Port>> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        self.core.lock().unwrap_or_else(|p| p.into_inner()).ports()
    }
    /// Begin following all inputs matching the configured port patterns.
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
        core.stream.is_none() || core.all_diagnostics.is_some()
    }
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
    pub fn stream(&mut self) -> midi::Result<&str> {
        if self.stream.is_none() {
            self.configure_follow_callback();
            {
                let mut core = self.core.lock().unwrap_or_else(|p| p.into_inner());
                if core.stream.is_none() {
                    transport::ensure_control_thread().map_err(midi::Error::Transport)?;
                    core.stream()?;
                }
            }
            self.cache_metadata();
            if !self.closed() {
                self.start_dispatch()?;
            }
        }
        Ok(self.stream.as_deref().expect("opened stream"))
    }
    pub fn clock(&mut self) -> midi::Result<&Clock> {
        self.stream()?;
        Ok(self.clock.as_ref().expect("opened clock"))
    }
    pub fn dropped_packets(&self) -> u64 {
        self.core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .dropped_packets()
    }
    /// Host ingress activity, independent of channel filters and consumers.
    pub fn last_packet_time(&self) -> Option<Instant> {
        let core = self.core.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(connection) = &core.all_connection {
            return connection.diagnostics().last_packet_time();
        }
        let value = core
            .queue
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .last_packet_time;
        value
    }
    pub fn recording_report(&self) -> Option<RecordingReport> {
        self.core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .recording_report
            .clone()
    }
    /// Timeout retains the stopping handle; retry to obtain the final report.
    pub fn stop_recording(&mut self, timeout: Duration) -> midi::Result<RecordingReport> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
        finish_recording(&self.core, timeout)?
            .ok_or_else(|| invalid("no recording is attached").into())
    }
    pub fn check_health(&self) -> midi::Result<()> {
        if let Some(error) = self.failure() {
            return Err(midi::Error::Shared(error));
        }
        if self.closed() {
            return Err(midi::Error::Closed);
        }
        self.core
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .check_health()
    }
    /// None denotes timeout only. Cancellation consumes nothing and leaves input usable.
    pub fn receive(
        &mut self,
        timeout: Option<Duration>,
        cancel: Option<&Cancellation>,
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
                // Recheck cancellation before consuming: put an observed item back.
                if cancel.is_some_and(Cancellation::cancelled) {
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
                    return Err(midi::Error::Cancelled);
                }
                // A cancelled direct poll may have retained an item on an earlier call.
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
    /// Iterate over messages and stream diagnostics, ending after a terminal error.
    pub fn items(&mut self) -> InputItems<'_, T> {
        InputItems {
            input: self,
            finished: false,
        }
    }
    pub fn close(&mut self) -> midi::Result<()> {
        transport::ensure_control_thread().map_err(midi::Error::Transport)?;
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
                        attachment.recorder.fail(error.to_string());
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
                attachment.recorder.fail(error.to_string());
            }
            add_cleanup_error(&mut failure, self.retain(error));
        }
        if !finalized {
            match finish_recording(&self.core, Duration::from_secs(5)) {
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
                        if state.packets.is_empty() {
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
                        a.recorder.fail(failure.to_string());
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
                    attachment.recorder.fail(error.to_string());
                }
            }
            match finish_recording(&core, Duration::from_secs(5)) {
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
fn finish_recording(
    core: &Arc<Mutex<Core>>,
    timeout: Duration,
) -> midi::Result<Option<RecordingReport>> {
    checked_deadline(timeout, "timeout")?;
    let recorder = {
        let mut core = core.lock().unwrap_or_else(|p| p.into_inner());
        core.stop_recording_admission()
    };
    let Some(recorder) = recorder else {
        return Ok(None);
    };
    let report = recorder.stop(timeout)?;
    let mut core = core.lock().unwrap_or_else(|p| p.into_inner());
    if core
        .recording
        .as_ref()
        .is_some_and(|attachment| Arc::ptr_eq(&attachment.recorder, &recorder))
    {
        core.recording_report = Some(report.clone());
        core.recording = None;
    }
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
