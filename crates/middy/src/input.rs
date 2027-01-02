//! Lazy MIDI input, caller-thread decoding and scoped native ownership.
use crate::events::{self, Clock, Payload};
use crate::live::{Decoder, DiagnosticKind, Item};
use crate::output::transport_error;
use crate::transport::all::AllItem;
use crate::transport::{self, Packet, Port};
use inbox::{RoutingInbox, RECEIVE_OVERFLOW};
use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
#[doc(hidden)]
#[path = "input_inbox.rs"]
pub(crate) mod inbox;
#[path = "input_recording.rs"]
mod recording;
pub use recording::Recording;
#[path = "input_api.rs"]
mod api;
pub(crate) use api::ready_batches;
pub use api::{AttachedRecording, Input, InputItems, PortPatterns, RecordingOptions};

/// Iterate over all current and subsequently connected inputs.
/// No native client is created until discovery or receiving. Drop closes input.
/// Use `items` to receive diagnostics as well as messages and terminal errors.
///
/// ```no_run
/// use middy::midi::Input;
/// for message in Input::new() {
///     println!("{message:?}");
/// }
/// ```
pub(super) struct Core {
    all_connection: Option<transport::all::AllInputConnection>,
    all_diagnostics: Option<transport::all::AllDiagnostics>,
    all_queue: Arc<(Mutex<AllQueue>, Condvar)>,
    all_callback: Option<AllCallback>,
    options: transport::InputOptions,
    run_in_subprocess: bool,
    subprocess_options: transport::subprocess::SubprocessOptions,
    port: Option<Vec<String>>,
    channels: Option<u32>,
    sysex_limit: usize,
    event_limit: usize,
    receive_limits_explicit: bool,
    dispatching: bool,
    queue: Arc<Queue>,
    client: Option<transport::Input>,
    connection: Option<transport::InputConnection>,
    decoder: Option<Decoder>,
    clock: Option<Clock>,
    stream: Option<String>,
    pending: VecDeque<io::Result<Item>>,
    pending_bytes: usize,
    event_overflow: bool,
    reported_loss: u64,
    expected: u64,
    closed: bool,
    raw: bool,
    native_dropped: u64,
    last_packet_time: Option<Instant>,
    raw_pending: VecDeque<io::Result<Item<events::ReceivedPacket>>>,
    recording: Option<recording::Attachment>,
}

type AllCallback = Box<dyn FnMut(AllItem) -> transport::Result<()> + Send>;

