use crate::events::{Cancellation, Clock, PlaybackClock, PlaybackError, PlaybackReport, Rational};
use crate::input::decoded_size;
use crate::live::{Decoder, Item};
use crate::midi::{self, OutputSource, PlaybackOptions};
use crate::transport::{validate_packet, Encoding, Error, Packet, Result};
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
#[doc = testing_doc!(ManualClock)]
pub struct ManualClock(Arc<Mutex<ClockState>>);

#[derive(Debug, Default)]
struct ClockState {
    now_ns: u64,
    deadlines_ns: Vec<u64>,
}

impl ManualClock {
    /// Start at the given time on the same nanosecond scale as playback deadlines.
    pub fn new(now_ns: u64) -> Self {
        Self(Arc::new(Mutex::new(ClockState {
            now_ns,
            ..ClockState::default()
        })))
    }

    #[doc = testing_doc!(ManualClock.now_ns)]
    pub fn now_ns(&self) -> u64 {
        self.0.lock().unwrap().now_ns
    }

    #[doc = testing_doc!(ManualClock.advance)]
    pub fn advance(&self, nanoseconds: u64) -> Result<()> {
        let mut state = self.0.lock().unwrap();
        state.now_ns = state
            .now_ns
            .checked_add(nanoseconds)
            .ok_or(Error::Invalid("manual clock overflow".into()))?;
        Ok(())
    }

    #[doc = testing_doc!(ManualClock.deadlines_ns)]
    pub fn deadlines_ns(&self) -> Vec<u64> {
        self.0.lock().unwrap().deadlines_ns.clone()
    }
}

impl PlaybackClock for ManualClock {
    fn now_ns(&mut self) -> u64 {
        ManualClock::now_ns(self)
    }

    fn wait_until(&mut self, deadline_ns: u64, cancel: &Cancellation) -> io::Result<bool> {
        if cancel.cancelled() {
            return Ok(false);
        }
        let mut state = self.0.lock().unwrap();
        state.deadlines_ns.push(deadline_ns);
        state.now_ns = state.now_ns.max(deadline_ns);
        Ok(true)
    }
}

#[derive(Clone, Debug)]
#[doc = testing_doc!(InputReport)]
pub struct InputReport {
    #[doc = testing_doc!(InputReport.next_sequence)]
    pub next_sequence: u64,
    #[doc = testing_doc!(InputReport.dropped_packets)]
    pub dropped_packets: u64,
    #[doc = testing_doc!(InputReport.dropped_events)]
    pub dropped_events: u64,
    #[doc = testing_doc!(InputReport.queued_packets)]
    pub queued_packets: usize,
    #[doc = testing_doc!(InputReport.queued_events)]
    pub queued_events: usize,
    #[doc = testing_doc!(InputReport.queued_bytes)]
    pub queued_bytes: usize,
    #[doc = testing_doc!(InputReport.closed)]
    pub closed: bool,
    #[doc = testing_doc!(InputReport.failure)]
    pub failure: Option<String>,
}
struct QueuedPacket {
    packet: Packet,
    clock: Clock,
    timestamp_ns: Option<i64>,
    sequence: u64,
    prior_drops: u64,
}
#[doc = testing_doc!(Input)]
pub struct Input {
    stream: String,
    encoding: Encoding,
    decoder: Decoder,
    packets: VecDeque<QueuedPacket>,
    items: VecDeque<Item>,
    packet_limit: usize,
    event_limit: usize,
    byte_limit: usize,
    packet_bytes: usize,
    event_bytes: usize,
    sequence: u64,
    dropped: u64,
    reported_drops: u64,
    dropped_events: u64,
    closed: bool,
    failure: Option<Error>,
    iteration_finished: bool,
}
impl Input {
    #[doc = testing_doc!(Input.forward_to)]
    pub fn forward_to(
        &mut self,
        output: &mut impl midi::PlaybackOutput,
        options: crate::routing::ForwardOptions<'_>,
    ) -> std::result::Result<crate::routing::Report, crate::RoutingError> {
        crate::routing::forward_to(
            self,
            self.stream.clone(),
            self.encoding,
            output,
            options,
            None,
        )
    }

