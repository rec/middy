//! Convenient caller-thread output with exact sequence timing and scoped cleanup.
use crate::events::{Payload, PlaybackError, PlaybackReport, Rational};
#[cfg(test)]
use crate::messages::Beats;
use crate::messages::{self, AnyCommand, AnyMessage, Message, PrimitiveMessage};
use crate::messages::{Chord, Rest, TimedNote};
use crate::midi;
use crate::midi1::{self, DecodeItem, Decoder, OutputChannel, PreparedOutput};
use crate::playback::{Cancellation, MonotonicClock, PlaybackClock};
use crate::transport::{self, Encoding, Packet, Port};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;
#[path = "output_group.rs"]
mod group;
#[doc(hidden)]
pub use group::{DeliveryOutcome, OutputGroup, RecoveryReport};

static BPM: Mutex<Option<Rational>> = Mutex::new(None);

#[doc = midi_doc!(bpm)]
pub fn bpm() -> Option<Rational> {
    *BPM.lock().unwrap_or_else(|p| p.into_inner())
}

#[doc = midi_doc!(set_bpm)]
pub fn set_bpm(value: impl Into<Rational>) -> midi::Result<()> {
    let value = checked_bpm(value.into())?;
    *BPM.lock().unwrap_or_else(|p| p.into_inner()) = Some(value);
    Ok(())
}

#[doc = midi_doc!(clear_bpm)]
pub fn clear_bpm() {
    *BPM.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

fn checked_bpm(value: Rational) -> midi::Result<Rational> {
    if value.numerator() <= 0 {
        return Err(invalid("tempo must be positive").into());
    }
    Ok(value)
}

#[doc = midi_doc!(PlaybackOutput)]
pub trait PlaybackOutput {
    // The router may combine calls for built-in outputs. Keep that optimization
    // internal because custom outputs may observe every call to send.
    #[doc(hidden)]
    fn supports_routing_batches(&self) -> bool {
        false
    }

    #[doc(hidden)]
    fn try_send_routed(
        &mut self,
        _deliveries: &[crate::routing::Delivery],
    ) -> Option<Result<(), (usize, midi::Error)>> {
        None
    }

    #[doc(hidden)]
    fn try_send_routed_stamped(
        &mut self,
        _deliveries: &[crate::routing::Delivery],
        _dispatch: crate::routing::Dispatch<'_>,
    ) -> Option<Result<bool, (usize, midi::Error)>> {
        None
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[doc(hidden)]
    fn inline_send(&mut self) -> Option<crate::routing::InlineSend> {
        None
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[doc(hidden)]
    fn finish_inline(&mut self) {}

    /// Packet encoding used by the output.
    fn encoding(&self) -> Encoding;

    /// Configured channel override, from 1 to 16.
    fn channel(&self) -> Option<u8>;

    #[doc = midi_doc!(PlaybackOutput.bpm)]
    fn bpm(&self) -> Rational {
        self.bpm_override()
            .or_else(bpm)
            .unwrap_or_else(|| 120.into())
    }

    #[doc = midi_doc!(PlaybackOutput.bpm_override)]
    fn bpm_override(&self) -> Option<Rational>;

    /// Maximum input items and scheduled events per untimed batch.
    fn sequence_event_limit(&self) -> usize;

    /// Maximum encoded packet bytes retained in one untimed playback batch.
    fn sequence_byte_limit(&self) -> usize;

    #[doc = midi_doc!(PlaybackOutput.send)]
    fn send<K>(
        &mut self,
        source: impl OutputSource<K>,
    ) -> Result<PlaybackReport, PlaybackError<midi::Error>> {
        self.send_with(source, &PlaybackOptions::default())
    }

    /// Send with playback options scoped to this call.
    fn send_with<K>(
        &mut self,
        source: impl OutputSource<K>,
        options: &PlaybackOptions,
    ) -> Result<PlaybackReport, PlaybackError<midi::Error>>;

    #[doc = midi_doc!(PlaybackOutput.silence)]
    fn silence(&mut self) -> midi::Result<()> {
        self.silence_with(1..=16, 1)
    }

    /// Send All Sound Off on the selected channels, in iteration order.
    fn silence_with(
        &mut self,
        channels: impl IntoIterator<Item = i64>,
        group: i64,
    ) -> midi::Result<()>;

    #[doc = testing_doc!(set_bpm)]
    fn set_bpm(&mut self, bpm: impl Into<Rational>) -> midi::Result<()>;

    #[doc = testing_doc!(clear_bpm)]
    fn clear_bpm(&mut self);

    #[doc = fields_doc!(Output.close)]
    fn close(&mut self) -> midi::Result<()>;

    #[doc = fields_doc!(closed)]
    fn closed(&self) -> bool;
}

macro_rules! impl_playback_output {
    ($output:ty $(, $route:ident $(, $inline:ident, $finish:ident)?)?) => {
        impl PlaybackOutput for $output {
            fn supports_routing_batches(&self) -> bool {
                self.encoding() == Encoding::Midi1Bytes
            }

            $(
                fn try_send_routed(
                    &mut self,
                    deliveries: &[crate::routing::Delivery],
                ) -> Option<Result<(), (usize, midi::Error)>> {
                    self.$route(deliveries)
                }

                fn try_send_routed_stamped(
                    &mut self,
                    deliveries: &[crate::routing::Delivery],
                    dispatch: crate::routing::Dispatch<'_>,
                ) -> Option<Result<bool, (usize, midi::Error)>> {
                    self.try_group_route(deliveries, dispatch)
                }

                $(
                    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
                    fn inline_send(&mut self) -> Option<crate::routing::InlineSend> {
                        self.$inline()
                    }

                    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
                    fn finish_inline(&mut self) {
                        self.$finish();
                    }
                )?
            )?

            fn encoding(&self) -> Encoding {
                self.encoding()
            }

            fn channel(&self) -> Option<u8> {
                self.channel()
            }

            fn bpm_override(&self) -> Option<Rational> {
                self.bpm_override()
            }

            fn sequence_event_limit(&self) -> usize {
                self.sequence_event_limit()
            }

            fn sequence_byte_limit(&self) -> usize {
                self.sequence_byte_limit()
            }

            fn send<K>(
                &mut self,
                source: impl OutputSource<K>,
            ) -> Result<PlaybackReport, PlaybackError<midi::Error>> {
                self.send(source)
            }

            fn send_with<K>(
                &mut self,
                source: impl OutputSource<K>,
                options: &PlaybackOptions,
            ) -> Result<PlaybackReport, PlaybackError<midi::Error>> {
                self.send_with(source, options)
            }

            fn silence_with(
                &mut self,
                channels: impl IntoIterator<Item = i64>,
                group: i64,
            ) -> midi::Result<()> {
                self.silence_with(channels, group)
            }

            fn set_bpm(&mut self, bpm: impl Into<Rational>) -> midi::Result<()> {
                self.set_bpm(bpm)
            }

            fn clear_bpm(&mut self) {
                self.clear_bpm()
            }

            fn close(&mut self) -> midi::Result<()> {
                self.close()
            }

            fn closed(&self) -> bool {
                self.closed()
            }
        }
    };
}

impl_playback_output!(Output, try_route, inline_send, finish_inline);
impl_playback_output!(crate::testing::Output);

#[doc = midi_doc!(Output)]
pub struct Output {
    options: transport::OutputOptions,
    run_in_subprocess: bool,
    subprocess_options: transport::subprocess::SubprocessOptions,
    port: Option<Vec<String>>,
    recover: bool,
    reconnect_window: Duration,
    recovery: RecoveryReport,
    channel: Option<u8>,
    bpm: Option<Rational>,
    sequence_event_limit: usize,
    sequence_byte_limit: usize,
    client: Option<transport::Output>,
    connection: Option<Connection>,
    clock: Box<dyn PlaybackClock>,
    realtime_clock: MonotonicClock,
    state: OutputState,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    inline_state: Option<Arc<Mutex<Option<OutputState>>>>,
    mpe: Option<crate::mpe::PlaybackState>,
    worker_failure: Option<Arc<crate::midi::Error>>,
    closed: bool,
}

#[doc = midi_doc!(DEFAULT_SEQUENCE_EVENT_LIMIT)]
pub const DEFAULT_SEQUENCE_EVENT_LIMIT: usize = 65_536;
#[doc = midi_doc!(DEFAULT_SEQUENCE_BYTE_LIMIT)]
pub const DEFAULT_SEQUENCE_BYTE_LIMIT: usize = 64 * 1024 * 1024;

/// One element of a heterogeneous output sequence. `From` conversions allow
/// notes, rests, messages and packets to be passed directly.
#[derive(Clone, Debug)]
pub enum OutputValue {
    #[doc = fields_doc!(Message)]
    Message(Payload),
    #[doc = midi_doc!(Packet)]
    Packet(Packet),
    #[doc = midi_doc!(TimedNote)]
    TimedNote(TimedNote),
    #[doc = midi_doc!(Chord)]
    Chord(Chord),
    #[doc = midi_doc!(Rest)]
    Rest(Rest),

    #[doc = midi_doc!(Record)]
    Record(crate::archive::Record),
}

type OutputStep = io::Result<Option<OutputValue>>;
type OutputSegment<'a> = (bool, Box<dyn Iterator<Item = OutputStep> + 'a>);

/// Material accepted by Output::send: a scalar, an iterator, an array, a Vec,
/// a Recording, or a tuple of these. Option and io::Result wrap single items.
pub trait OutputSource<Kind> {
    #[doc(hidden)]
    fn is_scalar(&self) -> bool {
        false
    }

    // The trait accepts several forms of send arguments. Its segments and
    // batch boundaries are private to the playback loop.
    #[doc(hidden)]
    fn into_output<'a>(self) -> impl Iterator<Item = OutputSegment<'a>>
    where
        Self: 'a;
}

// Inferred marker for a single value or port pattern. Callers pass the value directly.
#[doc(hidden)]
pub struct Single;
// This marker keeps iterable arguments distinct from the single-value trait impls.
#[doc(hidden)]
pub struct Sequence;
// Tuple arguments infer one marker per source so send can mix values and iterables.
#[doc(hidden)]
pub struct Sources<K>(std::marker::PhantomData<K>);
impl<T: OutputItem> OutputSource<Single> for T {
    fn is_scalar(&self) -> bool {
        true
    }

    fn into_output<'a>(self) -> impl Iterator<Item = OutputSegment<'a>>
    where
        Self: 'a,
    {
        std::iter::once((
            false,
            Box::new(std::iter::once_with(|| self.output_item()))
                as Box<dyn Iterator<Item = OutputStep> + 'a>,
        ))
    }
}
trait OutputItem {
    fn output_item(self) -> OutputStep;
}
impl<T: Into<OutputValue>> OutputItem for T {
    fn output_item(self) -> OutputStep {
        Ok(Some(self.into()))
    }
}
impl<T: OutputItem> OutputItem for Option<T> {
    fn output_item(self) -> OutputStep {
        match self {
            Some(item) => item.output_item(),
            None => Ok(None),
        }
    }
}
impl<T: OutputItem> OutputItem for io::Result<T> {
    fn output_item(self) -> OutputStep {
        self?.output_item()
    }
}
impl<T: OutputItem> OutputItem for crate::events::GapItem<T> {
    fn output_item(self) -> OutputStep {
        match self {
            Self::Item(i) => {
                let Some(value) = i.output_item()? else {
                    return Ok(None);
                };
                let message = match &value {
                    OutputValue::Message(message) => Some(message),
                    OutputValue::Record(crate::archive::Record::Event(message)) => Some(&**message),
                    _ => None,
                };
                if message.is_some_and(|m| m.timestamp().is_some()) {
                    return Err(invalid("with_gap requires untimestamped items"));
                }
                Ok(Some(value))
            }
            Self::Rest(rest) => rest.output_item(),
        }
    }
}
impl OutputItem for crate::files::Record {
    fn output_item(self) -> OutputStep {
        match self {
            crate::files::Record::Archive(record) => record.output_item(),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "use Reader::timed for MIDI-file playback",
            )),
        }
    }
}
impl OutputItem for crate::live::Item {
    fn output_item(self) -> OutputStep {
        match self {
            crate::live::Item::Message(message) => (*message).output_item(),
            crate::live::Item::Diagnostic(diagnostic) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}: {:?} at packet {} (lost {}): {}",
                    diagnostic.stream,
                    diagnostic.kind,
                    diagnostic.packet,
                    diagnostic.lost,
                    diagnostic.reason
                ),
            )),
        }
    }
}
impl<I: Iterator> OutputSource<Sequence> for I
where
    I::Item: OutputItem,
{
    fn into_output<'a>(self) -> impl Iterator<Item = OutputSegment<'a>>
    where
        Self: 'a,
    {
        std::iter::once((
            true,
            Box::new(self.map(OutputItem::output_item))
                as Box<dyn Iterator<Item = OutputStep> + 'a>,
        ))
    }
}
// A blanket IntoIterator impl would silently discard Err and make Option
// introduce a new timing origin between adjacent scalar arguments.
#[doc(hidden)]
pub struct Collection;
trait PlaybackCollection: IntoIterator {}
impl<T> PlaybackCollection for Vec<T> {}
impl<T, const N: usize> PlaybackCollection for [T; N] {}
impl PlaybackCollection for crate::Recording {}

impl<C: PlaybackCollection> OutputSource<Collection> for C
where
    C::Item: OutputItem,
{
    fn into_output<'a>(self) -> impl Iterator<Item = OutputSegment<'a>>
    where
        Self: 'a,
    {
        std::iter::once(self).flatten().into_output()
    }
}
impl From<crate::archive::Record> for OutputValue {
    fn from(value: crate::archive::Record) -> Self {
        Self::Record(value)
    }
}
macro_rules! tuple_sources {
    ($value:ident: $kind:ident) => {};
    ($head:ident: $key:ident, $($value:ident: $kind:ident),+) => {
        tuple_sources!(@impl $head: $key, $($value: $kind),+);
        tuple_sources!($($value: $kind),+);
    };
    (@impl $($value:ident: $kind:ident),+) => {
        impl<$($value: OutputSource<$kind>, $kind),+> OutputSource<Sources<($($kind,)+)>> for ($($value,)+) {
            #[allow(non_snake_case)]
            fn into_output<'a>(self) -> impl Iterator<Item = OutputSegment<'a>> where Self: 'a {
                let ($($value,)+) = self;
                std::iter::empty()$(.chain($value.into_output()))+
            }
        }
    };
}
tuple_sources!(
    A: KA, B: KB, C: KC, D: KD, E: KE, F: KF,
    G: KG, H: KH, I: KI, J: KJ, K: KK, L: KL
);

/// Options for one call to Output::send_with.
#[derive(Clone, Default)]
pub struct PlaybackOptions {
    #[doc = fields_doc!(origin)]
    pub origin: Option<crate::events::Timestamp>,
    #[doc = midi_doc!(mappings)]
    pub mappings: Vec<crate::playback::Mapping>,
    #[doc = fields_doc!(cancellation)]
    pub cancel: Cancellation,
    #[doc = midi_doc!(allow_rounding)]
    pub allow_rounding: bool,
    #[doc = midi_doc!(metrics)]
    pub metrics: bool,
}