/// Borrowed input iteration that retains decoding diagnostics and terminal errors.
#[cfg(test)]
struct CoreItems<'a> {
    input: &'a mut Core,
}
impl Default for Core {
    fn default() -> Self {
        Self::new()
    }
}
impl Core {
    fn open_all(&mut self) -> io::Result<()> {
        self.client()?;
        let stream = events::fresh_identity("input")?;
        let queue = Arc::clone(&self.all_queue);
        let (events, bytes) = (self.event_limit, self.queue.byte_limit);
        let channels = self.channels;
        let mut callback = self.all_callback.take();
        let connection = self
            .client
            .take()
            .expect("initialized input")
            .connect_all(
                stream.clone(),
                self.sysex_limit,
                self.raw,
                self.run_in_subprocess
                    .then(|| self.subprocess_options.clone()),
                self.port.clone(),
                move |item| {
                    let selection = match (channels, &item) {
                        (Some(mask), transport::all::AllItem::Decoded(Item::Message(message))) => {
                            channel_selected(mask, message)
                        }
                        _ => Ok(true),
                    };
                    if matches!(selection, Ok(false)) {
                        return;
                    }
                    let size = all_size(&item);
                    let mut state = queue.0.lock().unwrap_or_else(|p| p.into_inner());
                    if state.failure.is_some() {
                        return;
                    }
                    if let Err(error) = selection {
                        state.failure = Some(transport::Error::Invalid(error.to_string()));
                        queue.1.notify_all();
                        return;
                    }
                    if let AllItem::Decoded(Item::Diagnostic(diagnostic)) = &item {
                        if diagnostic.kind == DiagnosticKind::Loss {
                            state.reported_loss =
                                state.reported_loss.saturating_add(diagnostic.lost);
                        }
                    }
                    if let (Some(recording), AllItem::Decoded(item)) = (&state.recording, &item) {
                        recording.record(item);
                    }
                    if let Some(callback) = &mut callback {
                        drop(state);
                        if let Err(error) = callback(item) {
                            let mut state = queue.0.lock().unwrap_or_else(|p| p.into_inner());
                            state.failure.get_or_insert(error);
                            queue.1.notify_all();
                        }
                        return;
                    }
                    if state.receive_overflow {
                        return;
                    }
                    if state.items.len() >= events || size > bytes.saturating_sub(state.bytes) {
                        state.receive_overflow = true;
                        queue.1.notify_all();
                        return;
                    }
                    #[cfg(all(feature = "routing-trace", target_os = "macos"))]
                    if matches!(&item, AllItem::Decoded(Item::Message(_))) {
                        crate::routing_trace::queued(1);
                    }
                    state.bytes += size;
                    state.items.push_back(item);
                    queue.1.notify_all();
                },
            )
            .map_err(transport_error)?;
        let native_clock = connection.clock();
        let enabled = native_clock.mode == transport::TimestampMode::Absolute;
        self.clock = Some(
            Clock::new(
                format!("{stream}/clock"),
                1,
                1_000_000_000,
                if enabled {
                    "backend_absolute"
                } else {
                    "disabled"
                }
                .into(),
                None,
            )?
            .with_transport(native_clock.backend, native_clock.mode),
        );
        self.decoder = Some(Decoder::new(
            stream.clone(),
            self.options.encoding,
            self.sysex_limit,
        )?);
        self.stream = Some(stream);
        self.all_diagnostics = Some(connection.diagnostics());
        self.all_connection = Some(connection);
        Ok(())
    }
    fn next_all(&mut self, deadline: Option<Instant>) -> Option<io::Result<AllItem>> {
        loop {
            {
                let mut state = self.all_queue.0.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(item) = state.items.pop_front() {
                    #[cfg(all(feature = "routing-trace", target_os = "macos"))]
                    if matches!(&item, AllItem::Decoded(Item::Message(_))) {
                        crate::routing_trace::dequeued();
                    }
                    state.bytes -= all_size(&item);
                    return Some(Ok(item));
                }
                if let Some(error) = &state.failure {
                    return Some(Err(crate::midi::Error::Transport(error.clone()).into()));
                }
                if state.receive_overflow {
                    return Some(Err(event_overflow().into()));
                }
            }
            if let Err(error) = self.check_health() {
                return Some(Err(error.into()));
            }
            if self.closed || deadline.is_some_and(|d| Instant::now() >= d) {
                return None;
            }
            let state = self.all_queue.0.lock().unwrap_or_else(|p| p.into_inner());
            if !state.items.is_empty() || state.failure.is_some() || state.receive_overflow {
                continue;
            }
            let wait = deadline.map_or(Duration::from_millis(50), |d| {
                d.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50))
            });
            drop(
                self.all_queue
                    .1
                    .wait_timeout(state, wait)
                    .unwrap_or_else(|p| p.into_inner()),
            );
        }
    }
    pub fn new() -> Self {
        Self {
            all_connection: None,
            all_diagnostics: None,
            all_queue: Arc::new((
                Mutex::new(AllQueue {
                    items: VecDeque::new(),
                    bytes: 0,
                    failure: None,
                    receive_overflow: false,
                    recording: None,
                    reported_loss: 0,
                }),
                Condvar::new(),
            )),
            all_callback: None,
            options: transport::InputOptions::default(),
            run_in_subprocess: false,
            subprocess_options: Default::default(),
            port: None,
            channels: None,
            sysex_limit: crate::midi1::Decoder::DEFAULT_SYSEX_LIMIT,
            event_limit: 128,
            receive_limits_explicit: false,
            dispatching: false,
            queue: Arc::new(Queue::new(128, 8 * 1024 * 1024)),
            client: None,
            connection: None,
            decoder: None,
            clock: None,
            stream: None,
            pending: VecDeque::new(),
            pending_bytes: 0,
            event_overflow: false,
            reported_loss: 0,
            expected: 0,
            closed: false,
            raw: false,
            native_dropped: 0,
            last_packet_time: None,
            raw_pending: VecDeque::new(),
            recording: None,
        }
    }
    pub fn with_channel(self, channel: i64) -> crate::midi::Result<Self> {
        self.with_channels([Some(channel)])
    }
    /// Select exact channels; None selects messages without a channel.
    /// An empty selection excludes all messages. Diagnostics are never filtered.
    pub fn with_channels(
        mut self,
        channels: impl IntoIterator<Item = Option<i64>>,
    ) -> crate::midi::Result<Self> {
        if self.connection.is_some() || self.all_connection.is_some() || self.closed {
            return Err(invalid("configure channels before connection").into());
        }
        let mut mask = 0;
        for channel in channels {
            let bit = match channel {
                Some(channel) if (1..=16).contains(&channel) => channel - 1,
                Some(_) => return Err(invalid("channel must be in 1..=16").into()),
                None => 16,
            };
            mask |= 1 << bit;
        }
        self.channels = Some(mask);
        Ok(self)
    }
    pub fn with_port(mut self, patterns: Vec<String>) -> crate::midi::Result<Self> {
        if self.connection.is_some() || self.all_connection.is_some() || self.closed {
            return Err(invalid("input is connected or closed").into());
        }
        if patterns.iter().any(String::is_empty) {
            return Err(invalid("port pattern must not be empty").into());
        }
        self.port = Some(patterns);
        Ok(self)
    }
    pub fn with_subprocess(mut self, enabled: bool) -> crate::midi::Result<Self> {
        if self.client.is_some()
            || self.connection.is_some()
            || self.all_connection.is_some()
            || self.closed
        {
            return Err(invalid("configure subprocess before discovery or connection").into());
        }
        self.run_in_subprocess = enabled;
        Ok(self)
    }
    pub fn with_subprocess_options(
        mut self,
        options: transport::subprocess::SubprocessOptions,
    ) -> crate::midi::Result<Self> {
        if self.client.is_some()
            || self.connection.is_some()
            || self.all_connection.is_some()
            || self.closed
        {
            return Err(invalid("configure subprocess before discovery or connection").into());
        }
        if options.timeout.is_zero()
            || std::time::Instant::now()
                .checked_add(options.timeout)
                .is_none()
        {
            return Err(invalid("worker timeout must be positive and representable").into());
        }
        self.subprocess_options = options;
        Ok(self)
    }
    pub fn with_transport(
        mut self,
        mut options: transport::InputOptions,
    ) -> crate::midi::Result<Self> {
        if self.client.is_some()
            || self.connection.is_some()
            || self.all_connection.is_some()
            || self.closed
        {
            return Err(invalid("configure transport before discovery or connection").into());
        }
        options
            .receive_limits()
            .map_err(crate::midi::Error::Transport)?;
        if self.receive_limits_explicit {
            options.packet_limit = self.queue.packet_limit;
            options.receive_byte_limit = self.queue.byte_limit;
        } else {
            self.queue = Arc::new(Queue::new(options.packet_limit, options.receive_byte_limit));
        }
        self.options = options;
        Ok(self)
    }
    /// Bound raw packet and filtered event queues separately, in items and bytes.
    pub fn with_receive_limits(
        mut self,
        packets: usize,
        events: usize,
        bytes: usize,
        sysex: usize,
    ) -> crate::midi::Result<Self> {
        if self.client.is_some()
            || self.connection.is_some()
            || self.all_connection.is_some()
            || self.closed
        {
            return Err(invalid("configure limits before discovery or connection").into());
        }
        if packets == 0 || events == 0 || bytes == 0 || sysex == 0 {
            return Err(invalid("receive limits must be positive").into());
        }
        self.queue = Arc::new(Queue::new(packets, bytes));
        self.options.packet_limit = packets;
        self.options.receive_byte_limit = bytes;
        self.event_limit = events;
        self.receive_limits_explicit = true;
        self.sysex_limit = sysex;
        Ok(self)
    }
    pub fn ports(&mut self) -> crate::midi::Result<Vec<Port>> {
        self.client()?
            .ports()
            .map_err(crate::midi::Error::Transport)
    }
    pub fn stream(&mut self) -> crate::midi::Result<&str> {
        if self.closed {
            return Err(invalid("input is closed").into());
        }
        self.open()?;
        Ok(self.stream.as_deref().expect("opened input stream"))
    }
    pub fn dropped_packets(&self) -> u64 {
        if let Some(connection) = &self.all_connection {
            return connection.dropped_packets();
        }
        let queued = self
            .queue
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .lost;
        queued.saturating_add(
            self.connection
                .as_ref()
                .map_or(self.native_dropped, |c| c.diagnostics().dropped_packets()),
        )
    }
    fn consumer_failure(&self) -> Option<crate::midi::Error> {
        if self.event_overflow {
            return Some(event_overflow());
        }
        let state = self.all_queue.0.lock().unwrap_or_else(|p| p.into_inner());
        state
            .failure
            .clone()
            .map(crate::midi::Error::Transport)
            .or_else(|| state.receive_overflow.then(event_overflow))
    }

    fn preserve_recording_after_receive_error(&self) -> bool {
        let state = self.all_queue.0.lock().unwrap_or_else(|p| p.into_inner());
        state.receive_overflow && state.failure.is_none() && state.recording.is_some()
    }

    fn worker_failure(&self) -> Option<crate::midi::Error> {
        self.all_connection
            .as_ref()
            .and_then(transport::all::AllInputConnection::worker_failure)
            .or_else(|| {
                self.connection
                    .as_ref()
                    .and_then(transport::InputConnection::worker_failure)
            })
            .or_else(|| {
                self.client
                    .as_ref()
                    .and_then(transport::Input::worker_failure)
            })
            .map(crate::midi::Error::Transport)
    }

    pub fn check_health(&self) -> crate::midi::Result<()> {
        if self.closed {
            return Err(invalid("input is closed").into());
        }
        if let Some(error) = self.worker_failure() {
            return Err(error);
        }
        self.check_connection_health()
    }

    fn check_connection_health(&self) -> crate::midi::Result<()> {
        if let Some(connection) = &self.connection {
            connection
                .check_health()
                .map_err(crate::midi::Error::Transport)?;
        }
        Ok(())
    }
    #[cfg(test)]
    fn items(&mut self) -> CoreItems<'_> {
        CoreItems { input: self }
    }
    /// Stop native delivery, drain accepted packets and finish partial decoding.
    /// Remaining messages/diagnostics can still be drained by either iterator.
    pub fn close(&mut self) -> crate::midi::Result<()> {
        if self.closed {
            return Ok(());
        }
        self.end_routing();
        self.closed = true;
        if let Some(connection) = self.all_connection.take() {
            let diagnostics = connection.diagnostics();
            let result = connection
                .close()
                .map(drop)
                .map_err(crate::midi::Error::Transport);
            self.native_dropped = diagnostics.dropped_packets();
            self.last_packet_time = diagnostics.last_packet_time();
            loop {
                let item = self
                    .all_queue
                    .0
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .items
                    .pop_front();
                match item {
                    Some(transport::all::AllItem::Decoded(item)) => self.accept_item(item),
                    Some(transport::all::AllItem::Raw(item, clock)) => {
                        self.push_raw(Self::raw_item(item, clock))
                    }
                    None => break,
                }
            }
            let mut state = self.all_queue.0.lock().unwrap_or_else(|p| p.into_inner());
            let failure = state.failure.clone();
            if let Some(recording) = state.recording.take() {
                if self.native_dropped > state.reported_loss {
                    recording.fail("known input loss at recording/close boundary".into());
                }
                if let Err(error) = &result {
                    recording.fail(error.to_string());
                }
                if let Some(error) = &failure {
                    recording.fail(error.to_string());
                }
            }
            drop(state);
            self.seal_closed_recording();
            if let Some(error) = failure {
                return Err(crate::midi::Error::Transport(error));
            }
            return result;
        }
        let mut lost = 0;
        let result = if let Some(connection) = self.connection.take() {
            let diagnostics = connection.diagnostics();
            let result = connection.close().map(drop).map_err(transport_error);
            lost = diagnostics.dropped_packets();
            self.native_dropped = lost;
            self.last_packet_time = diagnostics.last_packet_time();
            result
        } else {
            Ok(())
        };
        self.client = None;
        let (packets, cutoff) = {
            let mut state = self.queue.state.lock().unwrap_or_else(|p| p.into_inner());
            state.closed = true;
            lost = lost.saturating_add(state.lost);
            state.bytes = 0;
            (std::mem::take(&mut state.packets), state.cutoff.take())
        };
        self.queue.changed.notify_all();
        let mut packets = packets.into_iter();
        if let Some(recording::Boundary::Ready { remaining, lost }) = cutoff {
            for packet in packets.by_ref().take(remaining) {
                self.decode(packet);
            }
            self.finish_boundary(lost);
        }
        for packet in packets {
            if self.raw {
                self.raw_packet(packet);
            } else {
                self.decode(packet);
            }
        }
        if self.raw {
            if lost > self.reported_loss {
                let diagnostic = self.raw_loss(
                    lost - self.reported_loss,
                    "packets dropped before input closed",
                );
                self.push_raw(Item::Diagnostic(diagnostic));
                self.reported_loss = lost;
            }
            return result.map_err(crate::midi::Error::from);
        }
        let mut final_items = Vec::new();
        if let Some(decoder) = self.decoder.as_mut() {
            if lost > self.reported_loss {
                final_items.push(decoder.loss(
                    lost - self.reported_loss,
                    "packets dropped before input closed".into(),
                ));
                self.reported_loss = lost;
            }
            final_items.extend(decoder.finish());
        }
        for item in final_items {
            self.accept_item(item);
        }
        if let (Some(attachment), Err(error)) = (&self.recording, &result) {
            attachment.fail(error.to_string());
        }
        self.seal_closed_recording();
        result.map_err(crate::midi::Error::from)
    }
    fn client(&mut self) -> io::Result<&transport::Input> {
        if self.closed || self.connection.is_some() || self.all_connection.is_some() {
            return Err(invalid("input is connected or closed"));
        }
        if self.client.is_none() {
            self.client = Some(
                if self.run_in_subprocess {
                    transport::Input::new_subprocess(self.options, self.subprocess_options.clone())
                } else {
                    transport::Input::new(self.options)
                }
                .map_err(|e| io::Error::from(crate::midi::Error::Init(e)))?,
            );
        }
        Ok(self.client.as_ref().expect("initialized input"))
    }
    fn open_connection(&mut self, port: Option<&Port>, name: &str) -> io::Result<()> {
        self.client()?;
        let stream = events::fresh_identity("input")?;
        let decoder = Decoder::new(stream.clone(), self.options.encoding, self.sysex_limit)?;
        let queue = self.queue.clone();
        let client = self.client.take().expect("initialized input");
        let callback = move |packet: transport::ReceivedPacket| {
            queue.push(Ingress {
                packet: packet.packet,
                sequence: packet.sequence,
                timestamp: packet.timestamp_ns,
            })
        };
        let connection = match port {
            Some(port) => client.connect(port, callback),
            None => client.create_virtual(name, callback),
        }
        .map_err(|e| io::Error::from(crate::midi::Error::Connect(e)))?;
        let native_clock = connection.clock();
        let enabled = native_clock.mode == transport::TimestampMode::Absolute;
        self.clock = Some(
            Clock::new(
                events::fresh_identity("input-clock")?,
                1,
                1_000_000_000,
                if enabled {
                    "backend_absolute"
                } else {
                    "disabled"
                }
                .into(),
                None,
            )?
            .with_transport(native_clock.backend, native_clock.mode),
        );
        let port_info = crate::events::PortInfo::new(
            port.map_or(name, Port::name).into(),
            native_clock.backend,
            port.map_or(0, Port::backend_id),
        )?;
        self.decoder = Some(decoder.with_port(port_info));
        self.stream = Some(stream);
        self.connection = Some(connection);
        Ok(())
    }
    fn open(&mut self) -> io::Result<()> {
        if self.decoder.is_none() && !self.closed {
            self.open_all()?;
        }
        Ok(())
    }

    fn begin_routing(&mut self) -> Option<Arc<RoutingInbox<RoutingFailure>>> {
        if self.closed
            || self.dispatching
            || self.raw
            || self.run_in_subprocess
            || self.all_connection.is_some()
            || self.options.encoding != transport::Encoding::Midi1Bytes
            || self.recording.is_some()
            || self.event_overflow
            || !self.pending.is_empty()
        {
            return None;
        }
        let clock = self.clock.clone()?;
        let mut state = self.queue.state.lock().unwrap_or_else(|p| p.into_inner());
        let native_dropped = self.connection.as_ref().map_or(
            self.native_dropped,
            transport::InputConnection::dropped_packets,
        );
        // The ordinary consumer still owns any packet, loss or cutoff already
        // queued at the boundary. An idle ingress can switch without reordering.
        if !state.packets.is_empty()
            || state.cutoff.is_some()
            || state.next_sequence > self.expected
            || state.lost.saturating_add(native_dropped) > self.reported_loss
        {
            return None;
        }
        let decoder = self.decoder.take()?;
        let inbox = Arc::new(RoutingInbox::new(self.event_limit, self.queue.byte_limit));
        state.routing = Some(RoutingIngress {
            inbox: Arc::clone(&inbox),
            decoder,
            clock,
            channels: self.channels,
            expected: self.expected,
            reported_loss: self.reported_loss,
        });
        Some(inbox)
    }

    fn end_routing(&mut self) {
        let routing = self
            .queue
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .routing
            .take();
        let Some(routing) = routing else {
            return;
        };
        self.decoder = Some(routing.decoder);
        self.expected = routing.expected;
        self.reported_loss = routing.reported_loss;
        let (items, _, failure) = routing.inbox.finish();
        for item in items {
            self.pending_bytes += decoded_size(&item);
            self.pending.push_back(Ok(item));
        }
        match failure {
            Some(RoutingFailure::Overflow) => {
                self.event_overflow = true;
                self.pending.push_back(Err(event_overflow().into()));
            }
            Some(RoutingFailure::Decode(error)) => self.pending.push_back(Err(error)),
            None => {}
        }
    }

    fn decode(&mut self, packet: Ingress) {
        self.expected = packet.sequence.saturating_add(1);
        let result = self
            .decoder
            .as_mut()
            .expect("connected decoder")
            .feed_parts(
                &packet.packet,
                self.clock.as_ref().expect("connected clock"),
                packet.timestamp,
                Some(packet.sequence),
            );
        match result {
            Ok(items) => {
                for item in items {
                    if let Item::Diagnostic(d) = &item {
                        if d.kind == DiagnosticKind::Loss {
                            self.reported_loss = self.reported_loss.saturating_add(d.lost);
                        }
                    }
                    self.accept_item(item);
                }
            }
            Err(error) => {
                if let Some(attachment) = &self.recording {
                    attachment.fail(error.to_string());
                }
                self.pending.push_back(Err(error));
            }
        }
    }
    fn accept_item(&mut self, item: Item) {
        if let (false, Some(mask), Item::Message(message)) =
            (self.all_diagnostics.is_some(), self.channels, &item)
        {
            match channel_selected(mask, message) {
                Ok(false) => return,
                Err(error) => {
                    self.pending.push_back(Err(error));
                    return;
                }
                _ => {}
            }
        }
        if self.all_diagnostics.is_none() {
            self.record_item(&item);
        }
        match self.admit_event(self.pending.len(), decoded_size(&item)) {
            Ok(true) => self.pending.push_back(Ok(item)),
            Ok(false) => {}
            Err(error) => self.pending.push_back(Err(error)),
        }
    }

    fn admit_event(&mut self, count: usize, size: usize) -> io::Result<bool> {
        if self.dispatching {
            return Ok(true);
        }
        if self.event_overflow {
            return Ok(false);
        }
        if count >= self.event_limit
            || size > self.queue.byte_limit.saturating_sub(self.pending_bytes)
        {
            self.event_overflow = true;
            return Err(event_overflow().into());
        }
        self.pending_bytes += size;
        Ok(true)
    }

    fn push_raw(&mut self, item: Item<events::ReceivedPacket>) {
        match self.admit_event(self.raw_pending.len(), raw_size(&item)) {
            Ok(true) => self.raw_pending.push_back(Ok(item)),
            Ok(false) => {}
            Err(error) => self.raw_pending.push_back(Err(error)),
        }
    }
    fn admit_buffered_packets(&mut self) {
        if self.dispatching || self.closed || self.event_overflow {
            return;
        }
        let packets = {
            let mut queue = self.queue.state.lock().unwrap_or_else(|p| p.into_inner());
            queue.bytes = 0;
            std::mem::take(&mut queue.packets)
        };
        for packet in packets {
            if self.raw {
                self.raw_packet(packet);
            } else {
                self.decode(packet);
            }
        }
    }
    fn raw_loss(&self, lost: u64, reason: &str) -> crate::live::Diagnostic {
        crate::live::Diagnostic {
            stream: self.stream.clone().expect("opened stream"),
            packet: self.expected,
            kind: DiagnosticKind::Loss,
            lost,
            reason: reason.into(),
        }
    }
    fn raw_item(
        item: Item<transport::ReceivedPacket>,
        clock: Clock,
    ) -> Item<events::ReceivedPacket> {
        match item {
            Item::Diagnostic(d) => Item::Diagnostic(d),
            Item::Message(packet) => Item::Message(Box::new(events::ReceivedPacket {
                packet: packet.packet,
                sequence: Some(packet.sequence),
                timestamp_ns: packet.timestamp_ns,
                clock,
            })),
        }
    }
    fn raw_packet(&mut self, packet: Ingress) {
        if packet.sequence > self.expected {
            let lost = packet.sequence - self.expected;
            self.reported_loss = self.reported_loss.saturating_add(lost);
            let diagnostic = self.raw_loss(lost, "receive queue dropped packets");
            self.push_raw(Item::Diagnostic(diagnostic));
        }
        self.expected = packet.sequence.saturating_add(1);
        self.push_raw(Item::Message(Box::new(events::ReceivedPacket {
            packet: packet.packet,
            sequence: Some(packet.sequence),
            timestamp_ns: packet.timestamp,
            clock: self.clock.clone().expect("opened clock"),
        })));
    }
    fn next_raw(
        &mut self,
        deadline: Option<Instant>,
    ) -> Option<io::Result<Item<events::ReceivedPacket>>> {
        if let Err(error) = self.open() {
            return Some(Err(error));
        }
        if self.all_connection.is_some() {
            return self.next_all(deadline).map(|r| {
                r.and_then(|item| match item {
                    transport::all::AllItem::Raw(item, clock) => Ok(Self::raw_item(item, clock)),
                    _ => Err(invalid("decoded event in raw input")),
                })
            });
        }
        loop {
            self.admit_buffered_packets();
            if let Some(item) = self.raw_pending.pop_front() {
                if let Ok(value) = &item {
                    self.pending_bytes = self.pending_bytes.saturating_sub(raw_size(value));
                }
                return Some(item);
            }
            match self.next_ingress(deadline)? {
                Ok(IngressItem::Packet(packet)) => self.raw_packet(packet),
                Ok(IngressItem::Loss(diagnostic)) => return Some(Ok(Item::Diagnostic(diagnostic))),
                Ok(IngressItem::RecordingBoundary(_)) => unreachable!("raw input recording"),
                Err(error) => return Some(Err(error)),
            }
        }
    }
    fn next_item(&mut self, deadline: Option<Instant>) -> Option<io::Result<Item>> {
        if let Err(error) = self.open() {
            let _ = self.close();
            return Some(Err(error));
        }
        loop {
            self.admit_buffered_packets();
            if let Some(item) = self.pending.pop_front() {
                if item.is_err() {
                    let _ = self.close();
                    self.pending.clear();
                    self.pending_bytes = 0;
                    return Some(item);
                }
                if let Ok(value) = &item {
                    self.pending_bytes = self.pending_bytes.saturating_sub(decoded_size(value));
                }
                return Some(item);
            }
            if self.all_connection.is_some() {
                match self.next_all(deadline)? {
                    Ok(transport::all::AllItem::Decoded(item)) => self.accept_item(item),
                    Ok(_) => return Some(Err(invalid("raw event in decoded input"))),
                    Err(error) => {
                        if !self.preserve_recording_after_receive_error() {
                            let _ = self.close();
                        }
                        return Some(Err(error));
                    }
                }
                continue;
            }
            match self.next_ingress(deadline)? {
                Ok(IngressItem::Packet(packet)) => self.decode(packet),
                Ok(IngressItem::RecordingBoundary(lost)) => self.finish_boundary(lost),
                Ok(IngressItem::Loss(diagnostic)) => {
                    let decoder = self.decoder.as_mut().expect("opened decoder");
                    decoder.loss(diagnostic.lost, diagnostic.reason.clone());
                    decoder.begin_at(self.expected);
                    let item = Item::Diagnostic(diagnostic);
                    self.record_item(&item);
                    return Some(Ok(item));
                }
                Err(error) => {
                    let _ = self.close();
                    self.pending.push_back(Err(error));
                }
            }
        }
    }
    fn next_ingress(&mut self, deadline: Option<Instant>) -> Option<io::Result<IngressItem>> {
        loop {
            if self.closed {
                return None;
            }
            let mut state = self.queue.state.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(lost) = state.completed_cutoff() {
                return Some(Ok(IngressItem::RecordingBoundary(lost)));
            }
            if let Some(packet) = state.packets.pop_front() {
                state.bytes -= packet.size();
                if let Some(recording::Boundary::Ready { remaining, .. }) = &mut state.cutoff {
                    *remaining -= 1;
                }
                return Some(Ok(IngressItem::Packet(packet)));
            }
            if state.cutoff.is_none() && state.next_sequence > self.expected {
                let next = state.next_sequence;
                drop(state);
                let diagnostic =
                    self.raw_loss(next - self.expected, "receive queue dropped packets");
                self.reported_loss = self.reported_loss.saturating_add(diagnostic.lost);
                self.expected = next;
                return Some(Ok(IngressItem::Loss(diagnostic)));
            }
            drop(state);
            let total = self.dropped_packets();
            if let Err(error) = self.check_health() {
                return Some(Err(error.into()));
            }
            let state = self.queue.state.lock().unwrap_or_else(|p| p.into_inner());
            if !state.packets.is_empty()
                || matches!(state.cutoff, Some(recording::Boundary::Ready { .. }))
            {
                continue;
            }
            if state.cutoff.is_none() && total > self.reported_loss {
                drop(state);
                let diagnostic =
                    self.raw_loss(total - self.reported_loss, "native receive dropped packets");
                self.expected = self.expected.saturating_add(diagnostic.lost);
                self.reported_loss = total;
                return Some(Ok(IngressItem::Loss(diagnostic)));
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return None;
            }
            let wait = deadline.map_or(Duration::from_millis(50), |d| {
                d.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50))
            });
            drop(
                self.queue
                    .changed
                    .wait_timeout(state, wait)
                    .unwrap_or_else(|p| p.into_inner()),
            );
        }
    }

    fn seal_empty_recording_boundary(&mut self) {
        let lost = self
            .queue
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .completed_cutoff();
        if let Some(lost) = lost {
            self.finish_boundary(lost);
        }
    }
}
struct AllQueue {
    items: VecDeque<transport::all::AllItem>,
    bytes: usize,
    failure: Option<transport::Error>,
    receive_overflow: bool,
    recording: Option<recording::Attachment>,
    reported_loss: u64,
}
fn channel_selected(mask: u32, message: &Payload) -> io::Result<bool> {
    let channel = crate::routing::classify(message)?.channel;
    Ok(mask & (1 << channel.map_or(16, |c| c - 1)) != 0)
}
fn event_overflow() -> crate::midi::Error {
    crate::midi::Error::Transport(transport::Error::Resource(RECEIVE_OVERFLOW.into()))
}
pub(crate) fn decoded_size(item: &Item) -> usize {
    match item {
        Item::Message(message) => match message.as_ref() {
            Payload::Message(message) => message.encoded_len(),
            Payload::Ump(message) => crate::ump::encode(message).map_or(16, |w| w.len() * 4),
            Payload::Command(_) => 64,
        },
        Item::Diagnostic(_) => 0,
    }
}
fn raw_size(item: &Item<events::ReceivedPacket>) -> usize {
    match item {
        Item::Message(packet) => packet_size(&packet.packet),
        Item::Diagnostic(_) => 0,
    }
}
fn all_size(item: &transport::all::AllItem) -> usize {
    match item {
        transport::all::AllItem::Decoded(item) => decoded_size(item),
        transport::all::AllItem::Raw(Item::Message(packet), _) => packet_size(&packet.packet),
        transport::all::AllItem::Raw(Item::Diagnostic(_), _) => 0,
    }
}
fn packet_size(packet: &Packet) -> usize {
    match packet {
        Packet::Bytes(v) => v.len(),
        Packet::Ump(v) => v.len() * 4,
    }
}
#[cfg(test)]
impl Iterator for CoreItems<'_> {
    type Item = crate::midi::Result<Item>;
    fn next(&mut self) -> Option<Self::Item> {
        self.input
            .next_item(None)
            .map(|r| r.map_err(crate::midi::Error::from))
    }
}
impl Drop for Core {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            report(&error);
        }
        for item in self.pending.drain(..) {
            match item {
                Ok(Item::Diagnostic(diagnostic)) => {
                    let _ = writeln!(io::stderr().lock(), "middy: {diagnostic:?}");
                }
                Err(error) => report(&error),
                _ => {}
            }
        }
    }
}
enum IngressItem {
    Packet(Ingress),
    Loss(crate::live::Diagnostic),
    RecordingBoundary(u64),
}
struct Ingress {
    packet: Packet,
    sequence: u64,
    timestamp: Option<i64>,
}
impl Ingress {
    fn size(&self) -> usize {
        packet_size(&self.packet)
    }
}
struct Queue {
    state: Mutex<QueueState>,
    changed: Condvar,
    packet_limit: usize,
    byte_limit: usize,
}
#[derive(Default)]
struct QueueState {
    packets: VecDeque<Ingress>,
    bytes: usize,
    lost: u64,
    closed: bool,
    next_sequence: u64,
    cutoff: Option<recording::Boundary>,
    routing: Option<RoutingIngress>,
}
impl QueueState {
    fn completed_cutoff(&mut self) -> Option<u64> {
        if let Some(recording::Boundary::Ready { remaining: 0, lost }) = self.cutoff {
            self.cutoff = None;
            Some(lost)
        } else {
            None
        }
    }
}
impl Queue {
    fn new(packet_limit: usize, byte_limit: usize) -> Self {
        Self {
            state: Mutex::new(QueueState::default()),
            changed: Condvar::new(),
            packet_limit,
            byte_limit,
        }
    }
    fn push(&self, packet: Ingress) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.closed {
            return;
        }
        state.next_sequence = packet.sequence.saturating_add(1);
        if let Some(routing) = &mut state.routing {
            routing.decode(packet);
            return;
        }
        let size = packet.size();
        if state.packets.len() == self.packet_limit || size > self.byte_limit - state.bytes {
            state.lost = state.lost.saturating_add(1);
        } else {
            state.bytes += size;
            state.packets.push_back(packet);
        }
        self.changed.notify_one();
    }
}
struct RoutingIngress {
    inbox: Arc<RoutingInbox<RoutingFailure>>,
    decoder: Decoder,
    clock: Clock,
    channels: Option<u32>,
    expected: u64,
    reported_loss: u64,
}