    /// Transform queued messages with the same pairing and recovery as a live input.
    pub fn forward_to_with<R: crate::routing::ForwardMessages>(
        &mut self,
        output: &mut impl midi::PlaybackOutput,
        options: crate::routing::ForwardOptions<'_>,
        mut transform: impl FnMut(crate::events::Payload) -> midi::Result<R>,
    ) -> std::result::Result<crate::routing::Report, crate::RoutingError> {
        crate::routing::forward_to(
            self,
            self.stream.clone(),
            self.encoding,
            output,
            options,
            Some(&mut |event| transform(event).map(R::into_messages)),
        )
    }

    /// Wire encoding of injected packets.
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }
    /// Simulate a MIDI 1 input with the same default capacities as live input.
    pub fn new(stream: impl Into<String>) -> Result<Self> {
        Self::with_limits(
            stream.into(),
            Encoding::Midi1Bytes,
            128,
            128,
            8_388_608,
            crate::midi1::Decoder::DEFAULT_SYSEX_LIMIT,
        )
    }
    #[doc = testing_doc!(with_limits)]
    pub fn with_limits(
        stream: String,
        encoding: Encoding,
        packet_limit: usize,
        event_limit: usize,
        byte_limit: usize,
        sysex_limit: usize,
    ) -> Result<Self> {
        if stream.is_empty()
            || packet_limit == 0
            || event_limit == 0
            || byte_limit == 0
            || sysex_limit == 0
        {
            return Err(Error::Invalid(
                "testing input requires a nonempty stream and positive limits".into(),
            ));
        }
        let decoder = Decoder::new(stream.clone(), encoding, sysex_limit)
            .map_err(|e| Error::Native(e.to_string()))?;
        Ok(Self {
            stream,
            encoding,
            decoder,
            packets: VecDeque::new(),
            items: VecDeque::new(),
            packet_limit,
            event_limit,
            byte_limit,
            packet_bytes: 0,
            event_bytes: 0,
            sequence: 0,
            dropped: 0,
            reported_drops: 0,
            dropped_events: 0,
            closed: false,
            failure: None,
            iteration_finished: false,
        })
    }
    #[doc = testing_doc!(Input.stream)]
    pub fn stream(&self) -> &str {
        &self.stream
    }
    #[doc = testing_doc!(Input.inject)]
    pub fn inject(
        &mut self,
        packet: Packet,
        clock: Clock,
        timestamp_ns: Option<i64>,
    ) -> Result<bool> {
        self.available()?;
        if !matches!(
            (self.encoding, &packet),
            (Encoding::Midi1Bytes, Packet::Bytes(_)) | (Encoding::Ump, Packet::Ump(_))
        ) {
            return Err(Error::Invalid("injected packet encoding mismatch".into()));
        }
        if clock.tick_numerator() != 1
            || clock.tick_denominator() != 1_000_000_000
            || clock.mode() == Some(crate::transport::TimestampMode::Off) && timestamp_ns.is_some()
        {
            return Err(Error::Invalid(
                "injection requires a nanosecond clock and consistent timestamp mode".into(),
            ));
        }
        let next = self
            .sequence
            .checked_add(1)
            .ok_or(Error::Invalid("packet sequence exhausted".into()))?;
        let sequence = self.sequence;
        self.sequence = next;
        let size = packet_size(&packet);
        if self.packets.len() == self.packet_limit || size > self.byte_limit - self.packet_bytes {
            self.dropped += 1;
            return Ok(false);
        }
        self.packet_bytes += size;
        self.packets.push_back(QueuedPacket {
            packet,
            clock,
            timestamp_ns,
            sequence,
            prior_drops: self.dropped,
        });
        Ok(true)
    }
    #[doc = testing_doc!(Input.lose)]
    pub fn lose(&mut self, count: u64) -> Result<()> {
        self.available()?;
        if count == 0 {
            return Err(Error::Invalid("loss count must be positive".into()));
        }
        let next = self
            .sequence
            .checked_add(count)
            .ok_or(Error::Invalid("packet sequence exhausted".into()))?;
        self.dropped = self
            .dropped
            .checked_add(count)
            .ok_or(Error::Invalid("loss counter exhausted".into()))?;
        self.sequence = next;
        Ok(())
    }
    #[doc = testing_doc!(Input.receive)]
    pub fn receive(
        &mut self,
        timeout: Option<std::time::Duration>,
        cancel: Option<&Cancellation>,
    ) -> midi::Result<Option<Item>> {
        if let Some(timeout) = timeout {
            crate::input::checked_deadline(timeout, "receive timeout")?;
        }
        if cancel.is_some_and(Cancellation::cancelled) {
            return Err(midi::Error::Cancelled);
        }
        if self.closed {
            return Err(midi::Error::Closed);
        }
        self.next_item(false)
    }

    fn next_item(&mut self, short_only: bool) -> midi::Result<Option<Item>> {
        loop {
            if short_only
                && self.items.front().is_some_and(|item| {
                    matches!(item, Item::Diagnostic(_)) || decoded_size(item) > 3
                })
            {
                return Ok(None);
            }
            if let Some(item) = self.items.pop_front() {
                self.event_bytes -= decoded_size(&item);
                return Ok(Some(item));
            }
            if let Some(packet) = self.packets.pop_front() {
                self.packet_bytes -= packet_size(&packet.packet);
                self.reported_drops = packet.prior_drops;
                let items = self
                    .decoder
                    .feed_parts(
                        &packet.packet,
                        &packet.clock,
                        packet.timestamp_ns,
                        Some(packet.sequence),
                    )
                    .map_err(midi::Error::Io)?;
                let mut items = items.into_iter();
                while let Some(item) = items.next() {
                    let size = decoded_size(&item);
                    if self.items.len() == self.event_limit
                        || size > self.byte_limit - self.event_bytes
                    {
                        self.dropped_events += 1 + items.len() as u64;
                        self.failure.get_or_insert_with(|| {
                            Error::Resource("input receive queue overflowed".into())
                        });
                        self.dropped += self.packets.len() as u64;
                        self.packets.clear();
                        self.packet_bytes = 0;
                        self.reported_drops = self.dropped;
                        break;
                    }
                    self.event_bytes += size;
                    self.items.push_back(item);
                }
                continue;
            }
            if self.reported_drops < self.dropped {
                let lost = self.dropped - self.reported_drops;
                self.reported_drops = self.dropped;
                let item = self.decoder.loss(lost, "simulated input loss".into());
                self.decoder.begin_at(self.sequence);
                return Ok(Some(item));
            }
            if let Some(error) = &self.failure {
                return Err(midi::Error::Transport(error.clone()));
            }
            return Ok(None);
        }
    }
    #[doc = testing_doc!(Input.batches)]
    pub fn batches(
        &mut self,
        max_items: usize,
    ) -> midi::Result<impl Iterator<Item = midi::Result<Vec<crate::events::Payload>>> + '_> {
        crate::input::ready_batches(max_items, |timeout| self.receive(timeout, None))
    }
    #[doc = testing_doc!(Input.items)]
    pub fn items(&mut self) -> impl Iterator<Item = midi::Result<Item>> + '_ {
        let mut finished = false;
        std::iter::from_fn(move || {
            if finished {
                return None;
            }
            match self.receive(None, None) {
                Ok(Some(item)) => Some(Ok(item)),
                Ok(None) | Err(midi::Error::Closed) => None,
                Err(error) => {
                    finished = true;
                    Some(Err(error))
                }
            }
        })
        .fuse()
    }
    #[doc = testing_doc!(Input.fail)]
    pub fn fail(&mut self, reason: &str) {
        if !self.closed && self.failure.is_none() {
            self.failure = Some(Error::Worker(reason.chars().take(1024).collect()));
        }
    }
    #[doc = testing_doc!(Input.failure)]
    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }
    #[doc = testing_doc!(Input.close)]
    pub fn close(&mut self) {
        self.closed = true;
        self.packets.clear();
        self.items.clear();
        self.packet_bytes = 0;
        self.event_bytes = 0;
        self.decoder.reset();
    }
    #[doc = testing_doc!(Input.snapshot)]
    pub fn snapshot(&self) -> InputReport {
        InputReport {
            next_sequence: self.sequence,
            dropped_packets: self.dropped,
            dropped_events: self.dropped_events,
            queued_packets: self.packets.len(),
            queued_events: self.items.len(),
            queued_bytes: self.packet_bytes + self.event_bytes,
            closed: self.closed,
            failure: self.failure.as_ref().map(ToString::to_string),
        }
    }
    fn available(&self) -> Result<()> {
        if self.closed {
            return Err(Error::Closed);
        }
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        Ok(())
    }
}
impl Iterator for Input {
    type Item = midi::Result<crate::events::Payload>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.iteration_finished {
            return None;
        }
        loop {
            match self.receive(None, None) {
                Ok(Some(Item::Message(message))) => return Some(Ok(*message)),
                Ok(Some(Item::Diagnostic(_))) => (),
                Ok(None) | Err(midi::Error::Closed) => return None,
                Err(error) => {
                    self.iteration_finished = true;
                    return Some(Err(error));
                }
            }
        }
    }
}
impl crate::drivers::Receiver for Input {
    fn receive_short(&mut self) -> midi::Result<Option<Item>> {
        self.next_item(true)
    }
    fn supports_routing_batches(&self) -> bool {
        true
    }

