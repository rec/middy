//! Deterministic, caller-driven transport doubles. No devices, threads or sleeps.
use crate::events::{Cancellation, Clock, Payload, PlaybackClock, PlaybackError, PlaybackReport};
use crate::live::{Decoder, Item};
use crate::midi::{self, OutputSource, PlaybackOptions};
use crate::transport::{validate_packet, Encoding, Error, Packet, Result};
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};

/// A playback clock that records successful waits and advances without sleeping.
/// Clones share time and wait history.
///
/// Pass the clock and a send closure to [`crate::events::play`] to exercise a
/// timestamped sequence without opening a MIDI port.
///
/// ```
/// use middy::events::{play, Cancellation, Payload, PlaybackPlan};
/// use middy::messages::{Message, ValueError};
/// use middy::testing::ManualClock;
/// use middy::events::{Clock, Timestamp};
/// use middy::messages::NoteOn;
/// use std::io;
///
/// let source_clock = Clock::new("test".into(), 1, 1_000_000_000, "manual".into(), None)?;
/// let timestamp = |ticks| Timestamp { ticks, clock: source_clock.clone() };
/// let plan = PlaybackPlan::new(timestamp(100), vec![], false)?;
/// let event = |note, ticks| -> Result<Payload, ValueError> {
///     let note = NoteOn::new(note)?.with_channel(1)?.with_timestamp(timestamp(ticks))?;
///     Ok(note.into())
/// };
/// let expected = [event(60, 100)?, event(62, 100)?, event(64, 120)?];
/// let input = expected.iter().cloned().map(Ok);
/// let mut clock = ManualClock::new(7);
/// let mut sent = Vec::new();
/// let report = play(input, plan, &mut clock, &Cancellation::default(), |item| {
///     sent.push(item.clone());
///     Ok::<_, io::Error>(())
/// }, false)?;
/// assert_eq!(sent, expected);
/// assert_eq!(clock.deadlines_ns(), &[0, 0, 20]);
/// assert_eq!(report.max_lateness_ns, 7);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Default)]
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

    pub fn now_ns(&self) -> u64 {
        self.0.lock().unwrap().now_ns
    }

    /// Advance the clock, returning an error without changing time on overflow.
    pub fn advance(&self, nanoseconds: u64) -> Result<()> {
        let mut state = self.0.lock().unwrap();
        state.now_ns = state
            .now_ns
            .checked_add(nanoseconds)
            .ok_or(Error::Invalid("manual clock overflow".into()))?;
        Ok(())
    }

    /// Deadlines of successful waits, in call order, including repeated deadlines.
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
pub struct InputReport {
    pub next_sequence: u64,
    pub dropped_packets: u64,
    pub dropped_events: u64,
    pub queued_packets: usize,
    pub queued_events: usize,
    pub queued_bytes: usize,
    pub closed: bool,
    pub failure: Option<String>,
}
struct QueuedPacket {
    packet: Packet,
    clock: Clock,
    timestamp_ns: Option<i64>,
    sequence: u64,
    prior_drops: u64,
}
pub struct Input {
    stream: String,
    encoding: Encoding,
    decoder: Decoder,
    packets: VecDeque<QueuedPacket>,
    items: VecDeque<Item>,
    packet_limit: usize,
    event_limit: usize,
    byte_limit: usize,
    bytes: usize,
    sequence: u64,
    dropped: u64,
    reported_drops: u64,
    dropped_events: u64,
    pending_event_loss: u64,
    closed: bool,
    failure: Option<String>,
}
impl Input {
    pub fn new(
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
            bytes: 0,
            sequence: 0,
            dropped: 0,
            reported_drops: 0,
            dropped_events: 0,
            pending_event_loss: 0,
            closed: false,
            failure: None,
        })
    }
    pub fn stream(&self) -> &str {
        &self.stream
    }
    /// Raw packets may contain fragments or malformed content; their encoding must match.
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
        if clock.numerator() != 1
            || clock.denominator() != 1_000_000_000
            || clock.mode() == Some(false) && timestamp_ns.is_some()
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
        if self.packets.len() == self.packet_limit || size > self.byte_limit - self.bytes {
            self.dropped += 1;
            return Ok(false);
        }
        self.bytes += size;
        self.packets.push_back(QueuedPacket {
            packet,
            clock,
            timestamp_ns,
            sequence,
            prior_drops: self.dropped,
        });
        Ok(true)
    }
    /// Simulate missing raw packets even when no later packet arrives.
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
    pub fn receive(&mut self) -> Result<Option<Item>> {
        if self.closed {
            return Err(Error::Closed);
        }
        loop {
            if let Some(item) = self.items.pop_front() {
                self.bytes -= item_size(&item);
                return Ok(Some(item));
            }
            if self.pending_event_loss != 0 {
                let count = std::mem::take(&mut self.pending_event_loss);
                return Ok(Some(self.decoder.loss(
                    0,
                    format!("simulated decoded queue overflow; {count} items dropped"),
                )));
            }
            if let Some(packet) = self.packets.pop_front() {
                self.bytes -= packet_size(&packet.packet);
                self.reported_drops = packet.prior_drops;
                let items = self
                    .decoder
                    .feed_parts(
                        &packet.packet,
                        &packet.clock,
                        packet.timestamp_ns,
                        Some(packet.sequence),
                    )
                    .map_err(|e| Error::Native(e.to_string()))?;
                let mut dropping = false;
                for item in items {
                    let size = item_size(&item);
                    if dropping
                        || self.items.len() == self.event_limit
                        || size > self.byte_limit - self.bytes
                    {
                        dropping = true;
                        self.dropped_events += 1;
                        self.pending_event_loss += 1;
                    } else {
                        self.bytes += size;
                        self.items.push_back(item);
                    }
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
            if let Some(reason) = &self.failure {
                return Err(Error::Worker(reason.clone()));
            }
            return Ok(None);
        }
    }
    pub fn fail(&mut self, reason: &str) {
        if !self.closed && self.failure.is_none() {
            self.failure = Some(reason.chars().take(1024).collect());
        }
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.packets.clear();
        self.items.clear();
        self.bytes = 0;
        self.pending_event_loss = 0;
        self.decoder.reset();
    }
    pub fn snapshot(&self) -> InputReport {
        InputReport {
            next_sequence: self.sequence,
            dropped_packets: self.dropped,
            dropped_events: self.dropped_events,
            queued_packets: self.packets.len(),
            queued_events: self.items.len(),
            queued_bytes: self.bytes,
            closed: self.closed,
            failure: self.failure.clone(),
        }
    }
    fn available(&self) -> Result<()> {
        if self.closed {
            return Err(Error::Closed);
        }
        if let Some(reason) = &self.failure {
            return Err(Error::Worker(reason.clone()));
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct OutputReport {
    pub attempts: u64,
    pub accepted: u64,
    pub queued_packets: usize,
    pub queued_bytes: usize,
    pub closed: bool,
    pub failure: Option<String>,
}
/// A high-level output with a deterministic clock and bounded packet capture.
pub struct Output {
    playback: crate::midi::Output,
    sink: Arc<Mutex<PacketOutput>>,
    clock: ManualClock,
}
impl Output {
    pub fn new(encoding: Encoding, packet_limit: usize, byte_limit: usize) -> Result<Self> {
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

    pub fn clock(&self) -> &ManualClock {
        &self.clock
    }

    pub fn with_clock(mut self, clock: ManualClock) -> Self {
        self.playback.set_test_clock(clock.clone());
        self.clock = clock;
        self
    }

    pub fn send<K>(
        &mut self,
        source: impl OutputSource<K>,
    ) -> std::result::Result<PlaybackReport, PlaybackError<midi::Error>> {
        self.playback.send(source)
    }

    pub fn send_with<K>(
        &mut self,
        source: impl OutputSource<K>,
        options: &PlaybackOptions,
    ) -> std::result::Result<PlaybackReport, PlaybackError<midi::Error>> {
        self.playback.send_with(source, options)
    }

    pub fn silence(&mut self) -> midi::Result<()> {
        self.playback.silence()
    }

    pub fn silence_with(
        &mut self,
        channels: impl IntoIterator<Item = i64>,
        group: i64,
    ) -> midi::Result<()> {
        self.playback.silence_with(channels, group)
    }

    pub fn close(&mut self) -> midi::Result<()> {
        self.playback.close()
    }

    pub fn closed(&self) -> bool {
        self.playback.closed()
    }

    pub fn with_channel(mut self, channel: i64) -> crate::midi::Result<Self> {
        self.playback = self.playback.with_channel(channel)?;
        Ok(self)
    }

    pub fn with_bpm(
        mut self,
        bpm: impl Into<crate::events::Rational>,
    ) -> crate::midi::Result<Self> {
        self.playback = self.playback.with_bpm(bpm)?;
        Ok(self)
    }

    pub fn with_sequence_limit(mut self, limit: usize) -> crate::midi::Result<Self> {
        self.playback = self.playback.with_sequence_limit(limit)?;
        Ok(self)
    }

    pub fn with_sequence_byte_limit(mut self, limit: usize) -> crate::midi::Result<Self> {
        self.playback = self.playback.with_sequence_byte_limit(limit)?;
        Ok(self)
    }

    pub fn fail_next_send(&mut self, accepted: bool, reason: &str) -> Result<()> {
        self.sink.lock().unwrap().fail_next_send(accepted, reason)
    }

    pub fn take_packet(&mut self) -> Option<Packet> {
        self.sink.lock().unwrap().take_packet()
    }

    pub fn drain_packets(&mut self) -> Vec<Packet> {
        self.sink.lock().unwrap().drain_packets()
    }

    pub fn snapshot(&self) -> OutputReport {
        self.sink.lock().unwrap().snapshot()
    }
}

// The Python binding uses the same packet capture at its transport boundary.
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
        for (index, bytes) in packets.iter().enumerate() {
            self.send(Packet::Bytes(bytes.clone()))
                .map_err(|cause| Error::CompoundSend {
                    completed_messages: Some(index),
                    total_messages: packets.len(),
                    cause: Box::new(cause),
                })?;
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
fn item_size(item: &Item) -> usize {
    match item {
        Item::Diagnostic(v) => v.reason.len(),
        Item::Message(e) => match e.as_ref() {
            Payload::Message(v) => v.encoded_len(),
            Payload::Ump(v) => v.encoded_len() * 4,
            Payload::Command(_) => 64,
        },
    }
}