enum RoutingFailure {
    Overflow,
    Decode(io::Error),
}

impl RoutingIngress {
    fn decode(&mut self, packet: Ingress) {
        self.expected = packet.sequence.saturating_add(1);
        let items = match self.decoder.feed_parts(
            &packet.packet,
            &self.clock,
            packet.timestamp,
            Some(packet.sequence),
        ) {
            Ok(items) => items,
            Err(error) => {
                self.inbox.fail(RoutingFailure::Decode(error));
                return;
            }
        };
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        crate::routing_trace::decoded(
            items
                .iter()
                .filter(|i| matches!(i, Item::Message(_)))
                .count(),
        );
        for item in &items {
            if let Item::Diagnostic(diagnostic) = item {
                if diagnostic.kind == DiagnosticKind::Loss {
                    self.reported_loss = self.reported_loss.saturating_add(diagnostic.lost);
                }
            }
        }
        let channels = self.channels;
        self.inbox.push(
            items.into_iter().filter(|item| match (channels, item) {
                (Some(mask), Item::Message(message)) => {
                    channel_selected(mask, message).expect("decoded MIDI 1 channel")
                }
                _ => true,
            }),
            || RoutingFailure::Overflow,
        );
    }
}
fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}
pub(crate) fn checked_deadline(duration: Duration, parameter: &str) -> io::Result<Instant> {
    Instant::now()
        .checked_add(duration)
        .ok_or_else(|| invalid(&format!("{parameter} exceeds clock range")))
}
fn report(error: &impl std::fmt::Display) {
    let _ = writeln!(io::stderr().lock(), "middy: {error}");
}