impl Default for Output {
    fn default() -> Self {
        Self::new()
    }
}
impl Output {
    pub(crate) fn testing(
        encoding: Encoding,
        sink: Arc<Mutex<crate::testing::PacketOutput>>,
        clock: crate::testing::ManualClock,
    ) -> Self {
        let mut output = Self::new();
        output.options.encoding = encoding;
        output.connection = Some(Connection::Test(sink));
        output.clock = Box::new(clock);
        output
    }

    pub(crate) fn set_test_clock(&mut self, clock: crate::testing::ManualClock) {
        self.clock = Box::new(clock);
    }

    /// Construction opens no ports and creates no transport workers.
    pub fn new() -> Self {
        let realtime_clock = MonotonicClock::default();
        Self {
            options: transport::OutputOptions::default(),
            run_in_subprocess: false,
            subprocess_options: Default::default(),
            port: None,
            recover: true,
            reconnect_window: Duration::from_millis(500),
            recovery: RecoveryReport::default(),
            channel: None,
            bpm: None,
            sequence_event_limit: DEFAULT_SEQUENCE_EVENT_LIMIT,
            sequence_byte_limit: DEFAULT_SEQUENCE_BYTE_LIMIT,
            client: None,
            connection: None,
            clock: Box::new(realtime_clock.clone()),
            realtime_clock,
            state: OutputState::default(),
            #[cfg(any(target_os = "macos", feature = "inline-forward"))]
            inline_state: None,
            mpe: None,
            worker_failure: None,
            closed: false,
        }
    }
    /// Packet encoding used by the output.
    pub fn encoding(&self) -> Encoding {
        self.options.encoding
    }

    /// Configured channel override, from 1 to 16.
    pub fn channel(&self) -> Option<u8> {
        self.channel
    }

    #[doc = midi_doc!(PlaybackOutput.bpm)]
    pub fn bpm(&self) -> Rational {
        PlaybackOutput::bpm(self)
    }

    #[doc = midi_doc!(PlaybackOutput.bpm_override)]
    pub fn bpm_override(&self) -> Option<Rational> {
        self.bpm
    }

    /// Maximum input items and scheduled events per untimed batch.
    pub fn sequence_event_limit(&self) -> usize {
        self.sequence_event_limit
    }

    /// Maximum encoded packet bytes retained in one untimed playback batch.
    pub fn sequence_byte_limit(&self) -> usize {
        self.sequence_byte_limit
    }

    /// Limit input items and scheduled events per untimed batch.
    pub fn with_sequence_event_limit(mut self, limit: usize) -> crate::midi::Result<Self> {
        if limit == 0 {
            return Err(invalid("sequence limit must be positive").into());
        }
        self.sequence_event_limit = limit;
        Ok(self)
    }
    /// Limit encoded packet bytes retained in one untimed playback batch.
    pub fn with_sequence_byte_limit(mut self, limit: usize) -> crate::midi::Result<Self> {
        if limit == 0 {
            return Err(invalid("sequence byte limit must be positive").into());
        }
        self.sequence_byte_limit = limit;
        Ok(self)
    }
    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(mut self, channel: i64) -> crate::midi::Result<Self> {
        if !(1..=16).contains(&channel) {
            return Err(invalid("channel must be in 1..=16").into());
        }
        self.channel = Some(channel as u8);
        Ok(self)
    }
    #[doc = fields_doc!(with_bpm)]
    pub fn with_bpm(mut self, bpm: impl Into<Rational>) -> crate::midi::Result<Self> {
        self.set_bpm(bpm)?;
        Ok(self)
    }

    /// Set the tempo for subsequent sends. Each send borrows the output
    /// exclusively, so its tempo stays fixed throughout playback.
    pub fn set_bpm(&mut self, bpm: impl Into<Rational>) -> crate::midi::Result<()> {
        self.bpm = Some(checked_bpm(bpm.into())?);
        Ok(())
    }

    #[doc = testing_doc!(clear_bpm)]
    pub fn clear_bpm(&mut self) {
        self.bpm = None;
    }
    /// Follow all outputs matching any exact name or case-sensitive wildcard pattern (only `*`).
    /// Omitting this option opens the first output. An empty collection selects none.
    /// Empty strings are invalid. Sending fails while no endpoint matches.
    /// Use connect(&port) to open one endpoint from a discovery snapshot.
    pub fn with_port<K>(
        mut self,
        patterns: impl crate::input::PortPatterns<K>,
    ) -> crate::midi::Result<Self> {
        if self.connection.is_some() || self.closed {
            return Err(invalid("output is already connected or closed").into());
        }
        let patterns = patterns.into_patterns();
        if patterns.iter().any(String::is_empty) {
            return Err(invalid("port pattern must not be empty").into());
        }
        self.port = Some(patterns);
        Ok(self)
    }

    #[doc = midi_doc!(Output.with_recover)]
    pub fn with_recover(mut self, recover: bool) -> midi::Result<Self> {
        if self.connection.is_some() || self.closed {
            return Err(invalid("output is already connected or closed").into());
        }
        self.recover = recover;
        Ok(self)
    }

    #[doc = midi_doc!(Output.with_reconnect_window)]
    pub fn with_reconnect_window(mut self, window: Duration) -> midi::Result<Self> {
        if self.connection.is_some() || self.closed {
            return Err(invalid("output is already connected or closed").into());
        }
        crate::input::checked_deadline(window, "reconnect window")?;
        self.reconnect_window = window;
        Ok(self)
    }

    #[doc = midi_doc!(Output.recovery)]
    pub fn recovery(&self) -> RecoveryReport {
        if let Some(Connection::Group(group)) = &self.connection {
            group.recovery()
        } else {
            self.recovery
        }
    }