    fn receive(&mut self, timeout: std::time::Duration) -> midi::Result<Option<Item>> {
        self.receive(Some(timeout), None)
    }
    fn check_monitor(&self) -> midi::Result<()> {
        self.available().map_err(midi::Error::Transport)
    }
    fn dropped_packets(&self) -> midi::Result<u64> {
        Ok(self.dropped)
    }
}
impl crate::drivers::StreamReceiver for Input {
    fn input_stream(&mut self) -> midi::Result<&str> {
        Ok(self.stream())
    }
}
#[derive(Clone, Debug)]
#[doc = testing_doc!(OutputReport)]
pub struct OutputReport {
    #[doc = testing_doc!(OutputReport.attempts)]
    pub attempts: u64,
    #[doc = testing_doc!(OutputReport.accepted)]
    pub accepted: u64,
    #[doc = testing_doc!(OutputReport.queued_packets)]
    pub queued_packets: usize,
    #[doc = testing_doc!(OutputReport.queued_bytes)]
    pub queued_bytes: usize,
    #[doc = testing_doc!(OutputReport.closed)]
    pub closed: bool,
    #[doc = testing_doc!(OutputReport.failure)]
    pub failure: Option<String>,
}
#[doc = testing_doc!(Output)]
pub struct Output {
    playback: crate::midi::Output,
    sink: Arc<Mutex<PacketOutput>>,
    clock: ManualClock,
}
impl Output {
    #[doc = testing_doc!(Output.new)]
    pub fn new() -> Self {
        Self::with_limits(Encoding::Midi1Bytes, 128, 8_388_608).expect("positive defaults")
    }