#[cfg(test)]
mod tests {
    use super::inbox::RoutingRead;
    use super::*;
    use crate::archive::Record;
    use crate::messages::{AnyMessage, Message, PrimitiveMessage};

    fn input(encoding: transport::Encoding) -> Core {
        let mut input = Core::new();
        input.options.encoding = encoding;
        input.decoder = Some(Decoder::new("keyboard".into(), encoding, 1024).unwrap());
        input.stream = Some("keyboard".into());
        input.clock =
            Some(Clock::new("test-clock".into(), 1, 1_000_000_000, "test".into(), None).unwrap());
        input
    }
    fn packet(sequence: u64, bytes: &[u8]) -> Ingress {
        Ingress {
            packet: Packet::Bytes(bytes.to_vec()),
            sequence,
            timestamp: Some(sequence as i64 * 100),
        }
    }

    #[test]
    fn routing_handoff_preserves_packet_framing_and_the_unread_tail() {
        let mut input = input(transport::Encoding::Midi1Bytes);
        input.queue.push(packet(0, &[0x90, 60]));
        assert!(input.begin_routing().is_none());
        assert!(input.next_item(Some(Instant::now())).is_none());

        let inbox = input.begin_routing().unwrap();
        input.queue.push(packet(1, &[90, 0xf0, 0x7d, 0x01]));
        let RoutingRead::Item(Item::Message(note)) = inbox.next(Duration::ZERO, false) else {
            panic!("expected routed note");
        };
        assert_eq!(note.span().unwrap().first_packet, 0);
        assert_eq!(note.span().unwrap().last_packet, 1);
        input.queue.push(packet(2, &[0x02, 0xf7, 0x90, 61, 90]));
        assert!(matches!(
            inbox.next(Duration::ZERO, true),
            RoutingRead::Empty
        ));

        input.end_routing();
        input.queue.push(packet(3, &[62, 90]));
        for expected in [
            vec![0xf0, 0x7d, 1, 2, 0xf7],
            vec![0x90, 61, 90],
            vec![0x90, 62, 90],
        ] {
            let Some(Ok(Item::Message(message))) = input.next_item(Some(Instant::now())) else {
                panic!("expected unread message");
            };
            let Payload::Message(message) = message.as_ref() else {
                panic!("expected MIDI 1 message");
            };
            assert_eq!(message.encode().unwrap(), expected);
        }
        assert!(input.next_item(Some(Instant::now())).is_none());
    }