    #[doc = fields_doc!(with_subprocess)]
    pub fn with_subprocess(mut self, enabled: bool) -> crate::midi::Result<Self> {
        if self.client.is_some() || self.connection.is_some() || self.closed {
            return Err(invalid("configure subprocess before discovery or connection").into());
        }
        self.run_in_subprocess = enabled;
        Ok(self)
    }
    #[doc = fields_doc!(with_subprocess_options)]
    pub fn with_subprocess_options(
        mut self,
        options: transport::subprocess::SubprocessOptions,
    ) -> crate::midi::Result<Self> {
        if self.client.is_some() || self.connection.is_some() || self.closed {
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
    /// Select advanced backend/encoding options before discovery or connection.
    pub fn with_transport(
        mut self,
        options: transport::OutputOptions,
    ) -> crate::midi::Result<Self> {
        if self.client.is_some() || self.connection.is_some() || self.closed {
            return Err(invalid("configure transport before discovery or connection").into());
        }
        self.options = options;
        Ok(self)
    }
    #[doc = midi_doc!(Output.ports)]
    pub fn ports(&mut self) -> crate::midi::Result<Vec<Port>> {
        transport::ensure_control_thread().map_err(crate::midi::Error::Transport)?;
        self.client()?
            .ports()
            .map_err(crate::midi::Error::Transport)
    }
    #[doc = midi_doc!(Output.connect)]
    pub fn connect(mut self, port: &Port) -> crate::midi::Result<Self> {
        transport::ensure_control_thread().map_err(crate::midi::Error::Transport)?;
        self.client()?;
        let client = self.client.take().expect("initialized output client");
        self.connection =
            Some(Connection::Native(client.connect(port).map_err(|e| {
                io::Error::from(crate::midi::Error::Connect(e))
            })?));
        Ok(self)
    }
    #[doc = midi_doc!(Output.open)]
    pub fn open(mut self) -> crate::midi::Result<Self> {
        transport::ensure_control_thread().map_err(crate::midi::Error::Transport)?;
        self.ensure_open()?;
        Ok(self)
    }
    #[doc = midi_doc!(Output.create_virtual)]
    pub fn create_virtual(mut self, name: &str) -> crate::midi::Result<Self> {
        transport::ensure_control_thread().map_err(crate::midi::Error::Transport)?;
        self.client()?;
        let client = self.client.take().expect("initialized output client");
        self.connection = Some(Connection::Native(
            client
                .create_virtual(name)
                .map_err(crate::midi::Error::Connect)?,
        ));
        Ok(self)
    }
    #[doc = midi_doc!(PlaybackOutput.send)]
    pub fn send<K>(
        &mut self,
        source: impl OutputSource<K>,
    ) -> Result<crate::playback::Report, crate::playback::Failure<crate::midi::Error>> {
        self.play(source, &PlaybackOptions::default(), true)
    }

    /// Send with playback options scoped to this call.
    pub fn send_with<K>(
        &mut self,
        source: impl OutputSource<K>,
        options: &PlaybackOptions,
    ) -> Result<crate::playback::Report, crate::playback::Failure<crate::midi::Error>> {
        self.play(source, options, false)
    }

    fn try_route(
        &mut self,
        deliveries: &[crate::routing::Delivery],
    ) -> Option<Result<(), (usize, midi::Error)>> {
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        self.finish_inline();
        let port = self.routed_port()?;
        let packets = RoutedBytes::prepare(
            deliveries,
            self.channel,
            self.sequence_event_limit,
            self.sequence_byte_limit,
        )?;
        if transport::ensure_control_thread().is_err() || !packets.preflight(&self.state) {
            return None;
        }
        let result = packets.send(port);
        let completed = packets.completed(&result);
        Some(
            packets
                .confirm(&mut self.state, completed)
                .map_err(|error| (completed, error.into()))
                .and_then(|()| result.map_err(|error| (completed, byte_batch_cause(error)))),
        )
    }

    fn try_group_route(
        &mut self,
        deliveries: &[crate::routing::Delivery],
        dispatch: crate::routing::Dispatch<'_>,
    ) -> Option<Result<bool, (usize, midi::Error)>> {
        if self.mpe.is_some() || self.closed || (!self.recover && self.port.is_none()) {
            return None;
        }
        if let Err(error) = transport::ensure_control_thread() {
            return Some(Err((0, midi::Error::Transport(error))));
        }
        if self.connection.is_none() {
            if let Err(error) = self.ensure_open() {
                return Some(Err((0, error.into())));
            }
        }
        let Some(Connection::Group(group)) = &mut self.connection else {
            return None;
        };
        group.route(deliveries, self.channel, self.sequence_byte_limit, dispatch)
    }

    fn routed_port(&self) -> Option<&transport::OutputConnection> {
        if self.closed
            || self.run_in_subprocess
            || self.mpe.is_some()
            || self.encoding() != Encoding::Midi1Bytes
        {
            return None;
        }
        let Some(Connection::Native(port)) = &self.connection else {
            return None;
        };
        Some(port)
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    fn inline_send(&mut self) -> Option<crate::routing::InlineSend> {
        transport::ensure_control_thread().ok()?;
        let sender = self.routed_port()?.inline_sender()?;
        Some(self.start_inline(move |bytes| sender.try_send(bytes)))
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    fn start_inline(
        &mut self,
        mut send: impl FnMut(&[u8]) -> Option<transport::Result<()>> + Send + 'static,
    ) -> crate::routing::InlineSend {
        self.finish_inline();
        let tracker = Arc::new(Mutex::new(Some(std::mem::take(&mut self.state))));
        self.inline_state = Some(Arc::clone(&tracker));
        let channel = self.channel;
        let byte_limit = self.sequence_byte_limit;
        Box::new(move |delivery| {
            let bytes = RoutedBytes::prepare_packet(delivery, channel, byte_limit)?;
            let mut tracker = tracker.lock().unwrap_or_else(|p| p.into_inner());
            let tracker = tracker.as_mut()?;
            tracker
                .check_packets(std::iter::once(bytes.as_slice()))
                .ok()?;
            let result = send(&bytes)?.map_err(midi::Error::Send);
            if byte_batch_completed(1, &result) == 1 {
                if let Err(error) = tracker.feed(&bytes) {
                    return Some(Err(error.into()));
                }
            }
            Some(result.map_err(byte_batch_cause))
        })
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    fn finish_inline(&mut self) {
        if let Some(tracker) = self.inline_state.take() {
            self.state = tracker
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
                .expect("inline state belongs to this output");
        }
    }

    fn play<K>(
        &mut self,
        source: impl OutputSource<K>,
        options: &PlaybackOptions,
        batch: bool,
    ) -> Result<PlaybackReport, PlaybackError<midi::Error>> {
        use crate::playback::{Cause, Failure, Planner, Report};
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        self.finish_inline();
        let bpm = self.bpm();
        let recover = self.recover && source.is_scalar();
        let mut histogram = options.metrics.then(crate::metrics::Histogram::default);
        let mut report = Report {
            lateness: histogram.as_ref().map(|h| Box::new(h.snapshot())),
            ..Report::default()
        };
        let mut origin_ns = None;
        let mut elapsed = Rational::from(0);
        let result = (|| {
            transport::ensure_control_thread()
                .map_err(|e| Cause::Send(crate::midi::Error::Transport(e)))?;
            if self.closed {
                return Err(Cause::Send(midi::Error::Closed));
            }
            let cancel = &options.cancel;
            if cancel.cancelled() {
                report.cancelled = true;
                return Ok(());
            }
            let mut segments = source.into_output().peekable();
            while let Some((timestamps, mut segment)) = segments.next() {
                if cancel.cancelled() {
                    report.cancelled = true;
                    break;
                }
                let mut timing = crate::playback::SourceTiming::new(self.sequence_event_limit);
                let mut values = std::iter::from_fn(|| {
                    while !cancel.cancelled() {
                        let next = match segment.next() {
                            Some(Err(error)) => return Some(Err(error)),
                            _ if cancel.cancelled() => return None,
                            Some(Ok(None)) => continue,
                            Some(Ok(Some(value))) => value,
                            None if !timestamps
                                && segments.peek().is_some_and(|(timed, _)| !timed) =>
                            {
                                segment = segments.next().expect("peeked scalar segment").1;
                                continue;
                            }
                            None => return None,
                        };
                        let value = match next {
                            OutputValue::Record(record) => {
                                replay_message(Ok(record)).map(|v| v.map(OutputValue::Message))
                            }
                            value => Some(Ok(value)),
                        };
                        if let Some(value) = value {
                            return Some(value.and_then(|v| {
                                timing.accept(Some(timestamps && matches!(&v, OutputValue::Message(m) if m.timestamp().is_some())))?;
                                Ok(v)
                            }));
                        }
                        if let Err(error) = timing.accept(None) {
                            return Some(Err(error));
                        }
                    }
                    None
                });
                let Some(first) = values.next() else {
                    if cancel.cancelled() {
                        report.cancelled = true;
                        break;
                    }
                    continue;
                };
                let first = first.map_err(Cause::Source)?;
                let timed = timestamps
                    && matches!(&first, OutputValue::Message(m) if m.timestamp().is_some());
                if timed {
                    let OutputValue::Message(first) = first else {
                        unreachable!()
                    };
                    let origin = options
                        .origin
                        .clone()
                        .or_else(|| first.timestamp().cloned())
                        .expect("timestamped message");
                    let mut planner =
                        Planner::new(origin, options.mappings.clone(), options.allow_rounding)
                            .map_err(Cause::Source)?;
                    let mut duration = Rational::from(0);
                    for value in std::iter::once(Ok(OutputValue::Message(first))).chain(values) {
                        let value = value.map_err(Cause::Source)?;
                        if cancel.cancelled() {
                            report.cancelled = true;
                            break;
                        }
                        let OutputValue::Message(message) = value else {
                            unreachable!("source timing checked before dispatch");
                        };
                        let planned = planner.deadline(&message).map_err(Cause::Source)?;
                        duration = Rational::new(i128::from(planned.delay_ns), 1)
                            .and_then(|ns| ns.checked_sub(planned.rounding_error_ns))
                            .and_then(|ns| ns.multiply(1, 1_000_000_000))
                            .map_err(Cause::Source)?;
                        let (offset, rounded) = elapsed
                            .checked_add(duration)
                            .and_then(nanoseconds)
                            .map_err(Cause::Source)?;
                        let prepared = self.prepare_message(message).map_err(Cause::Source)?;
                        self.ensure_open().map_err(|e| Cause::Send(e.into()))?;
                        let start = *origin_ns.get_or_insert_with(|| self.clock.now_ns());
                        if !self.emit(
                            start,
                            (offset, Some(prepared), rounded),
                            cancel,
                            &mut report,
                            &mut histogram,
                        )? {
                            break;
                        }
                    }
                    report.cancelled |= cancel.cancelled();
                    elapsed = elapsed.checked_add(duration).map_err(Cause::Source)?;
                } else {
                    let ordinary = std::iter::once(Ok(first)).chain(values);
                    let plan = self
                        .prepare(ordinary, &mut elapsed, bpm)
                        .map_err(Cause::Source)?;
                    if cancel.cancelled() {
                        report.cancelled = true;
                        break;
                    }
                    if plan.iter().any(|(_, p, _)| p.is_some()) {
                        self.ensure_open().map_err(|e| Cause::Send(e.into()))?;
                    }
                    let start = *origin_ns.get_or_insert_with(|| self.clock.now_ns());
                    let end = plan.last().expect("final sequence deadline").0;
                    // Validate the final absolute deadline before this sequence sends.
                    start
                        .checked_add(end)
                        .ok_or_else(|| Cause::Source(invalid("sequence deadline overflow")))?;
                    if let (
                        true,
                        Some(Connection::Group(group)),
                        [(0, Some(Prepared::Packet(packet)), false), (0, None, false)],
                    ) = (recover, &mut self.connection, plan.as_slice())
                    {
                        if let Some(lateness) = report
                            .wait(
                                &mut *self.clock,
                                start,
                                cancel,
                                |clock, deadline, cancel| clock.wait_until(deadline, cancel),
                            )
                            .map_err(Cause::Source)?
                        {
                            let outcome = group.send_immediate(packet).map_err(Cause::Send)?;
                            report
                                .delivery(outcome, lateness, &mut histogram)
                                .map_err(Cause::Source)?;
                        }
                        report.cancelled |= cancel.cancelled();
                        break;
                    }
                    // Only default live sends have no external cancellation,
                    // clock observers or per-event histogram to service.
                    let batch = batch
                        && !self.run_in_subprocess
                        && matches!(
                            self.connection,
                            Some(Connection::Native(_) | Connection::Group(_))
                        );
                    let mut events = plan.into_iter();
                    while !events.as_slice().is_empty() {
                        if batch {
                            if let Some((offset, packets)) = Self::take_batch(&mut events) {
                                if !self.emit_batch(start, offset, packets, cancel, &mut report)? {
                                    break;
                                }
                                continue;
                            }
                        }
                        let event = events.next().expect("nonempty plan");
                        if !self.emit(start, event, cancel, &mut report, &mut histogram)? {
                            break;
                        }
                    }
                }
                if report.cancelled {
                    break;
                }
            }
            Ok(())
        })();
        match (result, self.finish_mpe()) {
            (Ok(()), Ok(())) => Ok(report),
            (Err(cause), Ok(())) => Err(Failure { report, cause }),
            (result, Err(error)) => Err(Failure {
                report,
                cause: Cause::Cleanup {
                    error,
                    trigger: result.err().map(Box::new),
                },
            }),
        }
    }
    #[doc = midi_doc!(PlaybackOutput.silence)]
    pub fn silence(&mut self) -> crate::midi::Result<()> {
        PlaybackOutput::silence(self)
    }

    /// Send All Sound Off on the selected channels, in iteration order.
    pub fn silence_with(
        &mut self,
        channels: impl IntoIterator<Item = i64>,
        group: i64,
    ) -> crate::midi::Result<()> {
        transport::ensure_control_thread().map_err(crate::midi::Error::Transport)?;
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        self.finish_inline();
        if self.closed {
            return Err(crate::midi::Error::Closed);
        }
        let packets = silence_packets(
            self.options.encoding,
            group,
            || Ok(channels.into_iter().map(Ok)),
            std::convert::identity,
        )?;
        if !packets.is_empty() {
            self.ensure_open()?;
        }
        for packet in packets {
            self.transmit(Prepared::Packet(packet))?;
        }
        Ok(())
    }

    #[doc = midi_doc!(Output.closed)]
    pub fn closed(&self) -> bool {
        self.closed || self.worker_failure().is_some()
    }
    #[doc = midi_doc!(Output.worker_failure)]
    pub fn worker_failure(&self) -> Option<Arc<crate::midi::Error>> {
        match &self.connection {
            Some(Connection::Group(group)) => group.failure(),
            Some(Connection::Native(connection)) => connection
                .worker_failure()
                .map(|e| Arc::new(crate::midi::Error::Transport(e))),
            _ => None,
        }
        .or_else(|| {
            self.client
                .as_ref()?
                .worker_failure()
                .map(|e| Arc::new(crate::midi::Error::Transport(e)))
        })
        .or_else(|| self.worker_failure.clone())
    }
    #[doc = fields_doc!(Output.close)]
    pub fn close(&mut self) -> crate::midi::Result<()> {
        transport::ensure_control_thread().map_err(crate::midi::Error::Transport)?;
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        self.finish_inline();
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        let mut result = self.finish_mpe().map_err(io::Error::from);
        if self.connection.is_some() {
            for packet in std::mem::take(&mut self.state).cleanup() {
                if let Err(error) = self.transmit(Prepared::Packet(packet)) {
                    if result.is_ok() {
                        result = Err(error);
                    }
                    if matches!(&self.connection, Some(Connection::Native(c)) if c.worker_failure().is_some())
                    {
                        break;
                    }
                }
            }
        }
        self.worker_failure = self.worker_failure();
        self.client = None;
        if let Some(connection) = self.connection.take() {
            let closed = connection
                .close(&mut self.recovery)
                .map_err(io::Error::from);
            if result.is_ok() {
                result = closed;
            } else if let Err(error) = closed {
                report(&error);
            }
        }
        result.map_err(crate::midi::Error::from)
    }
    fn client(&mut self) -> io::Result<&transport::Output> {
        if self.closed || self.connection.is_some() {
            return Err(invalid("output is connected or closed"));
        }
        if self.worker_failure.is_some() {
            return Err(crate::midi::Error::Closed.into());
        }
        if self.client.is_none() {
            self.client = Some(
                if self.run_in_subprocess {
                    transport::Output::new_subprocess(self.options, self.subprocess_options.clone())
                } else {
                    transport::Output::new(self.options)
                }
                .map_err(|e| io::Error::from(crate::midi::Error::Init(e)))?,
            );
        }
        Ok(self.client.as_ref().expect("initialized output client"))
    }
    fn ensure_open(&mut self) -> io::Result<()> {
        if self.closed {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "output is closed",
            ));
        }
        if self.connection.is_none() {
            if self.recover || self.port.is_some() {
                let patterns = self.port.clone();
                self.client()?;
                let client = self.client.take().expect("initialized output client");
                let diagnostics = client.worker_diagnostics();
                let subprocess = self
                    .run_in_subprocess
                    .then(|| self.subprocess_options.clone());
                let group = if self.recover {
                    OutputGroup::recovering(client, patterns, subprocess, self.reconnect_window)
                } else {
                    OutputGroup::new(
                        client,
                        patterns.expect("configured output patterns"),
                        subprocess,
                    )
                }
                .inspect_err(|_| self.retain_open_failure(&diagnostics))?;
                self.connection = Some(Connection::Group(Box::new(group)));
                return Ok(());
            }
            let ports = self.ports()?;
            let selected = transport::selection::select_port(&ports, None)?;
            let client = self.client.take().expect("discovery initialized client");
            let diagnostics = client.worker_diagnostics();
            self.connection = Some(Connection::Native(client.connect(selected).map_err(
                |e| {
                    self.retain_open_failure(&diagnostics);
                    io::Error::from(crate::midi::Error::Connect(e))
                },
            )?));
        }
        Ok(())
    }
    fn retain_open_failure(&mut self, diagnostics: &transport::WorkerDiagnostics) {
        self.worker_failure = diagnostics
            .failure()
            .map(|error| Arc::new(crate::midi::Error::Transport(error)));
    }
    fn prepare(
        &self,
        values: impl IntoIterator<Item = io::Result<OutputValue>>,
        elapsed: &mut Rational,
        bpm: Rational,
    ) -> io::Result<Vec<(u64, Option<Prepared>, bool)>> {
        if self.closed {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "output is closed",
            ));
        }
        let mut plan = Vec::new();
        let mut bytes_remaining = self.sequence_byte_limit;
        for (index, value) in values.into_iter().enumerate() {
            if index >= self.sequence_event_limit {
                return Err(sequence_event_limit_error());
            }
            let (start, rounded) = nanoseconds(*elapsed)?;
            let prepared_before = plan.len();
            match value? {
                OutputValue::Record(_) => {
                    return Err(invalid("archive record requires source normalization"))
                }
                OutputValue::TimedNote(note) => {
                    self.prepare_notes(std::slice::from_ref(&note), elapsed, &mut plan, bpm)?;
                }
                OutputValue::Chord(chord) => {
                    self.prepare_notes(chord.notes(), elapsed, &mut plan, bpm)?;
                }
                OutputValue::Rest(rest) => {
                    *elapsed = elapsed.checked_add(rest.duration().seconds(Some(bpm))?)?
                }
                OutputValue::Message(message) => {
                    plan.push((start, Some(self.prepare_message(message)?), rounded))
                }
                OutputValue::Packet(packet) => {
                    transport::validate_packet(self.options.encoding, &packet)
                        .map_err(transport_error)?;
                    plan.push((start, Some(Prepared::Packet(packet)), rounded));
                }
            }
            if plan.len() > self.sequence_event_limit {
                return Err(sequence_event_limit_error());
            }
            for (_, packet, _) in &plan[prepared_before..] {
                if let Some(packet) = packet {
                    bytes_remaining = bytes_remaining
                        .checked_sub(packet.wire_bytes())
                        .ok_or_else(|| {
                            invalid("untimed playback exceeds the sequence byte limit")
                        })?;
                }
            }
        }
        plan.push((nanoseconds(*elapsed)?.0, None, false));
        Ok(plan)
    }
    fn prepare_notes(
        &self,
        notes: &[TimedNote],
        elapsed: &mut Rational,
        plan: &mut Vec<(u64, Option<Prepared>, bool)>,
        bpm: Rational,
    ) -> io::Result<()> {
        let remaining = self.sequence_event_limit - plan.len();
        crate::sequence::check_event_limit(notes, remaining)?;
        let notes = notes
            .iter()
            .map(|note| note.resolve(Some(bpm)))
            .collect::<io::Result<Vec<_>>>()?;
        let crate::sequence::NoteSchedule {
            events,
            duration,
            members,
        } = crate::sequence::schedule_notes(&notes, self.channel, self.options.encoding)?;
        let count = events.len();
        for (index, (offset, message)) in events.into_iter().enumerate() {
            let at = elapsed.checked_add(offset)?;
            let prepared = if members == 0 {
                self.prepare_message(message)?
            } else {
                Prepared::Mpe {
                    packet: Box::new(self.prepare_message(message.clone())?),
                    message,
                    start: (index == 0).then_some(members),
                    end: index + 1 == count,
                }
            };
            let (deadline, rounded) = nanoseconds(at)?;
            plan.push((deadline, Some(prepared), rounded));
        }
        *elapsed = elapsed.checked_add(duration)?;
        Ok(())
    }
    fn prepare_message(&self, message: Payload) -> io::Result<Prepared> {
        Self::prepare_message_for(message, self.options.encoding, self.channel)
    }

    fn prepare_message_for(
        message: Payload,
        encoding: Encoding,
        channel: Option<u8>,
    ) -> io::Result<Prepared> {
        if encoding == Encoding::Midi1Bytes {
            let prepared =
                midi1::prepare_output(Cow::Owned(message), OutputChannel::Resolve(channel))?;
            return Ok(match prepared {
                PreparedOutput::Message(bytes) => Prepared::Packet(Packet::Bytes(bytes)),
                PreparedOutput::Command(packets) => Prepared::Command(packets),
            });
        }
        message.validate()?;
        let message = message.resolve_channel(channel)?;
        match message {
            Payload::Message(message) => {
                use crate::ump::UmpValue;
                let packet = Packet::Ump(message.encode_words()?);
                transport::validate_packet(encoding, &packet).map_err(transport_error)?;
                Ok(Prepared::Packet(packet))
            }
            Payload::Command(command) => {
                use crate::ump::UmpValue;
                let packet = Packet::Ump(Payload::Command(command).encode_words()?);
                transport::validate_packet(encoding, &packet).map_err(transport_error)?;
                Ok(Prepared::Packet(packet))
            }
            Payload::Ump(message) => {
                use crate::ump::{PacketValue, UmpValue};
                if matches!(
                    message,
                    PacketValue::Opaque(_)
                        | PacketValue::DeltaClockstamp(_)
                        | PacketValue::DeltaClockstampTicksPerQuarter(_)
                ) || matches!(&message, PacketValue::Stream(m) if matches!(m.status(),32|33))
                {
                    return Err(invalid(
                        "opaque and file-only UMP require explicit raw packets",
                    ));
                }

                let packet = Packet::Ump(message.encode_words()?);
                transport::validate_packet(encoding, &packet).map_err(transport_error)?;
                Ok(Prepared::Packet(packet))
            }
        }
    }
    fn take_batch(
        events: &mut std::vec::IntoIter<(u64, Option<Prepared>, bool)>,
    ) -> Option<(u64, Vec<Vec<u8>>)> {
        let pending = events.as_slice();
        let deadline = Self::channel_deadline(pending.first()?)?;
        let count = pending
            .iter()
            .take(128)
            .take_while(|event| Self::channel_deadline(event) == Some(deadline))
            .count();
        if count < 2 {
            return None;
        }
        Some((
            deadline,
            events
                .by_ref()
                .take(count)
                .map(|(_, packet, _)| {
                    let Some(Prepared::Packet(Packet::Bytes(bytes))) = packet else {
                        unreachable!()
                    };
                    bytes
                })
                .collect(),
        ))
    }

    fn channel_deadline(event: &(u64, Option<Prepared>, bool)) -> Option<u64> {
        let (deadline, Some(Prepared::Packet(Packet::Bytes(bytes))), false) = event else {
            return None;
        };
        match bytes.as_slice() {
            [0xc0..=0xdf, 0..=127] | [0x80..=0xbf | 0xe0..=0xef, 0..=127, 0..=127] => {
                Some(*deadline)
            }
            _ => None,
        }
    }

    fn emit_batch(
        &mut self,
        start: u64,
        offset: u64,
        packets: Vec<Vec<u8>>,
        cancel: &Cancellation,
        report: &mut PlaybackReport,
    ) -> Result<bool, crate::playback::Cause<midi::Error>> {
        use crate::playback::Cause;
        let Some(_) = self.wait(start, offset, cancel, report)? else {
            return Ok(false);
        };
        let deadline = start + offset;
        if let Some(Connection::Group(group)) = &mut self.connection {
            let mut dispatch = None;
            if let Some(result) = group.try_send_simultaneous(&packets, &mut dispatch) {
                let completed = match &result {
                    Ok(()) => packets.len(),
                    Err(midi::Error::BroadcastSend(progress)) => match &*progress.cause {
                        midi::Error::Send(transport::Error::CompoundSend {
                            completed_messages,
                            ..
                        }) => completed_messages.unwrap_or(0).min(packets.len()),
                        _ => 0,
                    },
                    Err(_) => 0,
                };
                let at = dispatch.map_or(deadline, |at| self.realtime_clock.at_ns(at));
                for _ in 0..completed {
                    report
                        .sent(at.saturating_sub(deadline), false, &mut None)
                        .map_err(Cause::Source)?;
                }
                return result.map(|()| true).map_err(Cause::Send);
            }
        }
        // If a limit could be exceeded, send individually up to the exact failure.
        if matches!(self.connection, Some(Connection::Group(_)))
            || self
                .state
                .check_packets(packets.iter().map(Vec::as_slice))
                .is_err()
        {
            for bytes in packets {
                let dispatch = self.clock.now_ns();
                self.transmit(Prepared::Packet(Packet::Bytes(bytes)))
                    .map_err(|e| Cause::Send(e.into()))?;
                report
                    .sent(dispatch.saturating_sub(deadline), false, &mut None)
                    .map_err(Cause::Source)?;
            }
            return Ok(true);
        }
        let mut dispatch_ns = None;
        let result = match self.connection.as_mut().expect("connected") {
            Connection::Native(connection) => {
                let mut dispatch = None;
                let result = connection.send_byte_batch_with_timing(
                    &packets,
                    transport::SendReply::recv,
                    Some(&mut dispatch),
                );
                dispatch_ns = dispatch.map(|at| self.realtime_clock.at_ns(at));
                result.map_err(midi::Error::Send)
            }
            Connection::Test(connection) => connection
                .lock()
                .unwrap()
                .send_byte_batch_observed(
                    &packets,
                    || self.clock.now_ns(),
                    |at| {
                        dispatch_ns = Some(at);
                    },
                )
                .map_err(midi::Error::Send),
            Connection::Group(_) => unreachable!("handled above"),
        };
        let completed = byte_batch_completed(packets.len(), &result);
        for bytes in packets.iter().take(completed) {
            self.state.feed(bytes).map_err(|e| Cause::Send(e.into()))?;
            report
                .sent(
                    dispatch_ns.unwrap_or(deadline).saturating_sub(deadline),
                    false,
                    &mut None,
                )
                .map_err(Cause::Source)?;
        }
        result
            .map(|()| true)
            .map_err(|e| Cause::Send(byte_batch_cause(e)))
    }

    fn emit(
        &mut self,
        start: u64,
        (offset, packet, rounded): (u64, Option<Prepared>, bool),
        cancel: &Cancellation,
        report: &mut crate::playback::Report,
        histogram: &mut Option<crate::metrics::Histogram>,
    ) -> Result<bool, crate::playback::Cause<crate::midi::Error>> {
        use crate::playback::Cause;
        let Some(lateness) = self.wait(start, offset, cancel, report)? else {
            return Ok(false);
        };
        if let Some(packet) = packet {
            self.transmit(packet).map_err(|e| Cause::Send(e.into()))?;
            report
                .sent(lateness, rounded, histogram)
                .map_err(Cause::Source)?;
        }
        Ok(true)
    }

    fn wait(
        &mut self,
        start: u64,
        offset: u64,
        cancel: &Cancellation,
        report: &mut PlaybackReport,
    ) -> Result<Option<u64>, crate::playback::Cause<midi::Error>> {
        use crate::playback::Cause;
        let deadline = start
            .checked_add(offset)
            .ok_or_else(|| Cause::Source(invalid("sequence deadline overflow")))?;
        report
            .wait(
                &mut *self.clock,
                deadline,
                cancel,
                |clock, deadline, cancel| clock.wait_until(deadline, cancel),
            )
            .map_err(Cause::Source)
    }
    fn transmit(&mut self, prepared: Prepared) -> io::Result<()> {
        let (prepared, mpe_step) = match prepared {
            Prepared::Mpe {
                packet,
                message,
                start,
                end,
            } => {
                if let Some(members) = start {
                    if let Some(Connection::Group(group)) = &mut self.connection {
                        group.pin()?;
                    }
                    self.mpe = Some(crate::mpe::PlaybackState::new(
                        members,
                        self.options.encoding,
                    ));
                }
                (*packet, Some((message, end)))
            }
            other => (other, None),
        };
        let connection = self.connection.as_mut().expect("connected output");
        let tracked = !matches!(connection, Connection::Group(_));
        if tracked {
            match &prepared {
                Prepared::Packet(packet) => self.state.check_packet(packet)?,
                Prepared::Command(packets) => self
                    .state
                    .check_packets(packets.iter().map(Vec::as_slice))?,
                Prepared::Mpe { .. } => unreachable!("MPE steps are handled before transport"),
            }
        }
        if let (Some((message, _)), Some(mpe)) = (&mpe_step, &mut self.mpe) {
            mpe.attempt(message);
        }
        match prepared {
            Prepared::Packet(packet) => {
                connection.send(&packet).map_err(io::Error::from)?;
                if tracked {
                    self.state.feed_packet(&packet)?;
                }
            }
            Prepared::Command(packets) => {
                let result = connection.send_byte_batch(&packets);
                let completed = byte_batch_completed(packets.len(), &result);
                for bytes in packets.iter().take(if tracked { completed } else { 0 }) {
                    self.state.feed(bytes)?;
                }
                result.map_err(io::Error::from)?;
            }
            Prepared::Mpe { .. } => unreachable!("MPE steps are handled before transport"),
        }
        if let Some((message, end)) = mpe_step {
            if end {
                self.mpe = None;
                if let Connection::Group(group) = connection {
                    group.unpin();
                }
            } else if let Some(mpe) = &mut self.mpe {
                mpe.confirm(&message);
            }
        }
        Ok(())
    }

    fn finish_mpe(&mut self) -> crate::midi::Result<()> {
        let result = if let Some(mpe) = self.mpe.take() {
            mpe.cleanup()
                .map_err(crate::midi::Error::from)
                .and_then(|packets| {
                    if let Some(Connection::Group(group)) = &mut self.connection {
                        return group.cleanup_pinned(&packets);
                    }
                    let mut failure = None;
                    for packet in packets {
                        if let Err(error) = self.transmit(Prepared::Packet(packet)) {
                            failure.get_or_insert_with(|| error.into());
                        }
                    }
                    failure.map_or(Ok(()), Err)
                })
        } else {
            Ok(())
        };
        if let Some(Connection::Group(group)) = &mut self.connection {
            group.unpin();
        }
        result
    }
}
fn sequence_event_limit_error() -> io::Error {
    invalid("untimed playback exceeds the sequence limit")
}
impl Drop for Output {
    fn drop(&mut self) {
        if self.client.is_none() && self.connection.is_none() {
            return;
        }
        if let Err(error) = self.close() {
            report(&error);
        }
    }
}

enum Prepared {
    Packet(Packet),
    Command(Vec<Vec<u8>>),
    Mpe {
        packet: Box<Prepared>,
        message: Payload,
        start: Option<u8>,
        end: bool,
    },
}
impl Prepared {
    fn wire_bytes(&self) -> usize {
        match self {
            Self::Packet(Packet::Bytes(bytes)) => bytes.len(),
            Self::Packet(Packet::Ump(words)) => std::mem::size_of_val(words.as_slice()),
            Self::Command(packets) => packets.iter().map(Vec::len).sum(),
            Self::Mpe { packet, .. } => packet.wire_bytes(),
        }
    }
}
fn replay_message(record: io::Result<crate::archive::Record>) -> Option<io::Result<Payload>> {
    use crate::archive::Record;
    match record {
        Ok(Record::Event(message)) => Some(Ok(*message)),
        Ok(Record::Clock(_) | Record::Stream { .. } | Record::Metadata { .. }) => None,
        Ok(Record::Gap { .. }) => Some(Err(invalid("cannot replay across input loss"))),
        Ok(Record::Discontinuity { .. }) => {
            Some(Err(invalid("cannot replay across a discontinuity")))
        }
        Ok(Record::Opaque { .. }) => Some(Err(invalid("cannot replay an unknown archive record"))),
        Err(error) => Some(Err(error)),
    }
}
enum Connection {
    Native(transport::OutputConnection),
    Group(Box<OutputGroup>),
    Test(Arc<Mutex<crate::testing::PacketOutput>>),
}

/// Prepared immediate deliveries for the Rust and Python live routers.
#[doc(hidden)]
pub struct RoutedBytes(Vec<Vec<u8>>);

impl RoutedBytes {
    pub fn prepare(
        deliveries: &[crate::routing::Delivery],
        channel: Option<u8>,
        sequence_event_limit: usize,
        byte_limit: usize,
    ) -> Option<Self> {
        if !(1..=sequence_event_limit.min(128)).contains(&deliveries.len()) {
            return None;
        }
        let mut packets = Vec::with_capacity(deliveries.len());
        let mut remaining = byte_limit;
        for delivery in deliveries {
            let bytes = Self::prepare_packet(delivery, channel, remaining)?;
            remaining -= bytes.len();
            packets.push(bytes);
        }
        Some(Self(packets))
    }