    #[doc = testing_doc!(with_limits)]
    pub fn with_limits(encoding: Encoding, packet_limit: usize, byte_limit: usize) -> Result<Self> {
        let sink = Arc::new(Mutex::new(PacketOutput::new(
            encoding,
            packet_limit,
            byte_limit,
        )?));
        let clock = ManualClock::default();
        let playback = crate::midi::Output::testing(encoding, sink.clone(), clock.clone());
        Ok(Self {
            playback,
            sink,
            clock,
        })
    }

    #[doc = testing_doc!(Output.clock)]
    pub fn clock(&self) -> &ManualClock {
        &self.clock
    }

    #[doc = testing_doc!(Output.packet_limit)]
    pub fn packet_limit(&self) -> usize {
        self.sink.lock().unwrap().packet_limit
    }

    #[doc = testing_doc!(Output.byte_limit)]
    pub fn byte_limit(&self) -> usize {
        self.sink.lock().unwrap().byte_limit
    }

    #[doc = testing_doc!(with_clock)]
    pub fn with_clock(mut self, clock: ManualClock) -> Self {
        self.playback.set_test_clock(clock.clone());
        self.clock = clock;
        self
    }

    /// Packet encoding used by the output.
    pub fn encoding(&self) -> Encoding {
        self.playback.encoding()
    }

    /// Configured channel override, from 1 to 16.
    pub fn channel(&self) -> Option<u8> {
        self.playback.channel()
    }

    #[doc = midi_doc!(PlaybackOutput.bpm)]
    pub fn bpm(&self) -> Rational {
        self.playback.bpm()
    }