    #[test]
    fn routing_handoff_preserves_the_terminal_overflow_after_the_prefix() {
        let mut input = input(transport::Encoding::Midi1Bytes);
        input.event_limit = 1;
        input.channels = Some(1 << 1);
        let inbox = input.begin_routing().unwrap();
        input
            .queue
            .push(packet(0, &[0x90, 59, 90, 0x91, 60, 90, 61, 90]));
        assert!(inbox.unavailable());
        input.end_routing();

        let Some(Ok(Item::Message(message))) = input.next_item(Some(Instant::now())) else {
            panic!("expected accepted message");
        };
        assert_eq!(crate::routing::classify(&message).unwrap().channel, Some(2));
        let error = input.next_item(Some(Instant::now())).unwrap().unwrap_err();
        assert_eq!(error.to_string(), RECEIVE_OVERFLOW);
        assert!(input.next_item(Some(Instant::now())).is_none());
    }

    fn recorded_notes(records: &[Record]) -> Vec<u8> {
        records
            .iter()
            .filter_map(|record| match record {
                Record::Event(message) => match message.as_ref() {
                    Payload::Message(AnyMessage::NoteOn(note)) => Some(note.note().number()),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }
    #[test]
    fn receive_rejects_an_out_of_range_timeout_before_opening() {
        let mut input = Input::new();
        let error = input.receive(Some(Duration::MAX), None).unwrap_err();
        assert!(matches!(
            error,
            crate::midi::Error::Io(error)
                if error.kind() == io::ErrorKind::InvalidInput
                    && error.to_string().contains("receive timeout exceeds clock range")
        ));
        assert!(input.with_receive_limits(1, 1, 8192, 1024).is_ok());
    }

    #[test]
    fn batches_skip_loss_and_leave_items_beyond_the_limit_queued() {
        let core = input(transport::Encoding::Midi1Bytes);
        core.queue.push(packet(0, &[0x90, 60, 90]));
        core.queue.push(packet(2, &[0x90, 62, 90]));
        core.queue.push(packet(3, &[0x90, 64, 90]));
        let mut input = Input::decoded(core);
        assert!(input.batches(0).is_err());
        let batch = input.batches(2).unwrap().next().unwrap().unwrap();
        let notes: Vec<_> = batch
            .into_iter()
            .map(|payload| match payload {
                Payload::Message(AnyMessage::NoteOn(note)) => note.note().number(),
                _ => panic!("expected a note-on"),
            })
            .collect();
        assert_eq!(notes, [60, 62]);
        let Some(Item::Message(message)) = input.receive(Some(Duration::ZERO), None).unwrap()
        else {
            panic!("expected the remaining note");
        };
        assert!(
            matches!(*message, Payload::Message(AnyMessage::NoteOn(note)) if note.note() == 64)
        );
        assert!(input.receive(Some(Duration::ZERO), None).unwrap().is_none());
        assert!(!input.closed());
    }

    #[test]
    fn routing_restores_input_after_a_sender_unwinds() {
        use crate::routing::{self, Route, Router};
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let core = input(transport::Encoding::Midi1Bytes);
        let queue = core.queue.clone();
        let mut source = Input::decoded(core);
        let route = Route::new(
            "notes".into(),
            "keyboard".into(),
            "out".into(),
            transport::Encoding::Midi1Bytes,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let mut router = Router::new(vec![route], 8, 1024).unwrap();
        let tick = Payload::from(crate::messages::TimingClock::new().unwrap())
            .with_stream("keyboard")
            .unwrap();
        router.feed(&tick).unwrap();
        let result = catch_unwind(AssertUnwindSafe(|| {
            routing::run_with(
                &mut router,
                &mut source,
                |_| {
                    queue.push(packet(0, &[0x90, 60, 90, 62]));
                    panic!("sender panicked");
                },
                &mut events::MonotonicClock::default(),
                Some(Duration::from_secs(1)),
                &events::Cancellation::default(),
            )
        }));
        assert!(result.is_err());
        queue.push(packet(1, &[91]));
        for expected in [60, 62] {
            let Some(Item::Message(message)) = source.receive(Some(Duration::ZERO), None).unwrap()
            else {
                panic!("missing note after handback");
            };
            assert!(
                matches!(*message, Payload::Message(AnyMessage::NoteOn(note)) if note.note() == expected)
            );
        }
    }

    #[test]
    fn batches_yield_the_accepted_prefix_before_terminal_overflow() {
        let core = input(transport::Encoding::Midi1Bytes)
            .with_receive_limits(8, 1, 1_024, 1_024)
            .unwrap();
        core.queue.push(packet(0, &[0x90, 60, 90, 62, 90]));
        let mut input = Input::decoded(core);
        let mut batches = input.batches(128).unwrap();
        assert!(matches!(
            batches.next().unwrap().unwrap().as_slice(),
            [Payload::Message(AnyMessage::NoteOn(note))] if note.note() == 60
        ));
        assert!(batches
            .next()
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("overflow"));
        assert!(batches.next().is_none());
    }

    #[test]
    fn cancellation_preserves_queued_input_and_closure_is_distinct_from_timeout() {
        let core = input(transport::Encoding::Midi1Bytes)
            .with_channel(2)
            .unwrap();
        let queue = core.queue.clone();
        queue.push(packet(0, &[0x90, 60, 90, 0x91, 62, 90]));
        let mut input = Input::decoded(core);
        let cancel = crate::events::Cancellation::default();
        cancel.cancel();
        assert!(matches!(
            input.receive(None, Some(&cancel)),
            Err(crate::midi::Error::Cancelled)
        ));
        assert!(!input.closed() && input.failure().is_none());
        let Some(Item::Message(message)) = input.receive(Some(Duration::ZERO), None).unwrap()
        else {
            panic!("selected message");
        };
        assert!(
            matches!(message.as_ref(), Payload::Message(AnyMessage::NoteOn(m)) if m.note() == 62)
        );
        assert!(input.receive(Some(Duration::ZERO), None).unwrap().is_none());
        input.close().unwrap();
        assert_eq!(input.stream().unwrap(), "keyboard");
        assert_eq!(input.clock().unwrap().identity(), "test-clock");
        assert!(matches!(
            input.receive(Some(Duration::ZERO), None),
            Err(crate::midi::Error::Closed)
        ));
        assert!(input.items().next().is_none());
        assert!(input.failure().is_none());
    }

    #[test]
    fn event_limit_counts_filtered_events_independently_of_packets() {
        let wire = [0x91, 61, 90, 0x90, 60, 90, 0x90, 62, 90];
        for packet_size in [3, wire.len()] {
            let core = input(transport::Encoding::Midi1Bytes)
                .with_channel(1)
                .unwrap()
                .with_receive_limits(8, 1, 128, 128)
                .unwrap();
            for (sequence, data) in wire.chunks(packet_size).enumerate() {
                core.queue.push(packet(sequence as u64, data));
            }
            let mut input = Input::decoded(core);
            let Some(Item::Message(message)) = input.receive(Some(Duration::ZERO), None).unwrap()
            else {
                panic!("first selected message");
            };
            assert!(matches!(
                message.as_ref(),
                Payload::Message(AnyMessage::NoteOn(note)) if note.note() == 60
            ));
            assert_eq!(input.dropped_packets(), 0);
            assert!(input.closed());
            let failure = input.failure().unwrap();
            assert!(matches!(
                failure.as_ref(),
                crate::midi::Error::Transport(transport::Error::Resource(_))
            ));
            assert!(input.receive(Some(Duration::ZERO), None).is_err());
        }
    }

    #[test]
    fn memory_recording_salvages_the_unread_prefix_after_event_overflow() {
        let core = input(transport::Encoding::Midi1Bytes)
            .with_receive_limits(8, 2, 128, 128)
            .unwrap();
        core.queue
            .push(packet(0, &[0x90, 60, 90, 0x90, 61, 90, 0x90, 62, 90]));
        let mut input = Input::decoded(core);
        assert!(input.receive(Some(Duration::ZERO), None).unwrap().is_some());
        assert!(input.closed());
        let recording = input.record(Duration::ZERO).unwrap();
        assert!(!recording.report.complete);
        assert!(recording.report.failure.unwrap().contains("overflowed"));
        assert_eq!(recorded_notes(&recording.records), [61]);
    }

    #[test]
    fn memory_recording_keeps_unread_events_after_stopping_a_previous_recording() {
        let core = input(transport::Encoding::Midi1Bytes);
        let queue = core.queue.clone();
        let mut input = Input::decoded(core);
        input
            .start_recording(None, &RecordingOptions::default())
            .unwrap();
        queue.push(packet(0, &[0x90, 60, 90, 0x90, 61, 90]));
        assert!(
            input
                .stop_recording(Duration::from_secs(1))
                .unwrap()
                .complete
        );
        queue.push(packet(1, &[0x90, 62, 90, 0x90, 63, 90]));

        let recording = input.record(Duration::ZERO).unwrap();
        assert!(recording.report.complete);
        assert_eq!(recorded_notes(&recording.records), [60, 61, 62, 63]);
    }

    #[test]
    fn memory_recording_salvages_the_unread_prefix_after_dispatch_overflow() {
        let core = input(transport::Encoding::Midi1Bytes)
            .with_receive_limits(8, 1, 128, 128)
            .unwrap();
        let queue = core.queue.clone();
        let mut input = Input::decoded(core);
        input
            .start_recording(None, &RecordingOptions::default())
            .unwrap();
        assert!(
            input
                .stop_recording(Duration::from_secs(1))
                .unwrap()
                .complete
        );
        queue.push(packet(0, &[0x90, 60, 90, 0x90, 61, 90, 0x90, 62, 90]));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !input.closed() {
            assert!(Instant::now() < deadline, "receive queue did not overflow");
            std::thread::yield_now();
        }

        let recording = input.record(Duration::ZERO).unwrap();
        assert_eq!(recorded_notes(&recording.records), [60]);
        assert!(!recording.report.complete);
        let Some(Record::Discontinuity { reason, .. }) = recording.records.last() else {
            panic!("expected a discontinuity after the retained events");
        };
        assert!(reason.contains("overflowed"));
        assert_eq!(recording.report.failure.as_deref(), Some(reason.as_str()));
    }

    #[test]
    fn memory_recording_rejects_nondefault_file_options_before_opening() {
        for (setting, options) in [
            (
                "best_effort",
                RecordingOptions {
                    best_effort: true,
                    ..Default::default()
                },
            ),
            (
                "descriptor_limit",
                RecordingOptions {
                    descriptor_limit: 1,
                    ..Default::default()
                },
            ),
            (
                "overwrite",
                RecordingOptions {
                    overwrite: true,
                    ..Default::default()
                },
            ),
        ] {
            let mut input = Input::new();
            assert!(matches!(
                input.start_recording(None, &options),
                Err(crate::midi::Error::Io(error))
                    if error.kind() == io::ErrorKind::InvalidInput
                        && error.to_string() == format!("{setting} applies only to path destinations")
            ));
            assert!(input.with_receive_limits(1, 1, 8192, 1024).is_ok());
        }
    }

    #[test]
    fn invalid_stop_timeout_preserves_recording_admission() {
        let core = input(transport::Encoding::Midi1Bytes);
        let queue = core.queue.clone();
        let mut input = Input::decoded(core);
        let take = input
            .start_recording(None, &RecordingOptions::default())
            .unwrap();
        assert!(input.stop_recording(Duration::MAX).is_err());
        queue.push(packet(0, &[0x90, 60, 90]));
        let report = input.stop_recording(Duration::from_secs(1)).unwrap();
        assert!(report.complete);
        assert_eq!(report.records, 3);
        assert_eq!(take.records().unwrap().len(), 3);
        assert!(!input.closed());
    }

    #[test]
    fn attached_recording_runs_without_receiving_and_has_independent_capacity() {
        let core = input(transport::Encoding::Midi1Bytes)
            .with_receive_limits(1, 2, 8192, 1024)
            .unwrap();
        let queue = core.queue.clone();
        let mut input = Input::decoded(core);
        queue.push(packet(0, &[0x90, 50, 90, 0x90, 52, 90]));
        assert!(matches!(
            input.receive(Some(Duration::ZERO), None).unwrap(),
            Some(Item::Message(_))
        ));
        let path = std::env::temp_dir().join(format!(
            "middy-background-{}-{:?}.middy",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, b"previous").unwrap();
        assert!(matches!(
            input.start_recording(Some(&path), &RecordingOptions::default()),
            Err(crate::midi::Error::Io(e)) if e.kind() == io::ErrorKind::AlreadyExists
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"previous");
        let recorder = input
            .start_recording(
                Some(&path),
                &RecordingOptions {
                    metrics: true,
                    overwrite: true,
                    ..Default::default()
                },
            )
            .unwrap();
        queue.push(packet(1, &[0x90, 60, 90, 0x90, 62, 90, 0x90, 64, 90]));
        let deadline = Instant::now() + Duration::from_secs(2);
        while recorder.pressure().unwrap().accepted_records < 3 {
            assert!(Instant::now() < deadline, "background recorder did not run");
            std::thread::yield_now();
        }
        let report = input.stop_recording(Duration::from_secs(1)).unwrap();
        assert!(report.complete && report.records == 5);
        assert!(input.failure().is_some()); // receive capacity is independent
        let records = crate::archive::Reader::open(&path)
            .unwrap()
            .collect::<io::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            records
                .iter()
                .filter(|r| matches!(r, crate::archive::Record::Event(_)))
                .count(),
            3
        );
        input.close().unwrap();
        assert_eq!(input.recording_report(), Some(report));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn recording_stop_accounts_for_a_lost_tail_once() {
        let core = input(transport::Encoding::Midi1Bytes)
            .with_receive_limits(2, 128, 8192, 1024)
            .unwrap();
        let queue = core.queue.clone();
        for sequence in 0..3 {
            queue.push(packet(sequence, &[0x90, 60, 90]));
        }
        let path = std::env::temp_dir().join(format!(
            "middy-stop-loss-{}-{}.middy",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut input = Input::decoded(core);
        input
            .start_recording(
                Some(&path),
                &RecordingOptions {
                    best_effort: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let report = input.stop_recording(Duration::from_secs(1)).unwrap();
        assert!(report.complete);
        assert_eq!(report.gap_records, 1);
        input.close().unwrap();
        assert_eq!(input.dropped_packets(), 1);
        assert_eq!(input.recording_report(), Some(report));
        let records = crate::archive::Reader::open(&path)
            .unwrap()
            .collect::<io::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            records
                .iter()
                .filter_map(|r| if let crate::archive::Record::Gap { lost, .. } = r {
                    Some(lost)
                } else {
                    None
                })
                .sum::<u64>(),
            1
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn input_iterates_messages_with_provenance_and_channel_filtering() {
        let mut input = input(transport::Encoding::Midi1Bytes)
            .with_channels([Some(1), Some(3), None])
            .unwrap();
        input
            .queue
            .push(packet(0, &[0x90, 60, 90, 0x91, 62, 70, 0x92, 64, 80, 0xf8]));
        input.close().unwrap();
        let messages: Vec<_> = Input::decoded(input)
            .collect::<crate::midi::Result<_>>()
            .unwrap();
        assert_eq!(messages.len(), 3);
        assert!(matches!(&messages[0],Payload::Message(AnyMessage::NoteOn(m)) if m.note()==60));
        assert!(matches!(&messages[1],Payload::Message(AnyMessage::NoteOn(m)) if m.note()==64));
        assert!(matches!(
            &messages[2],
            Payload::Message(AnyMessage::TimingClock(_))
        ));
        for message in messages {
            assert_eq!(message.stream(), Some("keyboard"));
            assert_eq!(message.timestamp().unwrap().ticks, 0);
            assert_eq!(message.span().unwrap().first_packet, 0);
        }
    }
    #[test]
    fn channel_selection_is_exact_for_midi1() {
        let mut input = input(transport::Encoding::Midi1Bytes)
            .with_channel(1)
            .unwrap();
        input.queue.push(packet(
            0,
            &[0x90, 60, 90, 0x91, 62, 70, 0xf8, 0xf0, 0x7d, 1, 0xf7],
        ));
        input.close().unwrap();
        let messages: Vec<_> = Input::decoded(input)
            .collect::<crate::midi::Result<_>>()
            .unwrap();
        assert_eq!(messages.len(), 1);
        assert!(
            matches!(&messages[0],Payload::Message(AnyMessage::NoteOn(m)) if m.channel()==Some(1))
        );
        for channel in [0, 17] {
            assert!(Core::new().with_channel(channel).is_err());
            assert!(Core::new().with_channels([Some(channel), None]).is_err());
        }
    }
    #[test]
    fn ump_selection_distinguishes_channels_from_system_sysex_and_utility() {
        use crate::ump::UmpValue;
        let addressed_flex = crate::ump::FlexData::new(1, 0, Some(3), 1, 0, vec![0; 3])
            .unwrap()
            .encode_words()
            .unwrap();
        let group_flex = crate::ump::FlexData::new(1, 0, None, 1, 0, vec![0; 3])
            .unwrap()
            .encode_words()
            .unwrap();
        let packets = [
            vec![0x2090_3c5a],
            vec![0x2192_3e46],
            vec![0x4f9f_3f00, 0xffff_0000],
            vec![0x10f8_0000],
            vec![0x3f02_7d01, 0],
            vec![0],
            addressed_flex,
            group_flex,
        ];
        for (selection, expected) in [
            (None, vec![0, 1, 2, 3, 4, 5, 6, 7]),
            (Some(vec![Some(3)]), vec![1, 6]),
            (Some(vec![Some(16)]), vec![2]),
            (Some(vec![Some(3), None]), vec![1, 3, 4, 5, 6, 7]),
            (Some(vec![None]), vec![3, 4, 5, 7]),
            (Some(vec![]), vec![]),
        ] {
            let mut input = input(transport::Encoding::Ump);
            if let Some(selection) = selection {
                input = input.with_channels(selection).unwrap();
            }
            for (sequence, words) in packets.iter().enumerate() {
                input.queue.push(Ingress {
                    packet: Packet::Ump(words.clone()),
                    sequence: sequence as u64,
                    timestamp: Some(100),
                });
            }
            input.close().unwrap();
            let messages: Vec<_> = Input::decoded(input)
                .collect::<crate::midi::Result<_>>()
                .unwrap();
            assert_eq!(
                messages,
                expected
                    .into_iter()
                    .map(|i| crate::ump::decode(&packets[i], false).unwrap())
                    .collect::<Vec<_>>()
            );
        }
    }
    #[test]
    fn queue_loss_is_reported_during_silence_without_double_counting_next_packet() {
        let mut input = input(transport::Encoding::Midi1Bytes)
            .with_receive_limits(1, 128, 3, 1024)
            .unwrap();
        input.queue.push(packet(0, &[0x90, 60, 90]));
        input.queue.push(packet(1, &[0x90, 62, 90]));
        assert!(matches!(
            input.items().next().unwrap().unwrap(),
            Item::Message(_)
        ));
        assert!(matches!(input.items().next().unwrap().unwrap(), Item::Diagnostic(d) if d.lost==1));
        input.queue.push(packet(2, &[0x90, 64, 90]));
        assert!(matches!(
            input.items().next().unwrap().unwrap(),
            Item::Message(_)
        ));
        input.close().unwrap();
        assert!(input.items().next().is_none());
    }

    #[test]
    fn bounded_queue_reports_tail_loss_after_accepted_prefix() {
        let mut input = input(transport::Encoding::Midi1Bytes)
            .with_receive_limits(1, 128, 3, 1024)
            .unwrap();
        input.queue.push(packet(0, &[0x90, 60, 90]));
        input.queue.push(packet(1, &[0x90, 62, 90]));
        input.close().unwrap();
        let items: Vec<_> = input.items().collect::<crate::midi::Result<_>>().unwrap();
        assert_eq!(items.len(), 2);
        assert!(matches!(&items[0], Item::Message(_)));
        assert!(
            matches!(&items[1],Item::Diagnostic(d) if d.kind==DiagnosticKind::Loss && d.lost==1)
        );
        assert!(input.items().next().is_none());
    }
    #[test]
    fn gaps_reset_partial_messages_and_are_not_reported_twice_on_close() {
        let mut input = input(transport::Encoding::Midi1Bytes)
            .with_channel(2)
            .unwrap();
        input.queue.push(packet(0, &[0x90, 60]));
        input.queue.push(packet(2, &[90, 0x91, 64, 70]));
        input.queue.state.lock().unwrap().lost = 1;
        input.close().unwrap();
        let items: Vec<_> = input.items().collect::<crate::midi::Result<_>>().unwrap();
        assert_eq!(
            items
                .iter()
                .filter(|i| matches!(i,Item::Diagnostic(d) if d.kind==DiagnosticKind::Loss))
                .count(),
            1
        );
        let notes: Vec<_> = items
            .iter()
            .filter_map(|i| match i {
                Item::Message(m) => match m.as_ref() {
                    Payload::Message(AnyMessage::NoteOn(n)) => Some(n.note()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(notes, [64]);
    }
    #[test]
    fn items_retains_malformed_and_truncated_diagnostics() {
        let mut input = input(transport::Encoding::Midi1Bytes)
            .with_channels([])
            .unwrap();
        input.queue.push(packet(0, &[1, 0x90, 60]));
        input.close().unwrap();
        let items: Vec<_> = input.items().collect::<crate::midi::Result<_>>().unwrap();
        assert!(items
            .iter()
            .any(|i| matches!(i,Item::Diagnostic(d) if d.kind==DiagnosticKind::Malformed)));
        assert!(items
            .iter()
            .any(|i| matches!(i,Item::Diagnostic(d) if d.kind==DiagnosticKind::Truncated)));
    }
    #[test]
    fn drop_retires_queue_without_ownership_cycle() {
        let input = input(transport::Encoding::Midi1Bytes);
        let weak = Arc::downgrade(&input.queue);
        drop(input);
        assert!(weak.upgrade().is_none());
        let mut input = Core::new();
        input.close().unwrap();
        assert!(input.items().next().is_none());
        assert!(input.client.is_none());
    }
    #[test]
    fn default_iteration_continues_after_malformed_input_from_callback_queue() {
        let core = input(transport::Encoding::Midi1Bytes);
        let queue = core.queue.clone();
        let mut input = Input::decoded(core);
        let producer = std::thread::spawn(move || queue.push(packet(0, &[1, 0x90, 60, 90])));
        assert!(
            matches!(input.next(), Some(Ok(Payload::Message(AnyMessage::NoteOn(m)))) if m.note()==60)
        );
        producer.join().unwrap();
        input.close().unwrap();
        assert!(input.next().is_none());
    }

    #[test]
    fn memory_recording_stops_without_closing_input() {
        let core = input(transport::Encoding::Midi1Bytes);
        core.queue.push(packet(0, &[0x90, 60, 90]));
        let queue = core.queue.clone();
        let mut input = Input::decoded(core);
        let recorder = input.start_recording(None, &Default::default()).unwrap();
        let report = input.stop_recording(Duration::from_secs(1)).unwrap();
        assert!(report.complete);
        assert!(!input.closed());
        assert_eq!(input.recording_report(), Some(report));
        let records = recorder.records().unwrap();
        assert_eq!(records.len(), 3);
        queue.push(packet(1, &[0x90, 62, 90]));
        for note in [60, 62] {
            let item = input
                .receive(Some(Duration::from_secs(1)), None)
                .unwrap()
                .unwrap();
            assert!(
                matches!(item, Item::Message(m) if matches!(*m, Payload::Message(AnyMessage::NoteOn(ref m)) if m.note() == note))
            );
        }
        assert_eq!(recorder.records().unwrap(), records);
        input.close().unwrap();
    }

    #[test]
    fn recording_preserves_messages_loss_and_finalization_diagnostics() {
        use crate::archive::Record;
        let input = input(transport::Encoding::Midi1Bytes);
        input.queue.push(packet(0, &[0x90, 60, 90]));
        input.queue.push(packet(2, &[0x90, 62]));
        let recording = Input::decoded(input).record(Duration::ZERO).unwrap();
        assert!(matches!(&recording.records[0], Record::Clock(_)));
        assert!(matches!(&recording.records[1], Record::Stream { id, .. } if id=="keyboard"));
        assert!(
            matches!(&recording.records[2], Record::Event(m) if m.timestamp().unwrap().ticks==0)
        );
        assert!(matches!(&recording.records[3], Record::Gap { lost: 1, .. }));
        assert!(matches!(&recording.records[4], Record::Gap { lost: 0, .. }));
        assert!(!recording.report.complete);
        let mut items = recording.clone().into_iter();
        for expected in &recording.records {
            assert_eq!(items.next().unwrap().unwrap(), *expected);
        }
        let error = items.next().unwrap().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(
            error.to_string(),
            format!("incomplete capture: {}", recording.report.failure.unwrap())
        );
        assert!(items.next().is_none());
    }

    #[test]
    fn recording_retains_terminal_receive_failure_as_a_discontinuity() {
        let input = input(transport::Encoding::Midi1Bytes);
        input.queue.push(packet(u64::MAX, &[0x90, 60, 90]));
        let recording = Input::decoded(input).record(Duration::ZERO).unwrap();
        assert!(
            matches!(recording.records.last().unwrap(), crate::archive::Record::Discontinuity { reason, .. } if reason.contains("sequence exhausted"))
        );
        assert_eq!(recording.records.len(), 3);
        assert!(!recording.report.complete);
        assert!(recording
            .report
            .failure
            .unwrap()
            .contains("sequence exhausted"));
    }

    #[test]
    fn record_rejects_an_out_of_range_duration_before_opening() {
        let error = Input::new().record(Duration::MAX).unwrap_err();
        assert!(matches!(
            error,
            crate::midi::Error::Io(error)
                if error.kind() == io::ErrorKind::InvalidInput
                    && error.to_string().contains("recording duration exceeds clock range")
        ));
    }

    #[test]
    fn recording_times_out_on_silence_and_releases_the_receiver() {
        let input = input(transport::Encoding::Midi1Bytes);
        let queue = Arc::downgrade(&input.queue);
        let recording = Input::decoded(input)
            .record(Duration::from_millis(1))
            .unwrap();
        assert_eq!(recording.records.len(), 2);
        assert!(queue.upgrade().is_none());
    }

    #[test]
    fn file_recording_roundtrips_and_requires_explicit_overwrite() {
        let path = std::env::temp_dir().join(format!(
            "middy-record-{}-{}.middy",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let first = input(transport::Encoding::Midi1Bytes);
        first.queue.push(packet(0, &[0x90, 60, 90, 0x80, 60, 0]));
        let recording = Input::decoded(first).record(Duration::ZERO).unwrap();
        crate::write(recording.clone(), &path, false).unwrap();
        let original = std::fs::read(&path).unwrap();
        assert_eq!(
            crate::archive::Reader::open(&path)
                .unwrap()
                .collect::<io::Result<Vec<_>>>()
                .unwrap(),
            recording.records
        );
        assert_eq!(
            crate::write(recording, &path, false).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let incomplete = input(transport::Encoding::Midi1Bytes);
        incomplete.queue.push(packet(u64::MAX, &[0x90, 60, 90]));
        let incomplete = Input::decoded(incomplete).record(Duration::ZERO).unwrap();
        let error = crate::write(incomplete, &path, true).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("incomplete capture:"));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let second = Input::decoded(input(transport::Encoding::Midi1Bytes))
            .record(Duration::ZERO)
            .unwrap();
        crate::write(second.clone(), &path, true).unwrap();
        assert_eq!(
            crate::archive::Reader::open(&path)
                .unwrap()
                .collect::<io::Result<Vec<_>>>()
                .unwrap(),
            second.records
        );
        assert!(std::fs::metadata(&path).unwrap().len() < original.len() as u64);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn lazy_open_failure_is_terminal_for_receive_and_iteration() {
        for iteration in [false, true] {
            let mut input = Input::new()
                .with_subprocess(true)
                .unwrap()
                .with_subprocess_options(crate::midi::SubprocessOptions {
                    program: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("Cargo.toml/missing"),
                    ..Default::default()
                })
                .unwrap();
            if iteration {
                assert!(input.next().unwrap().is_err());
            } else {
                assert!(input.receive(Some(Duration::ZERO), None).is_err());
                assert!(input.next().unwrap().is_err());
            }
            assert!(input.closed());
            assert!(input.failure().is_some());
            assert!(input.next().is_none());
        }
    }

    #[test]
    fn terminal_decode_error_stops_iteration() {
        let mut input = input(transport::Encoding::Midi1Bytes);
        input.queue.push(packet(u64::MAX, &[0x90, 60, 90]));
        assert!(input.items().next().unwrap().is_err());
        assert!(input.items().next().is_none());
        assert!(input.closed);
    }

    #[test]
    fn public_input_iterators_return_terminal_failure_once() {
        for detailed in [false, true] {
            let core = input(transport::Encoding::Midi1Bytes);
            core.queue.push(packet(0, &[0x90, 60, 90]));
            core.queue.push(packet(u64::MAX, &[0x90, 62, 90]));
            let mut input = Input::decoded(core);
            if detailed {
                let mut items = input.items();
                assert!(matches!(items.next(), Some(Ok(Item::Message(_)))));
                assert!(matches!(items.next(), Some(Err(_))));
                assert!(items.next().is_none());
            } else {
                assert!(matches!(input.next(), Some(Ok(_))));
                assert!(matches!(input.next(), Some(Err(_))));
                assert!(input.next().is_none());
            }
            assert!(input.failure().is_some());
        }
    }
}