    fn prepare_packet(
        delivery: &crate::routing::Delivery,
        channel: Option<u8>,
        byte_limit: usize,
    ) -> Option<Vec<u8>> {
        let Payload::Message(message) = &delivery.message else {
            return None;
        };
        if delivery.wire_bytes > 3
            || message.group().is_some()
            || matches!(message, AnyMessage::SysEx(v) if v.data().len() > 1)
        {
            return None;
        }
        let PreparedOutput::Message(bytes) = midi1::prepare_output(
            Cow::Borrowed(&delivery.message),
            OutputChannel::Resolve(channel),
        )
        .ok()?
        else {
            return None;
        };
        (1..=byte_limit.min(3))
            .contains(&bytes.len())
            .then_some(bytes)
    }

    pub fn preflight(&self, tracker: &OutputState) -> bool {
        tracker.check_packets(self.packets()).is_ok()
    }

    pub fn packets(&self) -> impl Iterator<Item = &[u8]> + Clone {
        self.0.iter().map(Vec::as_slice)
    }

    pub fn send(&self, port: &transport::OutputConnection) -> midi::Result<()> {
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        crate::routing_trace::submit(self.0.len());
        let result = if let [one] = self.0.as_slice() {
            port.send_short_with_wait(one, transport::SendReply::recv)
        } else {
            port.send_routing_byte_batch(&self.0)
        };
        result.map_err(midi::Error::Send)
    }

    pub fn completed(&self, result: &midi::Result<()>) -> usize {
        byte_batch_completed(self.0.len(), result)
    }

    pub fn confirm(&self, tracker: &mut OutputState, completed: usize) -> io::Result<()> {
        for bytes in self.packets().take(completed) {
            tracker.feed(bytes)?;
        }
        Ok(())
    }
}

fn byte_batch_completed(total: usize, result: &midi::Result<()>) -> usize {
    match result {
        Ok(()) => total,
        Err(midi::Error::Send(transport::Error::CompoundSend {
            completed_messages, ..
        })) => completed_messages.unwrap_or(0).min(total),
        Err(_) => 0,
    }
}

fn byte_batch_cause(error: midi::Error) -> midi::Error {
    match error {
        midi::Error::Send(transport::Error::CompoundSend { cause, .. }) => {
            midi::Error::Send(*cause)
        }
        error => error,
    }
}

impl Connection {
    fn send(&mut self, packet: &Packet) -> crate::midi::Result<()> {
        match self {
            Self::Native(connection) => connection.send(packet).map_err(crate::midi::Error::Send),
            Self::Group(group) => group.send(packet),
            Self::Test(connection) => connection
                .lock()
                .unwrap()
                .send(packet.clone())
                .map_err(crate::midi::Error::Send),
        }
    }
    fn send_byte_batch(&mut self, packets: &[Vec<u8>]) -> crate::midi::Result<()> {
        match self {
            Self::Native(connection) => connection
                .send_byte_batch(packets)
                .map_err(crate::midi::Error::Send),
            Self::Group(group) => group.send_byte_batch(packets),
            Self::Test(connection) => connection
                .lock()
                .unwrap()
                .send_byte_batch(packets)
                .map_err(crate::midi::Error::Send),
        }
    }
    fn close(self, recovery: &mut RecoveryReport) -> crate::midi::Result<()> {
        match self {
            Self::Native(connection) => connection
                .close()
                .map(drop)
                .map_err(crate::midi::Error::Transport),
            Self::Group(group) => {
                let (result, report) = group.close_with_report();
                *recovery = report;
                result.map(drop)
            }
            Self::Test(connection) => {
                connection.lock().unwrap().close();
                Ok(())
            }
        }
    }
}
// The binding supplies fallible Python iteration and error conversion.
// Rust callers use silence_with, which handles packet construction.
#[doc(hidden)]
pub fn silence_packets<I, E>(
    encoding: Encoding,
    group: i64,
    channels: impl FnOnce() -> Result<I, E>,
    map_error: impl Fn(io::Error) -> E,
) -> Result<Vec<Packet>, E>
where
    I: Iterator<Item = Result<i64, E>>,
{
    use crate::ump::UmpValue;
    if !(1..=16).contains(&group) {
        return Err(map_error(invalid("group must be in 1..=16")));
    }
    if encoding != Encoding::Ump && group != 1 {
        return Err(map_error(invalid("selecting a group requires UMP output")));
    }
    let mut selected = [false; 16];
    let mut packets = Vec::new();
    for channel in channels()? {
        let channel = channel?;
        let message =
            crate::controls::all_sound_off(channel).map_err(|error| map_error(error.into()))?;
        if std::mem::replace(&mut selected[(channel - 1) as usize], true) {
            continue;
        }
        let packet = if encoding == Encoding::Ump {
            let message = message
                .with_group(group)
                .map_err(|error| map_error(error.into()))?;
            Packet::Ump(
                message
                    .encode_words()
                    .map_err(|error| map_error(error.into()))?,
            )
        } else {
            Packet::Bytes(message.encode().map_err(|error| map_error(error.into()))?)
        };
        packets.push(packet);
    }
    Ok(packets)
}
// Rust and Python outputs track held notes and controller resets for cleanup.
// The checks and updates must stay synchronized with the packets actually sent.
#[doc(hidden)]
#[derive(Clone)]
pub struct OutputState {
    decoder: Decoder,
    outstanding: usize,
    held: BTreeMap<(ChannelAddress, u8), usize>,
    resets: BTreeMap<(ChannelAddress, u8, u8), AnyMessage>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ChannelAddress {
    group: Option<u8>,
    channel: u8,
    version: u8,
}
impl Default for OutputState {
    fn default() -> Self {
        Self {
            decoder: Decoder::new(Decoder::DEFAULT_SYSEX_LIMIT).expect("positive limit"),
            held: BTreeMap::new(),
            outstanding: 0,
            resets: BTreeMap::new(),
        }
    }
}
impl OutputState {
    const HELD_LIMIT: usize = 4096;