    #[doc = midi_doc!(PlaybackOutput.bpm_override)]
    pub fn bpm_override(&self) -> Option<Rational> {
        self.playback.bpm_override()
    }

    /// Maximum input items and scheduled events per untimed batch.
    pub fn sequence_event_limit(&self) -> usize {
        self.playback.sequence_event_limit()
    }

    /// Maximum encoded packet bytes retained in one untimed playback batch.
    pub fn sequence_byte_limit(&self) -> usize {
        self.playback.sequence_byte_limit()
    }

    #[doc = testing_doc!(send)]
    pub fn send<K>(
        &mut self,
        source: impl OutputSource<K>,
    ) -> std::result::Result<PlaybackReport, PlaybackError<midi::Error>> {
        self.playback.send(source)
    }

    #[doc = testing_doc!(send_with)]
    pub fn send_with<K>(
        &mut self,
        source: impl OutputSource<K>,
        options: &PlaybackOptions,
    ) -> std::result::Result<PlaybackReport, PlaybackError<midi::Error>> {
        self.playback.send_with(source, options)
    }

    #[doc = testing_doc!(silence)]
    pub fn silence(&mut self) -> midi::Result<()> {
        self.playback.silence()
    }

    #[doc = testing_doc!(silence_with)]
    pub fn silence_with(
        &mut self,
        channels: impl IntoIterator<Item = i64>,
        group: i64,
    ) -> midi::Result<()> {
        self.playback.silence_with(channels, group)
    }

    #[doc = fields_doc!(Output.close)]
    pub fn close(&mut self) -> midi::Result<()> {
        self.playback.close()
    }

    #[doc = testing_doc!(Output.closed)]
    pub fn closed(&self) -> bool {
        self.playback.closed()
    }

    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(mut self, channel: i64) -> crate::midi::Result<Self> {
        self.playback = self.playback.with_channel(channel)?;
        Ok(self)
    }

    #[doc = fields_doc!(with_bpm)]
    pub fn with_bpm(mut self, bpm: impl Into<Rational>) -> crate::midi::Result<Self> {
        self.playback = self.playback.with_bpm(bpm)?;
        Ok(self)
    }

    #[doc = testing_doc!(set_bpm)]
    pub fn set_bpm(&mut self, bpm: impl Into<Rational>) -> midi::Result<()> {
        self.playback.set_bpm(bpm)
    }

    #[doc = testing_doc!(clear_bpm)]
    pub fn clear_bpm(&mut self) {
        self.playback.clear_bpm();
    }

    #[doc = testing_doc!(with_sequence_event_limit)]
    pub fn with_sequence_event_limit(mut self, limit: usize) -> crate::midi::Result<Self> {
        self.playback = self.playback.with_sequence_event_limit(limit)?;
        Ok(self)
    }

    #[doc = testing_doc!(with_sequence_byte_limit)]
    pub fn with_sequence_byte_limit(mut self, limit: usize) -> crate::midi::Result<Self> {
        self.playback = self.playback.with_sequence_byte_limit(limit)?;
        Ok(self)
    }

    #[doc = testing_doc!(Output.fail_next_send)]
    pub fn fail_next_send(&mut self) -> Result<()> {
        self.fail_next_send_with(false, "simulated send failure")
    }

    #[doc = testing_doc!(fail_next_send_with)]
    pub fn fail_next_send_with(&mut self, accepted: bool, reason: &str) -> Result<()> {
        self.sink.lock().unwrap().fail_next_send(accepted, reason)
    }

    #[doc = testing_doc!(Output.take_packet)]
    pub fn take_packet(&mut self) -> Option<Packet> {
        self.sink.lock().unwrap().take_packet()
    }

    #[doc = testing_doc!(Output.drain_packets)]
    pub fn drain_packets(&mut self) -> Vec<Packet> {
        self.sink.lock().unwrap().drain_packets()
    }

    #[doc = testing_doc!(Output.snapshot)]
    pub fn snapshot(&self) -> OutputReport {
        self.sink.lock().unwrap().snapshot()
    }
}

impl Default for Output {
    fn default() -> Self {
        Self::new()
    }
}