    // A complete seven-bit dump clears running status but cannot attack a note.
    // Embedded status bytes still need the full decoder.
    fn complete_dump(bytes: &[u8]) -> bool {
        matches!(bytes, [0xf0, data @ .., 0xf7] if data.is_ascii())
    }

    /// Preflight raw bytes, including running status and compound sends. Only
    /// simulate decoding when the bytes could exhaust the remaining budget.
    pub fn check_packets<'a>(
        &self,
        packets: impl Iterator<Item = &'a [u8]> + Clone,
    ) -> io::Result<()> {
        if packets.clone().map(<[u8]>::len).sum::<usize>() <= Self::HELD_LIMIT - self.outstanding
            || packets.clone().all(Self::complete_dump)
        {
            return Ok(());
        }
        let mut preview = self.clone();
        for packet in packets {
            preview.feed(packet)?;
        }
        Ok(())
    }
    pub fn check_packet(&self, packet: &Packet) -> io::Result<()> {
        match packet {
            Packet::Bytes(bytes) => self.check_packets(std::iter::once(bytes.as_slice())),
            Packet::Ump(words) => self.check_ump(words),
        }
    }
    pub fn check_ump(&self, words: &[u32]) -> io::Result<()> {
        if words.len() > Self::HELD_LIMIT - self.outstanding {
            self.clone().feed_ump(words)?;
        }
        Ok(())
    }
    pub fn feed_packet(&mut self, packet: &Packet) -> io::Result<()> {
        match packet {
            Packet::Bytes(bytes) => self.feed(bytes),
            Packet::Ump(words) => self.feed_ump(words),
        }
    }

    fn would_release(&self, action: crate::routing::notes::NoteAction) -> bool {
        use crate::routing::notes::{ChannelKey, NoteAction, NoteFormat};
        let address = |key: ChannelKey| ChannelAddress {
            group: key.format.group(),
            channel: key.channel,
            version: if matches!(key.format, NoteFormat::Midi2(_)) {
                2
            } else {
                1
            },
        };
        match action {
            NoteAction::Off(key) => self.held.contains_key(&(address(key.channel), key.note)),
            NoteAction::Pedal(key, pedal, false) => {
                self.resets
                    .contains_key(&(address(key), 0, pedal.controller()))
            }
            _ => false,
        }
    }
    pub fn feed_ump(&mut self, mut words: &[u32]) -> io::Result<()> {
        while let Some(&first) = words.first() {
            let (packet, remaining) = words
                .split_at_checked(crate::ump::word_count(first))
                .ok_or_else(|| invalid("incomplete UMP packet"))?;
            words = remaining;
            if !matches!(first >> 28, 1 | 2 | 4) {
                continue;
            }
            if let Ok(Payload::Message(message)) = crate::ump::decode(packet, false) {
                self.track(message)?;
            }
        }
        Ok(())
    }
    pub fn feed(&mut self, bytes: &[u8]) -> io::Result<()> {
        if Self::complete_dump(bytes) {
            self.decoder.reset();
            return Ok(());
        }
        for item in self.decoder.feed(bytes) {
            if let DecodeItem::Message(message) = item {
                self.track(message)?;
            }
        }
        Ok(())
    }
    fn track(&mut self, message: AnyMessage) -> io::Result<()> {
        use crate::routing::notes::{classify_message, ChannelMode, NoteAction};
        use AnyMessage::*;
        let group = message.group();
        let encoding = if group.is_some() {
            Encoding::Ump
        } else {
            Encoding::Midi1Bytes
        };
        let action = classify_message(&message, None, encoding);
        if let Some(NoteAction::SystemReset(group)) = action {
            self.held.retain(|(address, _), _| address.group != group);
            self.outstanding = self.held.values().sum();
            self.resets
                .retain(|(address, _, _), _| address.group != group);
        }
        let Some(channel) = message.channel() else {
            return Ok(());
        };
        let address = ChannelAddress {
            group,
            channel,
            version: message.version(),
        };
        let same_channel =
            |current: &ChannelAddress| current.group == group && current.channel == channel;
        match action {
            Some(NoteAction::On(key)) => {
                if self.outstanding == Self::HELD_LIMIT {
                    return Err(invalid("held note limit exceeded"));
                }
                self.outstanding += 1;
                let count = self.held.entry((address, key.note)).or_default();
                *count += 1;
            }
            Some(NoteAction::Off(key)) => self.release(address, key.note),
            Some(NoteAction::ChannelMode(
                _,
                ChannelMode::AllSoundOff | ChannelMode::AllNotesOff,
            )) => {
                self.held.retain(|(a, _), _| !same_channel(a));
                self.outstanding = self.held.values().sum();
            }
            Some(NoteAction::ChannelMode(_, ChannelMode::ResetAllControllers)) => {
                self.resets.retain(|(a, _, _), _| !same_channel(a));
            }
            _ => {}
        }
        match message {
            ControlChange(m) => {
                let active = match action {
                    Some(NoteAction::Pedal(_, _, down)) => down,
                    _ if matches!(m.controller(), 1 | 67) => m.value() != 0,
                    _ => return Ok(()),
                };
                self.reset(
                    (address, 0, m.controller()),
                    active,
                    ControlChange(m.with_value(0)?),
                );
            }
            PitchBend(m) => {
                self.reset((address, 1, 0), m.value() != 0, PitchBend(m.with_value(0)?))
            }
            ChannelPressure(m) => self.reset(
                (address, 2, 0),
                m.pressure() != 0,
                ChannelPressure(m.with_pressure(0)?),
            ),
            PolyPressure(m) => self.reset(
                (address, 3, m.note().number()),
                m.pressure() != 0,
                PolyPressure(m.with_pressure(0)?),
            ),
            _ => {}
        }
        Ok(())
    }
    fn release(&mut self, address: ChannelAddress, note: u8) {
        if let Some(count) = self.held.get_mut(&(address, note)) {
            self.outstanding -= 1;
            *count -= 1;
            if *count == 0 {
                self.held.remove(&(address, note));
            }
        }
    }
    fn reset(&mut self, key: (ChannelAddress, u8, u8), active: bool, message: AnyMessage) {
        if active {
            self.resets.insert(key, message);
        } else {
            self.resets.remove(&key);
        }
    }
    pub fn cleanup(self) -> impl Iterator<Item = Packet> {
        use crate::ump::UmpValue;
        self.held
            .into_iter()
            .flat_map(|((address, note), count)| {
                let off = if address.version == 2 {
                    messages::NoteOff::new_midi2(note)
                } else {
                    messages::NoteOff::new(note)
                };
                let off = off
                    .and_then(|m| m.with_channel(address.channel.into()))
                    .expect("tracked note and channel");
                let off = if let Some(group) = address.group {
                    off.with_group(group.into()).expect("tracked group")
                } else {
                    off
                };
                std::iter::repeat_n(AnyMessage::NoteOff(off), count)
            })
            .chain(self.resets.into_values())
            .map(|message| {
                if message.group().is_some() {
                    Packet::Ump(message.encode_words().expect("tracked UMP message"))
                } else {
                    Packet::Bytes(message.encode().expect("tracked MIDI 1 message"))
                }
            })
    }
}
fn nanoseconds(seconds: Rational) -> io::Result<(u64, bool)> {
    let (rounded, error) = seconds.multiply(1_000_000_000, 1)?.round(true)?;
    let deadline = rounded
        .try_into()
        .map_err(|_| invalid("duration exceeds scheduler range"))?;
    Ok((deadline, error.numerator() != 0))
}
pub(crate) fn transport_error(error: transport::Error) -> io::Error {
    let kind = match error {
        transport::Error::Invalid(_) => io::ErrorKind::InvalidInput,
        transport::Error::Closed => io::ErrorKind::NotConnected,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, error)
}
fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}
fn report(error: &impl std::fmt::Display) {
    let _ = writeln!(io::stderr().lock(), "middy: {error}");
}