// Rust and Python testing outputs share packet capture and fault injection.
// Use testing::Output to exercise playback and cleanup as well.
#[doc(hidden)]
pub struct PacketOutput {
    encoding: Encoding,
    packets: VecDeque<Packet>,
    packet_limit: usize,
    byte_limit: usize,
    bytes: usize,
    attempts: u64,
    accepted: u64,
    fault: Option<(bool, String)>,
    failure: Option<String>,
    closed: bool,
}
impl PacketOutput {
    pub fn new(encoding: Encoding, packet_limit: usize, byte_limit: usize) -> Result<Self> {
        if packet_limit == 0 || byte_limit == 0 {
            return Err(Error::Invalid(
                "testing output limits must be positive".into(),
            ));
        }
        Ok(Self {
            encoding,
            packets: VecDeque::new(),
            packet_limit,
            byte_limit,
            bytes: 0,
            attempts: 0,
            accepted: 0,
            fault: None,
            failure: None,
            closed: false,
        })
    }
    pub fn byte_limit(&self) -> usize {
        self.byte_limit
    }

    pub fn send(&mut self, packet: Packet) -> Result<()> {
        if self.closed {
            return Err(Error::Closed);
        }
        if let Some(reason) = &self.failure {
            return Err(Error::Native(reason.clone()));
        }
        validate_packet(self.encoding, &packet)?;
        self.attempts = self
            .attempts
            .checked_add(1)
            .ok_or(Error::Invalid("send attempt counter exhausted".into()))?;
        let size = packet_size(&packet);
        if self.packets.len() == self.packet_limit || size > self.byte_limit - self.bytes {
            return Err(Error::Resource(
                "simulated output recording capacity exhausted; packet not accepted".into(),
            ));
        }
        let fault = self.fault.take();
        if fault.as_ref().is_none_or(|(accepted, _)| *accepted) {
            self.bytes += size;
            self.accepted += 1;
            self.packets.push_back(packet);
        }
        if let Some((_, reason)) = fault {
            self.failure = Some(reason.clone());
            return Err(Error::Native(reason));
        }
        Ok(())
    }
    pub fn send_byte_batch(&mut self, packets: &[Vec<u8>]) -> Result<()> {
        self.send_byte_batch_observed(packets, || (), |_| {})
    }

    #[doc(hidden)]
    pub fn send_byte_batch_observed<T>(
        &mut self,
        packets: &[Vec<u8>],
        mut start: impl FnMut() -> T,
        mut confirm: impl FnMut(T),
    ) -> Result<()> {
        for (index, bytes) in packets.iter().enumerate() {
            let packet = Packet::Bytes(bytes.clone());
            let dispatch = start();
            self.send(packet).map_err(|cause| Error::CompoundSend {
                completed_messages: Some(index),
                total_messages: packets.len(),
                cause: Box::new(cause),
            })?;
            confirm(dispatch);
        }
        Ok(())
    }
    pub fn fail_next_send(&mut self, accepted: bool, reason: &str) -> Result<()> {
        if self.closed {
            return Err(Error::Closed);
        }
        if self.failure.is_some() || self.fault.is_some() {
            return Err(Error::Invalid(
                "output already failed or has an armed fault".into(),
            ));
        }
        self.fault = Some((accepted, reason.chars().take(1024).collect()));
        Ok(())
    }
    pub fn take_packet(&mut self) -> Option<Packet> {
        let packet = self.packets.pop_front()?;
        self.bytes -= packet_size(&packet);
        Some(packet)
    }
    pub fn drain_packets(&mut self) -> Vec<Packet> {
        self.bytes = 0;
        self.packets.drain(..).collect()
    }
    /// Closing does not erase evidence already accepted by the simulated sink.
    pub fn close(&mut self) {
        self.closed = true;
        self.fault = None;
    }
    pub fn snapshot(&self) -> OutputReport {
        OutputReport {
            attempts: self.attempts,
            accepted: self.accepted,
            queued_packets: self.packets.len(),
            queued_bytes: self.bytes,
            closed: self.closed,
            failure: self.failure.clone(),
        }
    }
}
fn packet_size(packet: &Packet) -> usize {
    match packet {
        Packet::Bytes(v) => v.len(),
        Packet::Ump(v) => v.len() * 4,
    }
}