impl From<Payload> for OutputValue {
    fn from(v: Payload) -> Self {
        Self::Message(v)
    }
}
impl From<Packet> for OutputValue {
    fn from(v: Packet) -> Self {
        Self::Packet(v)
    }
}
impl From<Vec<u8>> for OutputValue {
    fn from(v: Vec<u8>) -> Self {
        Self::Packet(Packet::Bytes(v))
    }
}
impl From<TimedNote> for OutputValue {
    fn from(v: TimedNote) -> Self {
        Self::TimedNote(v)
    }
}
impl From<Chord> for OutputValue {
    fn from(v: Chord) -> Self {
        Self::Chord(v)
    }
}
impl From<Rest> for OutputValue {
    fn from(v: Rest) -> Self {
        Self::Rest(v)
    }
}
impl From<AnyMessage> for OutputValue {
    fn from(v: AnyMessage) -> Self {
        Self::Message(v.into())
    }
}
impl From<AnyCommand> for OutputValue {
    fn from(v: AnyCommand) -> Self {
        Self::Message(Payload::Command(v))
    }
}
impl From<crate::ump::PacketValue> for OutputValue {
    fn from(v: crate::ump::PacketValue) -> Self {
        Self::Message(Payload::Ump(v))
    }
}
macro_rules! midi1_values {($($name:ident),*)=>{$(impl From<messages::$name> for OutputValue {fn from(v:messages::$name)->Self {AnyMessage::$name(v).into()}})*};}
midi1_values!(
    PerNoteController,
    PerNoteManagement,
    ParameterController,
    RelativeParameterController,
    PerNotePitchBend,
    NoteOn,
    NoteOff,
    PolyPressure,
    ControlChange,
    ProgramChange,
    ChannelPressure,
    PitchBend,
    QuarterFrame,
    SongPosition,
    SongSelect,
    TuneRequest,
    TimingClock,
    Start,
    Continue,
    Stop,
    ActiveSensing,
    SystemReset,
    SysEx
);
macro_rules! command_values {($($name:ident),*)=>{$(impl From<messages::$name> for OutputValue {fn from(v:messages::$name)->Self {AnyCommand::$name(v).into()}})*};}
command_values!(ParameterSet, ParameterStep);
impl From<crate::mpe::ZoneConfiguration> for OutputValue {
    fn from(v: crate::mpe::ZoneConfiguration) -> Self {
        AnyCommand::ZoneConfiguration(v).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Clock(Rc<RefCell<Vec<u64>>>);
    impl PlaybackClock for Clock {
        fn now_ns(&mut self) -> u64 {
            self.0.borrow().last().copied().unwrap_or(0)
        }
        fn wait_until(&mut self, deadline: u64, _: &Cancellation) -> io::Result<bool> {
            self.0.borrow_mut().push(deadline);
            Ok(true)
        }
    }
    struct SteppingClock {
        deadlines: Clock,
        now: u64,
    }
    impl PlaybackClock for SteppingClock {
        fn now_ns(&mut self) -> u64 {
            let now = self.now;
            self.now += 7;
            now
        }
        fn wait_until(&mut self, deadline: u64, cancel: &Cancellation) -> io::Result<bool> {
            self.now = deadline;
            self.deadlines.wait_until(deadline, cancel)
        }
    }
    struct Fixture {
        output: Output,
        sink: Arc<Mutex<crate::testing::PacketOutput>>,
        deadlines: Rc<RefCell<Vec<u64>>>,
    }
    impl Fixture {
        fn new() -> Self {
            let sink = Arc::new(Mutex::new(
                crate::testing::PacketOutput::new(Encoding::Midi1Bytes, 128, 4096).unwrap(),
            ));
            let deadlines = Rc::new(RefCell::new(Vec::new()));
            let mut output = Output::new();
            output.connection = Some(Connection::Test(sink.clone()));
            output.clock = Box::new(Clock(deadlines.clone()));
            Self {
                output,
                sink,
                deadlines,
            }
        }
        fn packets(&self) -> Vec<Packet> {
            let mut packets = Vec::new();
            while let Some(packet) = self.sink.lock().unwrap().take_packet() {
                packets.push(packet);
            }
            packets
        }
    }
    fn bytes(values: &[&[u8]]) -> Vec<Packet> {
        values.iter().map(|v| Packet::Bytes(v.to_vec())).collect()
    }

    #[test]
    fn routed_bytes_match_playback_and_bound_mixed_short_messages() {
        let note = messages::NoteOn::new(60).unwrap().with_channel(2).unwrap();
        let program = messages::ProgramChange::new(5).unwrap();
        let clock = messages::TimingClock::new().unwrap();
        let delivery = |event, wire_bytes| crate::routing::Delivery {
            id: 0,
            route: "forward".into(),
            destination: "output".into(),
            message: event,
            wire_bytes,
        };
        let items = [
            delivery(note.into(), 3),
            delivery(clock.into(), 1),
            delivery(program.into(), 2),
        ];

        for (channel, note_status, program_status) in [(None, 0x91, 0xc0), (Some(4), 0x93, 0xc3)] {
            let routed = RoutedBytes::prepare(&items, channel, 3, 6).unwrap();
            let mut fixture = Fixture::new();
            if let Some(channel) = channel {
                fixture.output = fixture.output.with_channel(channel.into()).unwrap();
            }
            fixture
                .output
                .send(items.iter().map(|delivery| delivery.message.clone()))
                .unwrap();
            let expected = bytes(&[&[note_status, 60, 90], &[0xf8], &[program_status, 4]]);
            assert_eq!(fixture.packets(), expected);
            assert_eq!(bytes(&routed.packets().collect::<Vec<_>>()), expected);
        }
        assert!(RoutedBytes::prepare(&items, None, 2, 6).is_none());
        assert!(RoutedBytes::prepare(&items, None, 3, 5).is_none());
    }

    #[test]
    fn routed_bytes_defer_commands_and_invalid_messages_to_playback() {
        let banked = messages::ProgramChange::new(5)
            .unwrap()
            .with_bank(0, 1)
            .unwrap();
        let mut delivery = crate::routing::Delivery {
            id: 0,
            route: "forward".into(),
            destination: "output".into(),
            message: banked.clone().into(),
            wire_bytes: 8,
        };
        let mut fixture = Fixture::new();
        assert!(RoutedBytes::prepare(std::slice::from_ref(&delivery), None, 1, 8).is_none());
        fixture.output.send(delivery.message.clone()).unwrap();
        assert_eq!(
            fixture.packets(),
            bytes(&[&[0xb0, 0, 0], &[0xb0, 32, 1], &[0xc0, 4]])
        );

        delivery.message = Payload::Message(AnyMessage::ProgramChange(banked));
        delivery.wire_bytes = 3;
        assert!(RoutedBytes::prepare(std::slice::from_ref(&delivery), None, 1, 8).is_none());
        assert!(fixture.output.send(delivery.message).is_err());
        assert!(fixture.packets().is_empty());
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[test]
    fn inline_output_matches_ordinary_failure_and_confirmed_note_cleanup() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let run = |inline: bool| {
            let mut fixture = Fixture::new();
            *fixture.sink.lock().unwrap() =
                crate::testing::PacketOutput::new(Encoding::Midi1Bytes, 2, 6).unwrap();
            fixture.output = fixture.output.with_channel(3).unwrap();
            fixture
                .output
                .send(messages::NoteOn::new(59).unwrap())
                .unwrap();
            assert_eq!(fixture.packets(), bytes(&[&[0x92, 59, 90]]));
            let submissions = Arc::new(AtomicUsize::new(0));
            let mut sender = inline.then(|| {
                let submissions = Arc::clone(&submissions);
                let sink = Arc::clone(&fixture.sink);
                fixture.output.start_inline(move |bytes| {
                    submissions.fetch_add(1, Ordering::Relaxed);
                    Some(sink.lock().unwrap().send(Packet::Bytes(bytes.to_vec())))
                })
            });
            let mut confirmed = 0;
            let failure = (60_u8..=62)
                .find_map(|note| {
                    let event = Payload::from(messages::NoteOn::new(note).unwrap());
                    let result = if let Some(send) = &mut sender {
                        send(&crate::routing::Delivery {
                            id: u64::from(note),
                            route: "forward".into(),
                            destination: "output".into(),
                            message: event,
                            wire_bytes: 3,
                        })
                        .expect("inline path must make a submission")
                    } else {
                        fixture.output.send(event).map(|_| ()).map_err(|error| {
                            let crate::playback::Cause::Send(cause) = error.cause else {
                                panic!("expected send error");
                            };
                            assert_eq!(error.report.sent_events, 0);
                            cause
                        })
                    };
                    match result {
                        Ok(()) => {
                            confirmed += 1;
                            None
                        }
                        Err(error) => Some(error.to_string()),
                    }
                })
                .expect("third packet must exceed capacity");
            assert_eq!(
                submissions.load(Ordering::Relaxed),
                if inline { 3 } else { 0 }
            );
            fixture.output.finish_inline();
            let packets = fixture.packets();
            // A regular send must see the notes confirmed before the failure.
            fixture
                .output
                .send(messages::NoteOff::new(59).unwrap())
                .unwrap();
            let release = fixture.packets();
            fixture.output.close().unwrap();
            (confirmed, failure, packets, release, fixture.packets())
        };
        let ordinary = run(false);
        assert_eq!(run(true), ordinary);
        assert_eq!(ordinary.0, 2);
        assert_eq!(ordinary.2, bytes(&[&[0x92, 60, 90], &[0x92, 61, 90]]));
        assert_eq!(ordinary.3, bytes(&[&[0x82, 59, 0]]));
        assert_eq!(ordinary.4, bytes(&[&[0x82, 60, 0], &[0x82, 61, 0]]));
    }

    #[test]
    fn expressive_chord_sets_up_mpe_and_bends_only_the_selected_voice() {
        let mut fixture = Fixture::new();
        fixture.output = fixture.output.with_bpm(120).unwrap();
        let chord = Chord::new([
            TimedNote::new(Beats::from(2), 60).unwrap(),
            TimedNote::new(Beats::from(2), 64)
                .unwrap()
                .with_start(Duration::from_millis(20))
                .bend(Beats::from(1), 2.0)
                .unwrap(),
        ]);
        fixture.output.send(chord).unwrap();
        assert_eq!(
            *fixture.deadlines.borrow(),
            [
                0,
                0,
                0,
                0,
                0,
                0,
                20_000_000,
                520_000_000,
                1_000_000_000,
                1_000_000_000,
                1_020_000_000,
                1_020_000_000,
                1_020_000_000,
                1_020_000_000
            ],
        );
        let packets = fixture.packets();
        assert!(packets.contains(&Packet::Bytes(vec![0xb0, 6, 2])));
        assert!(packets.contains(&Packet::Bytes(vec![0xb1, 6, 48])));
        assert!(packets.contains(&Packet::Bytes(vec![0xb2, 6, 48])));
        assert!(packets.contains(&Packet::Bytes(vec![0xb0, 6, 0])));
        let notes_and_bends: Vec<_> = packets
            .into_iter()
            .filter(|packet| matches!(packet, Packet::Bytes(b) if b[0] & 0xf0 != 0xb0))
            .collect();
        assert_eq!(
            notes_and_bends,
            bytes(&[
                b"\xe1\x00\x40",
                b"\xe2\x00\x40",
                b"\x91\x3c\x5a",
                b"\x92\x40\x5a",
                b"\xe2\x55\x42",
                b"\x81\x3c\x00",
                b"\xe1\x00\x40",
                b"\x82\x40\x00",
                b"\xe2\x00\x40",
            ])
        );
    }

    #[test]
    fn timed_reader_schedules_messages_directly() {
        let data = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x13\0\xff\x51\x03\x07\xa1\x20\0\x90\x3c\x64\x83\x60\x3c\0\0\xff\x2f\0";
        let timed = crate::files::Reader::new(std::io::Cursor::new(data), 1024, false)
            .unwrap()
            .timed("song".into(), None, 128, 8192, false)
            .unwrap();
        let mut fixture = Fixture::new();
        let report = fixture.output.send(timed).unwrap();
        assert_eq!(report.sent_events, 2);
        assert_eq!(*fixture.deadlines.borrow(), [0, 500_000_000]);
        assert_eq!(fixture.packets().len(), 2);
    }

    #[test]
    fn timed_reader_diagnostic_stops_playback() {
        let data = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x08\0\xf0\x01\x7d\0\xff\x2f\0";
        let timed = crate::files::Reader::new(std::io::Cursor::new(data), 1024, false)
            .unwrap()
            .timed("song".into(), None, 128, 8192, false)
            .unwrap();
        let mut fixture = Fixture::new();
        let failure = fixture.output.send(timed).unwrap_err();
        assert!(matches!(failure.cause, crate::playback::Cause::Source(_)));
        assert_eq!(failure.report.sent_events, 0);
        assert!(fixture.packets().is_empty());
    }

    #[test]
    fn with_gap_schedules_fallible_sysex_and_a_trailing_wait() {
        let mut fixture = Fixture::new();
        let source =
            crate::files::Reader::new(&b"\xf0\x7d\xf7\xf0\x7d\xf7"[..], 1024, false).unwrap();
        let report = fixture
            .output
            .send(crate::events::with_gap(source, Duration::from_millis(100)))
            .unwrap();
        assert_eq!(report.sent_events, 2);
        assert_eq!(*fixture.deadlines.borrow(), [0, 100_000_000, 200_000_000]);
        assert_eq!(
            fixture.packets(),
            bytes(&[&[0xf0, 0x7d, 0xf7], &[0xf0, 0x7d, 0xf7]])
        );
    }

    #[test]
    fn with_gap_preserves_source_errors_before_sending() {
        let mut fixture = Fixture::new();
        let source = crate::files::Reader::new(&b"\xf0\x7d\xf7\xf0\x7d"[..], 1024, false).unwrap();
        let failure = fixture
            .output
            .send(crate::events::with_gap(source, Duration::ZERO))
            .unwrap_err();
        assert!(matches!(failure.cause, crate::playback::Cause::Source(_)));
        assert_eq!(failure.report.sent_events, 0);
        assert!(fixture.packets().is_empty());
    }

    fn recorded(ticks: i64, note: u8) -> crate::archive::Record {
        let clock =
            crate::events::Clock::new("test".into(), 1, 1_000_000_000, "capture".into(), None)
                .unwrap();
        let message = messages::NoteOn::new(note)
            .unwrap()
            .with_channel(1)
            .unwrap()
            .with_timestamp(crate::events::Timestamp { ticks, clock })
            .unwrap()
            .with_stream("input")
            .unwrap();
        crate::archive::Record::Event(Box::new(Payload::Message(AnyMessage::NoteOn(message))))
    }

    #[test]
    fn file_records_play_as_scalars_and_timed_sequences() {
        let mut fixture = Fixture::new();
        let first = crate::files::Record::Archive(recorded(1_000_000_000, 60));
        let second = crate::files::Record::Archive(recorded(1_250_000_000, 62));
        assert_eq!(fixture.output.send(first.clone()).unwrap().sent_events, 1);
        fixture.deadlines.borrow_mut().clear();
        assert_eq!(fixture.output.send([first, second]).unwrap().sent_events, 2);
        assert_eq!(*fixture.deadlines.borrow(), [0, 250_000_000]);
        assert_eq!(
            fixture.packets(),
            bytes(&[&[0x90, 60, 90], &[0x90, 60, 90], &[0x90, 62, 90]])
        );
    }

    #[test]
    fn raw_midi_file_records_require_a_timed_reader() {
        let mut fixture = Fixture::new();
        let data = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x04\0\xff\x2f\0";
        let record = crate::files::Reader::new(&data[..], 1024, false)
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let failure = fixture.output.send([record]).unwrap_err();
        assert!(matches!(
            failure.cause,
            crate::playback::Cause::Source(error)
                if error.kind() == io::ErrorKind::InvalidInput
                    && error.to_string().contains("use Reader::timed")
        ));
        assert!(fixture.packets().is_empty());
    }

    #[test]
    fn live_items_play_as_messages_or_fail_as_source_diagnostics() {
        use crate::live::{Diagnostic, DiagnosticKind, Item};

        let mut fixture = Fixture::new();
        let message = Item::Message(Box::new(messages::NoteOn::new(60).unwrap().into()));
        assert_eq!(fixture.output.send(message.clone()).unwrap().sent_events, 1);
        assert_eq!(fixture.output.send([Ok(message)]).unwrap().sent_events, 1);
        assert_eq!(
            fixture.packets(),
            bytes(&[&[0x90, 60, 90], &[0x90, 60, 90]])
        );

        let diagnostic = Item::Diagnostic(Diagnostic {
            stream: "input".into(),
            packet: 7,
            kind: DiagnosticKind::Loss,
            lost: 3,
            reason: "overflow".into(),
        });
        for failure in [
            fixture.output.send([diagnostic.clone()]).unwrap_err(),
            fixture.output.send([Ok(diagnostic)]).unwrap_err(),
        ] {
            assert!(matches!(
                failure.cause,
                crate::playback::Cause::Source(error)
                    if error.kind() == io::ErrorKind::InvalidData
                        && error.to_string() == "input: Loss at packet 7 (lost 3): overflow"
            ));
            assert_eq!(failure.report.sent_events, 0);
        }
        assert!(fixture.packets().is_empty());
    }

    #[test]
    fn collected_gap_items_reject_timestamps_before_sending() {
        let mut fixture = Fixture::new();
        let source = [crate::files::Record::Archive(recorded(1, 60))];
        let sequence: Vec<_> = crate::events::with_gap(source, Duration::ZERO).collect();
        assert_eq!(sequence.len(), 2);
        let failure = fixture.output.send(sequence).unwrap_err();
        assert!(failure
            .to_string()
            .contains("with_gap requires untimestamped items"));
        assert_eq!(failure.report.sent_events, 0);
        assert!(fixture.packets().is_empty());
    }

    #[test]
    fn replay_uses_first_message_as_origin_after_previous_output_activity() {
        let mut f = Fixture::new();
        f.output.send(Rest::new(Duration::from_secs(2))).unwrap();
        let report = f
            .output
            .send([
                Ok(recorded(9_000_000_000, 60)),
                Ok(recorded(9_500_000_000, 62)),
            ])
            .unwrap();
        assert_eq!(report.sent_events, 2);
        assert_eq!(report.max_lateness_ns, 0);
        assert_eq!(
            *f.deadlines.borrow(),
            [2_000_000_000, 2_000_000_000, 2_500_000_000]
        );
        assert_eq!(f.packets(), bytes(&[&[0x90, 60, 90], &[0x90, 62, 90]]));
        f.output.close().unwrap();
        assert_eq!(f.packets(), bytes(&[&[0x80, 60, 0], &[0x80, 62, 0]]));
    }

    #[test]
    fn timestamp_offsets_join_exact_elapsed_before_rounding() {
        use crate::events::{Clock, Timestamp};
        let clock = Clock::new(
            "half-nanoseconds".into(),
            1,
            2_000_000_000,
            "test".into(),
            None,
        )
        .unwrap();
        for (ticks, allow_rounding, deadline, rounded_events) in [(1, true, 1, 0), (6, false, 4, 2)]
        {
            let mut f = Fixture::new();
            f.output
                .set_bpm(Rational::new(120_000_000_000, 1).unwrap())
                .unwrap();
            let report = f
                .output
                .send_with(
                    (
                        Rest::new(Beats::from(1)),
                        [messages::NoteOn::new(60)
                            .unwrap()
                            .with_timestamp(Timestamp {
                                ticks,
                                clock: clock.clone(),
                            })
                            .unwrap()],
                        messages::NoteOff::new(60).unwrap(),
                    ),
                    &PlaybackOptions {
                        origin: Some(Timestamp {
                            ticks: 0,
                            clock: clock.clone(),
                        }),
                        allow_rounding,
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(report.sent_events, 2);
            assert_eq!(report.rounded_events, rounded_events);
            assert_eq!(*f.deadlines.borrow(), [0, deadline, deadline, deadline]);
        }
    }

    #[test]
    fn fractional_timestamp_requires_permission_even_with_exact_final_deadline() {
        use crate::events::{Clock, Timestamp};
        let clock = Clock::new(
            "half-nanoseconds".into(),
            1,
            2_000_000_000,
            "test".into(),
            None,
        )
        .unwrap();
        let mut f = Fixture::new();
        f.output
            .set_bpm(Rational::new(120_000_000_000, 1).unwrap())
            .unwrap();
        let failure = f
            .output
            .send_with(
                (
                    Rest::new(Beats::from(1)),
                    [messages::NoteOn::new(60)
                        .unwrap()
                        .with_timestamp(Timestamp {
                            ticks: 1,
                            clock: clock.clone(),
                        })
                        .unwrap()],
                ),
                &PlaybackOptions {
                    origin: Some(Timestamp { ticks: 0, clock }),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(failure.to_string().contains("rounding permission"));
        assert_eq!(failure.report.sent_events, 0);
        assert!(f.packets().is_empty());
    }

    #[test]
    fn replay_options_scope_origin_metrics_and_cancellation_to_one_send() {
        let mut f = Fixture::new();
        let origin = recorded(100, 60);
        let crate::archive::Record::Event(message) = origin else {
            unreachable!()
        };
        let cancel = Cancellation::default();
        let options = PlaybackOptions {
            origin: message.timestamp().cloned(),
            metrics: true,
            cancel: cancel.clone(),
            ..Default::default()
        };
        let report = f
            .output
            .send_with([Ok(recorded(200, 60))], &options)
            .unwrap();
        assert_eq!(report.lateness.unwrap().count(), 1);
        assert_eq!(*f.deadlines.borrow(), [100]);
        cancel.cancel();
        let report = f
            .output
            .send_with([Ok(recorded(300, 60))], &options)
            .unwrap();
        assert!(report.cancelled);
        assert_eq!(report.sent_events, 0);
        assert_eq!(report.buffered_events, 0);
        let report = f.output.send([Ok(recorded(300, 60))]).unwrap();
        assert!(!report.cancelled && report.lateness.is_none());
        assert_eq!(f.packets().len(), 2);
    }

    #[test]
    fn replay_stops_at_loss_or_regression_and_reports_confirmed_prefix() {
        let mut f = Fixture::new();
        let failure = f
            .output
            .send([
                Ok(recorded(100, 60)),
                Ok(crate::archive::Record::Gap {
                    stream: "input".into(),
                    lost: 1,
                    reason: "test".into(),
                }),
                Ok(recorded(200, 62)),
            ])
            .unwrap_err();
        assert_eq!(failure.report.sent_events, 1);
        assert!(matches!(failure.cause, crate::playback::Cause::Source(_)));
        assert_eq!(f.packets(), bytes(&[&[0x90, 60, 90]]));
        let failure = f
            .output
            .send([Ok(recorded(200, 64)), Ok(recorded(100, 65))])
            .unwrap_err();
        assert_eq!(failure.report.sent_events, 1);
        assert_eq!(f.packets(), bytes(&[&[0x90, 64, 90]]));
    }

    #[test]
    fn replay_accepts_a_strict_archive_reader_and_detects_missing_trailer() {
        use crate::archive::{Reader, Record, Writer};
        let first = recorded(100, 60);
        let Record::Event(message) = &first else {
            unreachable!()
        };
        let clock = message.timestamp().unwrap().clock.clone();
        let mut data = Vec::new();
        {
            let mut writer = Writer::new(&mut data, 1024).unwrap();
            writer.write(&Record::Clock(clock)).unwrap();
            writer
                .write(&Record::Stream {
                    id: "input".into(),
                    label: "keyboard".into(),
                    clock_identity: Some("test".into()),
                })
                .unwrap();
            writer.write(&first).unwrap();
            writer.finish(true, "").unwrap();
        }
        let mut f = Fixture::new();
        assert_eq!(
            f.output
                .send(Reader::new(data.as_slice(), 1024, false).unwrap())
                .unwrap()
                .sent_events,
            1
        );
        data.pop();
        let failure = f
            .output
            .send(Reader::new(data.as_slice(), 1024, false).unwrap())
            .unwrap_err();
        assert_eq!(failure.report.sent_events, 1);
        assert!(matches!(failure.cause, crate::playback::Cause::Source(_)));
    }

    #[test]
    fn empty_replay_and_invalid_first_record_do_not_open_ports() {
        let mut output = Output::new();
        assert_eq!(output.send([] as [OutputValue; 0]).unwrap().sent_events, 0);
        assert_eq!(output.send(None::<OutputValue>).unwrap().sent_events, 0);
        assert_eq!(output.send([None::<Rest>, None]).unwrap().sent_events, 0);
        let stream = crate::archive::Record::Stream {
            id: "keys".into(),
            label: String::new(),
            clock_identity: None,
        };
        assert_eq!(output.send(stream.clone()).unwrap().sent_events, 0);
        let gap = crate::archive::Record::Gap {
            stream: "keys".into(),
            lost: 1,
            reason: "lost".into(),
        };
        let failure = output
            .send((messages::NoteOn::new(60).unwrap(), stream, gap))
            .unwrap_err();
        assert_eq!(failure.report.sent_events, 0);
        assert!(failure.to_string().contains("input loss"));
        assert!(output
            .send([Err::<crate::archive::Record, _>(invalid("bad capture"))])
            .is_err());
        assert!(output.client.is_none());
        assert!(output.connection.is_none());
    }

    #[test]
    fn channels_default_preserve_and_override_but_raw_bytes_keep_addresses() {
        let mut f = Fixture::new();
        f.output
            .send(messages::ProgramChange::new(34).unwrap())
            .unwrap();
        f.output
            .send(
                messages::ProgramChange::new(81)
                    .unwrap()
                    .with_channel(3)
                    .unwrap(),
            )
            .unwrap();
        f.output = f.output.with_channel(2).unwrap();
        f.output
            .send(
                messages::ProgramChange::new(81)
                    .unwrap()
                    .with_channel(3)
                    .unwrap(),
            )
            .unwrap();
        f.output.send(vec![0xc2, 80]).unwrap();
        assert_eq!(
            f.packets(),
            bytes(&[&[0xc0, 33], &[0xc2, 80], &[0xc1, 80], &[0xc2, 80]])
        );
    }

    #[test]
    fn beat_deadlines_accumulate_exactly_and_elapsed_time_stays_in_seconds() {
        let mut f = Fixture::new();
        f.output = f.output.with_bpm(120).unwrap();
        f.output
            .send([
                OutputValue::from(TimedNote::new(Beats::new(1, 3).unwrap(), 60).unwrap()),
                TimedNote::new(Beats::new(1, 3).unwrap(), 62)
                    .unwrap()
                    .with_velocity(70)
                    .unwrap()
                    .into(),
                Rest::new(Beats::new(1, 3).unwrap()).into(),
                Rest::new(Duration::from_millis(500)).into(),
                messages::ProgramChange::new(2).unwrap().into(),
            ])
            .unwrap();
        assert_eq!(
            *f.deadlines.borrow(),
            [
                0,
                166_666_667,
                166_666_667,
                333_333_333,
                1_000_000_000,
                1_000_000_000
            ]
        );
        assert_eq!(
            f.packets(),
            bytes(&[
                &[0x90, 60, 90],
                &[0x80, 60, 0],
                &[0x90, 62, 70],
                &[0x80, 62, 0],
                &[0xc0, 1]
            ])
        );
        f.output.close().unwrap();
        assert!(f.packets().is_empty());
    }

    #[test]
    fn fractional_beats_accumulate_across_tuple_members() {
        let mut fixture = Fixture::new();
        fixture.output = fixture.output.with_bpm(120).unwrap();
        let third = Rest::new(Beats::new(1, 3).unwrap());
        fixture
            .output
            .send((third, third, third, messages::NoteOn::new(60).unwrap()))
            .unwrap();
        assert_eq!(*fixture.deadlines.borrow(), [500_000_000, 500_000_000]);
        assert_eq!(fixture.packets(), bytes(&[b"\x90\x3c\x5a"]));
    }

    #[test]
    fn untimed_preflight_bounds_iterators_and_honors_cancellation() {
        use crate::playback::Cause;
        let mut fixture = Fixture::new();
        fixture.output = fixture.output.with_sequence_event_limit(2).unwrap();
        let note = messages::NoteOn::new(60).unwrap();
        let failure = fixture
            .output
            .send(std::iter::repeat(note.clone()))
            .unwrap_err();
        assert!(
            matches!(failure.cause, Cause::Source(e) if e.to_string().contains("sequence limit"))
        );
        let chord = Chord::new([
            TimedNote::new(Duration::ZERO, 60).unwrap(),
            TimedNote::new(Duration::ZERO, 64).unwrap(),
        ]);
        let failure = fixture.output.send(chord).unwrap_err();
        assert!(
            matches!(failure.cause, Cause::Source(e) if e.to_string().contains("sequence limit"))
        );
        let playback = PlaybackOptions::default();
        let cancel = playback.cancel.clone();
        let report = fixture
            .output
            .send_with(
                [note.clone(), note]
                    .into_iter()
                    .enumerate()
                    .map(|(i, note)| {
                        if i == 1 {
                            cancel.cancel();
                        }
                        note
                    }),
                &playback,
            )
            .unwrap();
        assert!(report.cancelled && report.sent_events == 0);
        assert!(fixture.packets().is_empty());
    }

    #[test]
    fn untimed_preflight_rejects_packet_bytes_above_the_budget() {
        let mut fixture = Fixture::new();
        fixture.output = fixture.output.with_sequence_byte_limit(7).unwrap();
        let first = OutputValue::from(vec![0xf0, 1, 2, 0xf7]);
        let second = OutputValue::from(messages::SysEx::new(vec![0x7d, 1]).unwrap());
        let failure = fixture.output.send([first.clone(), second]).unwrap_err();
        assert!(failure.to_string().contains("sequence byte limit"));
        assert!(fixture.packets().is_empty());
        fixture
            .output
            .send([first, messages::NoteOff::new(60).unwrap().into()])
            .unwrap();
        assert_eq!(
            fixture.packets(),
            bytes(&[b"\xf0\x01\x02\xf7", b"\x80\x3c\x00"])
        );
    }

    #[test]
    fn drop_releases_overlapping_counts_and_only_changed_resettable_state() {
        let mut f = Fixture::new();
        f.output
            .send([
                OutputValue::from(messages::NoteOn::new(60).unwrap()),
                messages::NoteOn::new(60).unwrap().into(),
                messages::NoteOn::new(62).unwrap().into(),
                messages::NoteOff::new(62).unwrap().into(),
                messages::ControlChange::new(64, 127).unwrap().into(),
                messages::ControlChange::new(7, 99).unwrap().into(),
                messages::ControlChange::new(1, 55).unwrap().into(),
                messages::ControlChange::new(1, 0).unwrap().into(),
                messages::PitchBend::new()
                    .unwrap()
                    .with_value(100)
                    .unwrap()
                    .into(),
                messages::ChannelPressure::new()
                    .unwrap()
                    .with_pressure(50)
                    .unwrap()
                    .into(),
                messages::PolyPressure::new(60)
                    .unwrap()
                    .with_pressure(40)
                    .unwrap()
                    .into(),
            ])
            .unwrap();
        f.packets();
        drop(std::mem::take(&mut f.output));
        assert_eq!(
            f.packets(),
            bytes(&[
                &[0x80, 60, 0],
                &[0x80, 60, 0],
                &[0xb0, 64, 0],
                &[0xe0, 0, 64],
                &[0xd0, 0],
                &[0xa0, 60, 0]
            ])
        );
        assert!(f.sink.lock().unwrap().snapshot().closed);
    }

    #[test]
    fn invalid_later_duration_does_not_send_the_valid_prefix() {
        let mut f = Fixture::new();
        assert!(f
            .output
            .send([
                OutputValue::from(messages::NoteOn::new(60).unwrap()),
                Rest::new(Duration::MAX).into(),
            ])
            .is_err());
        assert_eq!(f.sink.lock().unwrap().snapshot().attempts, 0);
        assert!(f.deadlines.borrow().is_empty());
    }

    #[test]
    fn complete_dumps_clear_running_status_and_embedded_attacks_still_count() {
        let mut state = OutputState::default();
        state.feed(&[0x90, 60, 100]).unwrap();
        let mut dump = vec![0; 65536];
        dump[0] = 0xf0;
        *dump.last_mut().unwrap() = 0xf7;
        state.feed(&dump).unwrap();
        state.feed(&[61, 100]).unwrap();
        state.feed(&[0xf0, 0x90, 62, 100, 0xf7]).unwrap();
        let notes: Vec<_> = state
            .cleanup()
            .map(|packet| {
                let Packet::Bytes(bytes) = packet else {
                    unreachable!()
                };
                bytes[1]
            })
            .collect();
        assert_eq!(notes, [60, 62]);
    }

    #[test]
    fn held_note_limit_rejects_an_attack_before_transmission_and_allows_release() {
        let mut f = Fixture::new();
        let attack = [0x90, 60, 100];
        for _ in 0..OutputState::HELD_LIMIT {
            f.output.state.feed(&attack).unwrap();
        }
        assert!(f
            .output
            .send(messages::NoteOn::new(60).unwrap())
            .unwrap_err()
            .to_string()
            .contains("held note limit"));
        assert_eq!(f.sink.lock().unwrap().snapshot().attempts, 0);
        f.output.send(messages::NoteOff::new(60).unwrap()).unwrap();
        f.output.send(messages::NoteOn::new(62).unwrap()).unwrap();
        f.output.state.feed(&[0xb0, 123, 0]).unwrap();
        assert_eq!(f.sink.lock().unwrap().snapshot().attempts, 2);
    }
    #[test]
    fn cleanup_failure_still_closes_and_cannot_send_again() {
        let mut f = Fixture::new();
        f.output.send(messages::NoteOn::new(60).unwrap()).unwrap();
        f.sink
            .lock()
            .unwrap()
            .fail_next_send(false, "disconnected")
            .unwrap();
        assert!(f
            .output
            .close()
            .unwrap_err()
            .to_string()
            .contains("disconnected"));
        assert!(f.output.closed());
        assert!(f.sink.lock().unwrap().snapshot().closed);
        assert_eq!(f.packets(), bytes(&[&[0x90, 60, 90]]));
        f.output.close().unwrap();
        assert!(f.output.send(messages::NoteOn::new(62).unwrap()).is_err());
    }

    #[test]
    fn mixed_channel_batch_reports_only_the_accepted_prefix() {
        let mut f = Fixture::new();
        f.output.clock = Box::new(SteppingClock {
            deadlines: Clock(f.deadlines.clone()),
            now: 0,
        });
        f.sink = Arc::new(Mutex::new(
            crate::testing::PacketOutput::new(Encoding::Midi1Bytes, 2, 6).unwrap(),
        ));
        f.output.connection = Some(Connection::Test(f.sink.clone()));
        let mut report = PlaybackReport::default();
        let mut events = vec![
            (
                10,
                Some(Prepared::Packet(Packet::Bytes(vec![0x90, 60, 90]))),
                false,
            ),
            (
                10,
                Some(Prepared::Packet(Packet::Bytes(vec![0xb1, 64, 100]))),
                false,
            ),
            (
                10,
                Some(Prepared::Packet(Packet::Bytes(vec![0xc2, 4]))),
                false,
            ),
            (
                11,
                Some(Prepared::Packet(Packet::Bytes(vec![0xb1, 64, 0]))),
                false,
            ),
        ]
        .into_iter();
        let (offset, packets) = Output::take_batch(&mut events).unwrap();
        assert_eq!(events.len(), 1);
        let failure = f
            .output
            .emit_batch(20, offset, packets, &Cancellation::default(), &mut report)
            .unwrap_err();
        assert!(matches!(
            failure,
            crate::playback::Cause::Send(midi::Error::Send(_))
        ));
        assert_eq!(*f.deadlines.borrow(), [30]);
        assert_eq!(report.sent_events, 2);
        assert_eq!(report.max_lateness_ns, 14);
        assert_eq!(f.packets(), bytes(&[&[0x90, 60, 90], &[0xb1, 64, 100]]));
        f.output.close().unwrap();
        assert_eq!(f.packets(), bytes(&[&[0x80, 60, 0], &[0xb1, 64, 0]]));
    }

    #[test]
    fn mixed_channel_batches_are_bounded_by_count_and_deadline() {
        let pair: [&[u8]; 2] = [&[0xc2, 4], &[0xb1, 64, 0]];
        let packets = |count| {
            pair.repeat(count)
                .into_iter()
                .map(<[u8]>::to_vec)
                .collect::<Vec<_>>()
        };
        let mut events = packets(65)
            .into_iter()
            .map(|bytes| (10, Some(Prepared::Packet(Packet::Bytes(bytes))), false))
            .chain(
                packets(1)
                    .into_iter()
                    .map(|bytes| (11, Some(Prepared::Packet(Packet::Bytes(bytes))), false)),
            )
            .collect::<Vec<_>>()
            .into_iter();

        assert_eq!(Output::take_batch(&mut events), Some((10, packets(64))));
        assert_eq!(Output::take_batch(&mut events), Some((10, packets(1))));
        assert_eq!(Output::take_batch(&mut events), Some((11, packets(1))));
        assert_eq!(Output::take_batch(&mut events), None);
    }

    #[test]
    fn mixed_channel_batch_checks_the_held_note_limit_at_its_deadline() {
        let mut f = Fixture::new();
        f.output.clock = Box::new(SteppingClock {
            deadlines: Clock(f.deadlines.clone()),
            now: 0,
        });
        for _ in 1..OutputState::HELD_LIMIT {
            f.output.state.feed(&[0x90, 60, 100]).unwrap();
        }
        let mut report = PlaybackReport::default();
        let failure = f
            .output
            .emit_batch(
                20,
                10,
                vec![vec![0xc2, 4], vec![0x90, 62, 90], vec![0x90, 64, 90]],
                &Cancellation::default(),
                &mut report,
            )
            .unwrap_err();

        assert!(failure.to_string().contains("held note limit"));
        assert_eq!(*f.deadlines.borrow(), [30]);
        assert_eq!(report.sent_events, 2);
        assert_eq!(report.max_lateness_ns, 14);
        assert_eq!(f.packets(), bytes(&[&[0xc2, 4], &[0x90, 62, 90]]));
        f.output.state.feed(&[0xb0, 123, 0]).unwrap();
    }

    #[test]
    fn compound_prefix_is_tracked_when_later_packet_cannot_be_accepted() {
        let mut f = Fixture::new();
        f.sink = Arc::new(Mutex::new(
            crate::testing::PacketOutput::new(Encoding::Midi1Bytes, 1, 3).unwrap(),
        ));
        f.output.connection = Some(Connection::Test(f.sink.clone()));
        let error = f
            .output
            .send(messages::ControlChange::new_with(1, 128, 14).unwrap())
            .unwrap_err();
        assert_eq!(error.report, PlaybackReport::default());
        assert!(matches!(
            error.cause,
            crate::playback::Cause::Send(crate::midi::Error::Send(
                transport::Error::CompoundSend {
                    completed_messages: Some(1),
                    ..
                }
            ))
        ));
        assert_eq!(f.packets(), bytes(&[&[0xb0, 1, 1]]));
        f.output.close().unwrap();
        assert_eq!(f.packets(), bytes(&[&[0xb0, 1, 0]]));
    }

    #[test]
    fn protocol_checks_precede_sends_and_midi2_resolves_output_channel() {
        let mut f = Fixture::new();
        let note = crate::messages::NoteOn::new_midi2(60)
            .and_then(|m| m.with_group(2))
            .and_then(|m| m.with_channel(3))
            .and_then(|m| m.with_velocity(1000))
            .and_then(|m| m.with_attribute_type(0))
            .and_then(|m| m.with_attribute_data(0))
            .unwrap();
        assert!(f.output.send(note.clone()).is_err());
        assert_eq!(f.sink.lock().unwrap().snapshot().attempts, 0);
        f.output.options.encoding = Encoding::Ump;
        f.sink = Arc::new(Mutex::new(
            crate::testing::PacketOutput::new(Encoding::Ump, 8, 128).unwrap(),
        ));
        f.output.connection = Some(Connection::Test(f.sink.clone()));
        f.output = f.output.with_channel(9).unwrap();
        f.output.send(note).unwrap();
        f.output.send(crate::ump::Noop::new().unwrap()).unwrap();
        assert!(f
            .output
            .send(crate::ump::DeltaClockstamp::new(1).unwrap())
            .is_err());
        f.output.close().unwrap();
        assert_eq!(
            f.packets(),
            vec![
                Packet::Ump(vec![0x4198_3c00, 1000 << 16]),
                Packet::Ump(vec![0]),
                Packet::Ump(vec![0x4188_3c00, 0]),
            ]
        );
    }

    #[test]
    fn ump_semantics_resolve_per_note_channels_and_batch_logical_values() {
        let mut f = Fixture::new();
        f.output.options.encoding = Encoding::Ump;
        f.sink = Arc::new(Mutex::new(
            crate::testing::PacketOutput::new(Encoding::Ump, 8, 128).unwrap(),
        ));
        f.output.connection = Some(Connection::Test(f.sink.clone()));
        f.output = f.output.with_channel(3).unwrap();
        let per_note = messages::PerNoteController::new(5, 7, 60, 3, 1234).unwrap();
        let command = messages::ControlChange::new_with(7, 10000, 14)
            .unwrap()
            .with_group(3)
            .unwrap();
        let sysex = messages::SysEx::new((0..7).collect())
            .unwrap()
            .with_group(3)
            .unwrap();
        let report = f
            .output
            .send(vec![
                OutputValue::from(per_note),
                command.into(),
                sysex.into(),
            ])
            .unwrap();
        assert_eq!(report.sent_events, 3);
        assert_eq!(
            f.packets(),
            vec![
                Packet::Ump(vec![0x44023c03, 1234]),
                Packet::Ump(vec![0x22b2074e, 0x22b22710]),
                Packet::Ump(vec![0x32160001, 0x02030405, 0x32310600, 0]),
            ]
        );
        let error = f
            .output
            .send(vec![
                OutputValue::from(messages::NoteOn::new(60).unwrap().with_group(1).unwrap()),
                messages::TimingClock::new().unwrap().into(),
            ])
            .unwrap_err();
        assert_eq!(error.report.sent_events, 0);
        assert!(f.packets().is_empty());
        f.output.close().unwrap();
        assert!(f.packets().is_empty());
    }

    #[test]
    fn wait_only_sequence_does_not_discover_or_connect() {
        let mut output = Output::new();
        let deadlines = Rc::new(RefCell::new(Vec::new()));
        output.clock = Box::new(Clock(deadlines.clone()));
        output.send(Rest::new(Duration::from_millis(500))).unwrap();
        assert_eq!(*deadlines.borrow(), [500_000_000]);
        assert!(output.client.is_none());
        assert!(output.connection.is_none());
    }
    #[test]
    fn wait_only_source_precedes_open_but_the_next_sequences_rest_does_not() {
        let deadlines = Rc::new(RefCell::new(Vec::new()));
        let mut output = Output::new()
            .with_subprocess(true)
            .unwrap()
            .with_subprocess_options(crate::midi::SubprocessOptions {
                program: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("Cargo.toml/missing"),
                ..Default::default()
            })
            .unwrap();
        output.clock = Box::new(Clock(deadlines.clone()));
        let failure = output
            .send((
                [Rest::new(Duration::from_secs(1))],
                [
                    OutputValue::from(Rest::new(Duration::from_secs(2))),
                    messages::NoteOn::new(60).unwrap().into(),
                ],
            ))
            .unwrap_err();
        assert!(matches!(
            failure.cause,
            crate::events::PlaybackCause::Send(_)
        ));
        assert_eq!(*deadlines.borrow(), [1_000_000_000]);
    }

    #[test]
    fn timestamp_before_origin_does_not_discover_or_connect() {
        use crate::events::{Clock, Timestamp};
        let mut output = Output::new();
        let clock = Clock::new(
            "half-nanoseconds".into(),
            1,
            2_000_000_000,
            "test".into(),
            None,
        )
        .unwrap();
        let event = messages::NoteOn::new(60)
            .unwrap()
            .with_timestamp(Timestamp {
                ticks: 0,
                clock: clock.clone(),
            })
            .unwrap();
        let error = output
            .send_with(
                [event],
                &PlaybackOptions {
                    origin: Some(Timestamp { ticks: 1, clock }),
                    allow_rounding: true,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(
            error.cause,
            crate::events::PlaybackCause::Source(_)
        ));
        assert!(error.to_string().contains("precedes"));
        assert_eq!(error.report.sent_events, 0);
        assert!(output.client.is_none() && output.connection.is_none());
    }
    #[test]
    fn unified_send_concatenates_sources_and_reports_every_handoff() {
        let mut f = Fixture::new();
        let options = PlaybackOptions {
            metrics: true,
            ..Default::default()
        };
        let report = f
            .output
            .send_with(
                (
                    TimedNote::new(Duration::from_millis(1), 60).unwrap(),
                    [Ok(recorded(10_000_000, 62)), Ok(recorded(11_000_000, 64))]
                        .into_iter()
                        .take(2),
                    messages::NoteOff::new(62).unwrap(),
                ),
                &options,
            )
            .unwrap();
        assert_eq!(report.sent_events, 5);
        assert_eq!(report.lateness.unwrap().count(), 5);
        assert_eq!(
            f.packets(),
            bytes(&[
                &[0x90, 60, 90],
                &[0x80, 60, 0],
                &[0x90, 62, 90],
                &[0x90, 64, 90],
                &[0x80, 62, 0]
            ])
        );
        assert!(!f.output.closed());
    }
    #[test]
    fn unified_send_rejects_mixed_timing_and_preserves_confirmed_prefix() {
        for timed_first in [false, true] {
            let mut f = Fixture::new();
            let crate::archive::Record::Event(timed) = recorded(100, 60) else {
                unreachable!()
            };
            let plain = Payload::Message(AnyMessage::NoteOn(messages::NoteOn::new(62).unwrap()));
            let source = if timed_first {
                vec![*timed, plain]
            } else {
                vec![plain, *timed]
            };
            let failure = f.output.send(source).unwrap_err();
            assert_eq!(failure.report.sent_events, u64::from(timed_first));
            assert!(failure.to_string().contains("mix"));
            assert_eq!(f.packets().len(), usize::from(timed_first));
        }
    }
    #[test]
    fn direct_messages_ignore_timestamp_metadata_and_cancelled_sources_are_not_consumed() {
        let mut f = Fixture::new();
        let crate::archive::Record::Event(message) = recorded(100, 60) else {
            unreachable!()
        };
        f.output.send(*message).unwrap();
        assert_eq!(*f.deadlines.borrow(), [0, 0]);
        let cancel = Cancellation::default();
        cancel.cancel();
        let mut output = Output::new();
        let options = PlaybackOptions {
            cancel,
            ..Default::default()
        };
        let source = std::iter::from_fn(|| -> Option<io::Result<crate::archive::Record>> {
            panic!("consumed cancelled source")
        });
        let report = output.send_with(source, &options).unwrap();
        assert!(report.cancelled);
        assert_eq!(report.sent_events, 0);
        assert!(output.client.is_none());
    }
    #[test]
    fn a_beat_rest_without_an_explicit_tempo_lasts_half_a_second() {
        let mut f = Fixture::new();
        f.output
            .send((
                messages::NoteOn::new(60).unwrap(),
                Rest::new(Beats::from(1)),
            ))
            .unwrap();
        assert_eq!(*f.deadlines.borrow(), [0, 500_000_000]);
    }

    #[test]
    fn tuple_polls_an_iterator_after_the_preceding_scalar_run_sends() {
        let mut f = Fixture::new();
        let deadlines = Rc::clone(&f.deadlines);
        let source = std::iter::from_fn(|| {
            assert_eq!(*deadlines.borrow(), [0, 0]);
            None::<messages::NoteOn>
        });
        f.output
            .send((messages::NoteOn::new(60).unwrap(), source))
            .unwrap();
        assert_eq!(f.packets(), bytes(&[b"\x90\x3c\x5a"]));

        let unconsumed = std::iter::from_fn(|| -> Option<messages::NoteOn> {
            panic!("polled iterator after failed scalar preflight")
        });
        let error = f
            .output
            .send((Rest::new(Duration::MAX), unconsumed))
            .unwrap_err();
        assert_eq!(error.report.sent_events, 0);
        assert!(f.packets().is_empty());
    }
    #[test]
    fn scalar_note_report_counts_rounded_deadlines() {
        let mut f = Fixture::new();
        f.output = f
            .output
            .with_bpm(Rational::new(120_000_000_000, 1).unwrap())
            .unwrap();
        let report = f
            .output
            .send(TimedNote::new(Beats::from(1), 60).unwrap())
            .unwrap();
        assert_eq!(report.sent_events, 2);
        assert_eq!(report.rounded_events, 1);
    }
}

macro_rules! ump_values {
    ($($name:ident => $variant:ident),* $(,)?) => {
        $(impl From<crate::ump::$name> for OutputValue {
            fn from(value: crate::ump::$name) -> Self {
                crate::ump::PacketValue::$variant(value).into()
            }
        })*
    };
}
ump_values!(
    Noop => Noop,
    JrClock => JrClock,
    JrTimestamp => JrTimestamp,
    DeltaClockstampTicksPerQuarter => DeltaClockstampTicksPerQuarter,
    DeltaClockstamp => DeltaClockstamp,
    SysEx7Packet => SysEx7,
    SysEx8Packet => SysEx8,
    MixedDataSet => MixedDataSet,
    FlexData => FlexData,
    StreamMessage => Stream,
    OpaquePacket => Opaque,
);

// These validated system messages have no connection-relative channel fields.
macro_rules! system_values {
    ($module:ident: $($name:ident),* $(,)?) => {
        $(impl From<crate::$module::$name> for OutputValue {
            fn from(value: crate::$module::$name) -> Self {
                Payload::from(value).into()
            }
        })*
    };
}
crate::events::structured_sysex_types!(system_values);
