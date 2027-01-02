pub use crate::event_views::{Observation, Value as ObservationValue, View};
use crate::files::invalid;
pub use crate::live::{
    Decoder as PacketDecoder, Diagnostic as StreamDiagnostic,
    DiagnosticKind as StreamDiagnosticKind, Item as InputItem,
};
use crate::messages::{AnyCommand, AnyMessage};
#[doc(hidden)]
pub use crate::playback::SourceTiming;
pub use crate::playback::{
    play, Cancellation, Cause as PlaybackCause, Failure as PlaybackError, Mapping as ClockMapping,
    MonotonicClock, Planned as PlannedEvent, Planner as PlaybackPlan, PlaybackClock,
    Report as PlaybackReport,
};
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = events_doc!(ReceivedPacket)]
pub struct ReceivedPacket {
    #[doc = events_doc!(ReceivedPacket.packet)]
    pub packet: crate::transport::Packet,
    #[doc = events_doc!(ReceivedPacket.clock)]
    pub clock: Clock,
    #[doc = events_doc!(ReceivedPacket.timestamp_ns)]
    pub timestamp_ns: Option<i64>,
    #[doc = events_doc!(ReceivedPacket.sequence)]
    pub sequence: Option<u64>,
}

/// Borrow an input item, or feed a message or diagnostic directly without boxing it.
#[derive(Clone, Copy)]
pub enum InputItemRef<'a> {
    #[doc = fields_doc!(Message)]
    Message(&'a Payload),
    #[doc = fields_doc!(Diagnostic)]
    Diagnostic(&'a StreamDiagnostic),
}
impl<'a> From<&'a InputItem> for InputItemRef<'a> {
    fn from(item: &'a InputItem) -> Self {
        match item {
            InputItem::Message(message) => Self::Message(message),
            InputItem::Diagnostic(diagnostic) => Self::Diagnostic(diagnostic),
        }
    }
}
impl<'a> From<&'a Payload> for InputItemRef<'a> {
    fn from(message: &'a Payload) -> Self {
        Self::Message(message)
    }
}
impl<'a> From<&'a StreamDiagnostic> for InputItemRef<'a> {
    fn from(diagnostic: &'a StreamDiagnostic) -> Self {
        Self::Diagnostic(diagnostic)
    }
}
use crate::transport::{Backend, TimestampMode};
use crate::ump::PacketValue;
use std::io;
use std::sync::Arc;

/// A sequence item or an explicit wait, as produced by [`with_gap`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GapItem<T> {
    #[doc = events_doc!(Item)]
    Item(T),
    #[doc = events_doc!(Rest)]
    Rest(crate::Rest),
}

#[doc = events_doc!(with_gap)]
pub fn with_gap<T>(
    items: impl IntoIterator<Item = T>,
    gap: impl Into<crate::messages::MusicalDuration>,
) -> impl Iterator<Item = GapItem<T>> {
    let rest = crate::Rest::new(gap);
    items
        .into_iter()
        .flat_map(move |i| [GapItem::Item(i), GapItem::Rest(rest)])
}

#[derive(Clone, PartialEq, Eq, Hash)]
#[doc = events_doc!(Clock)]
pub struct Clock {
    description: Arc<ClockDescription>,
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct ClockDescription {
    identity: String,
    numerator: u64,
    denominator: u64,
    origin: String,
    resolution_ticks: Option<u64>,
    backend: Option<i32>,
    mode: Option<TimestampMode>,
}
impl Clock {
    #[doc = events_doc!(Clock.new)]
    pub fn new(
        identity: String,
        numerator: u64,
        denominator: u64,
        origin: String,
        resolution_ticks: Option<u64>,
    ) -> io::Result<Self> {
        if identity.is_empty()
            || origin.is_empty()
            || numerator == 0
            || denominator == 0
            || resolution_ticks == Some(0)
        {
            return Err(invalid(0, "invalid clock descriptor"));
        }
        Ok(Self {
            description: Arc::new(ClockDescription {
                identity,
                numerator,
                denominator,
                origin,
                resolution_ticks,
                backend: None,
                mode: None,
            }),
        })
    }
    #[doc = events_doc!(with_transport)]
    pub fn with_transport(self, backend: Backend, mode: TimestampMode) -> Self {
        self.with_backend_id(backend as i32, mode)
    }
    pub(crate) fn with_backend_id(mut self, backend: i32, mode: TimestampMode) -> Self {
        let description = Arc::make_mut(&mut self.description);
        description.backend = Some(backend);
        description.mode = Some(mode);
        self
    }
    #[doc = events_doc!(Clock.identity)]
    pub fn identity(&self) -> &str {
        &self.description.identity
    }
    #[doc = events_doc!(Clock.tick_numerator)]
    pub fn tick_numerator(&self) -> u64 {
        self.description.numerator
    }
    #[doc = events_doc!(Clock.tick_denominator)]
    pub fn tick_denominator(&self) -> u64 {
        self.description.denominator
    }
    #[doc = events_doc!(Clock.origin)]
    pub fn origin(&self) -> &str {
        &self.description.origin
    }
    #[doc = events_doc!(Clock.resolution_ticks)]
    pub fn resolution_ticks(&self) -> Option<u64> {
        self.description.resolution_ticks
    }
    #[doc = events_doc!(Clock.resolution_ns)]
    pub fn resolution_ns(&self) -> Option<u64> {
        let n = u128::from(self.resolution_ticks()?)
            .checked_mul(u128::from(self.tick_numerator()))?
            .checked_mul(1_000_000_000)?;
        let d = u128::from(self.tick_denominator());
        if n % d == 0 {
            (n / d).try_into().ok()
        } else {
            None
        }
    }
    pub(crate) fn backend_id(&self) -> Option<i32> {
        self.description.backend
    }
    #[doc = events_doc!(Clock.backend)]
    pub fn backend(&self) -> io::Result<Option<Backend>> {
        self.backend_id()
            .map(|id| {
                Backend::from_id(id).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("unknown saved native backend {id}"),
                    )
                })
            })
            .transpose()
    }
    #[doc = events_doc!(Clock.mode)]
    pub fn mode(&self) -> Option<TimestampMode> {
        self.description.mode
    }
    #[doc = events_doc!(Clock.validate_packet_time)]
    pub fn validate_packet_time(&self, timestamp_ns: Option<i64>) -> io::Result<()> {
        if self.tick_numerator() != 1
            || self.tick_denominator() != 1_000_000_000
            || self.backend()?.is_none()
        {
            return Err(invalid(0, "ReceivedPacket requires a native nanosecond clock; use Timestamp for general clocks"));
        }
        if self.mode() == Some(TimestampMode::Off) && timestamp_ns.is_some() {
            return Err(invalid(0, "disabled timestamps must be None"));
        }
        Ok(())
    }
}
impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clock")
            .field("identity", &self.description.identity)
            .field("numerator", &self.description.numerator)
            .field("denominator", &self.description.denominator)
            .field("origin", &self.description.origin)
            .field("resolution_ticks", &self.description.resolution_ticks)
            .field("backend", &self.description.backend)
            .field("mode", &self.description.mode)
            .finish()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(Timestamp)]
pub struct Timestamp {
    #[doc = events_doc!(Timestamp.ticks)]
    pub ticks: i64,
    #[doc = events_doc!(Timestamp.clock)]
    pub clock: Clock,
}
impl Timestamp {
    #[doc = events_doc!(Timestamp.seconds)]
    pub fn seconds(&self) -> io::Result<Rational> {
        if self.clock.mode() == Some(crate::transport::TimestampMode::Off) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "disabled clock has no timestamps",
            ));
        }
        Rational::new(i128::from(self.ticks), 1)?.multiply(
            self.clock.tick_numerator().into(),
            self.clock.tick_denominator().into(),
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(SourceSpan)]
pub struct SourceSpan {
    #[doc = events_doc!(SourceSpan.first_packet)]
    pub first_packet: u64,
    #[doc = events_doc!(SourceSpan.last_packet)]
    pub last_packet: u64,
    #[doc = events_doc!(SourceSpan.first_timestamp)]
    pub first_timestamp: Option<Timestamp>,
    #[doc = events_doc!(SourceSpan.last_timestamp)]
    pub last_timestamp: Option<Timestamp>,
}
impl SourceSpan {
    #[doc = events_doc!(validate)]
    pub fn validate(&self, timestamp: Option<&Timestamp>) -> io::Result<()> {
        if self.first_packet > self.last_packet {
            return Err(invalid(0, "reversed packet span"));
        }
        let clocks = [
            self.first_timestamp.as_ref(),
            self.last_timestamp.as_ref(),
            timestamp,
        ];
        let mut first = None;
        for t in clocks.into_iter().flatten() {
            if t.clock.mode() == Some(crate::transport::TimestampMode::Off) {
                return Err(invalid(0, "disabled clock cannot have span timestamps"));
            }
            if first.is_some_and(|c| c != &t.clock) {
                return Err(invalid(0, "a message cannot span clock generations"));
            }
            first = Some(&t.clock);
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(Payload)]
pub enum Payload {
    #[doc = fields_doc!(Message)]
    Message(AnyMessage),
    #[doc = events_doc!(Ump)]
    Ump(PacketValue),
    #[doc = events_doc!(Command)]
    Command(AnyCommand),
}
crate::messages::enum_metadata!(Payload {
    Message,
    Ump,
    Command
});
impl From<AnyMessage> for Payload {
    fn from(value: AnyMessage) -> Self {
        match value {
            AnyMessage::ProgramChange(v) if v.version() == 1 && v.bank_msb().is_some() => {
                Self::Command(AnyCommand::ProgramChange(v))
            }
            AnyMessage::ControlChange(v) if v.version() == 1 && v.resolution() == 14 => {
                Self::Command(AnyCommand::ControlChange(v))
            }
            v => Self::Message(v),
        }
    }
}
impl From<PacketValue> for Payload {
    fn from(value: PacketValue) -> Self {
        Self::Ump(value)
    }
}
impl From<AnyCommand> for Payload {
    fn from(value: AnyCommand) -> Self {
        Self::Command(value)
    }
}
macro_rules! semantic_payloads {
    ($($name:ident),*) => { $(impl From<crate::messages::$name> for Payload {
        fn from(value: crate::messages::$name) -> Self { AnyMessage::$name(value).into() }
    })* };
}
semantic_payloads!(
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
    SysEx,
    PerNoteController,
    PerNoteManagement,
    ParameterController,
    RelativeParameterController,
    PerNotePitchBend
);

macro_rules! structured_sysex_types {
    ($impl:ident) => {
        $impl!(gm: GmMode, ControllerDestination, KeyBasedControl, GlobalParameterControl);
        $impl!(universal: IdentityRequest, IdentityReply, MasterVolume, MasterFineTuning, MasterCoarseTuning);
        $impl!(timecode: FullFrame);
        $impl!(ci: Management);
        $impl!(tuning: TuningMessage, BulkDumpRequest, BulkDump, ScaleOctaveDump, NoteChange, ScaleOctaveChange);
    };
}
pub(crate) use structured_sysex_types;

macro_rules! profile_payloads {
    ($module:ident: $($name:ident),* $(,)?) => {
        $(impl From<crate::$module::$name> for Payload {
            fn from(value: crate::$module::$name) -> Self {
                use crate::messages::{Message, PrimitiveMessage, SysEx};
                let wire = value.encode().expect("validated system message");
                let sysex = SysEx::from_wire(&wire).expect("validated SysEx framing");
                match value.metadata() {
                    Some(metadata) => sysex.with_metadata(metadata.clone()).expect("validated message metadata").into(),
                    None => sysex.into(),
                }
            }
        })*
    };
}
structured_sysex_types!(profile_payloads);

macro_rules! command_payloads {
    ($module:ident: $($name:ident),*) => { $(impl From<crate::$module::$name> for Payload {
        fn from(value: crate::$module::$name) -> Self { Self::Command(AnyCommand::$name(value)) }
    })* };
}
command_payloads!(messages: ParameterSet,ParameterStep);

command_payloads!(mpe: ZoneConfiguration);
macro_rules! packet_payloads {
    ($($name:ident => $variant:ident),*) => { $(impl From<crate::ump::$name> for Payload {
        fn from(value: crate::ump::$name) -> Self { Self::Ump(PacketValue::$variant(value)) }
    })* };
}
packet_payloads!(Noop=>Noop,JrClock=>JrClock,JrTimestamp=>JrTimestamp,
    DeltaClockstampTicksPerQuarter=>DeltaClockstampTicksPerQuarter,DeltaClockstamp=>DeltaClockstamp,
    SysEx7Packet=>SysEx7,SysEx8Packet=>SysEx8,MixedDataSet=>MixedDataSet,
    FlexData=>FlexData,StreamMessage=>Stream,OpaquePacket=>Opaque);
impl Payload {
    /// Resolve connection-relative channels while preserving all other fields.
    pub fn resolve_channel(self, channel: Option<u8>) -> Result<Self, crate::messages::ValueError> {
        if channel.is_some_and(|c| !(1..=16).contains(&c)) {
            return Err(crate::messages::ValueError(
                "channel must be in 1..=16".into(),
            ));
        }
        match self {
            Self::Message(v) => {
                let channel = channel.or(v.channel()).unwrap_or(1);
                Ok(Self::Message(v.with_channel(channel.into())?))
            }
            Self::Command(v) => {
                let channel = channel.or(v.channel()).unwrap_or(1);
                Ok(Self::Command(v.with_channel(channel.into())?))
            }
            v => Ok(v),
        }
    }
    #[doc = events_doc!(validate)]
    pub fn validate(&self) -> Result<(), crate::messages::ValueError> {
        match self {
            Self::Message(AnyMessage::ProgramChange(v))
                if v.version() == 1 && v.bank_msb().is_some() =>
            {
                Err(crate::messages::ValueError(
                    "banked MIDI 1 ProgramChange must be classified as a command".into(),
                ))
            }
            Self::Command(AnyCommand::ProgramChange(v))
                if v.version() != 1 || v.bank_msb().is_none() =>
            {
                Err(crate::messages::ValueError(
                    "program command requires MIDI 1 with a bank".into(),
                ))
            }
            Self::Message(AnyMessage::ControlChange(v))
                if v.version() == 1 && v.resolution() == 14 =>
            {
                Err(crate::messages::ValueError(
                    "14-bit ControlChange must be classified as a command".into(),
                ))
            }
            Self::Command(AnyCommand::ControlChange(v))
                if v.version() != 1 || v.resolution() != 14 =>
            {
                Err(crate::messages::ValueError(
                    "controller command requires MIDI 1 with 14-bit resolution".into(),
                ))
            }
            _ => Ok(()),
        }
    }
    #[doc = fields_doc!(group)]
    pub fn group(&self) -> Option<u8> {
        match self {
            Self::Message(v) => v.group(),
            Self::Ump(v) => v.group(),
            Self::Command(v) => v.group(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(Rational)]
pub struct Rational {
    numerator: i128,
    denominator: i128,
}
impl From<i32> for Rational {
    fn from(value: i32) -> Self {
        Self {
            numerator: value.into(),
            denominator: 1,
        }
    }
}
impl Rational {
    #[doc = events_doc!(Rational.new)]
    pub fn new(numerator: i128, denominator: i128) -> io::Result<Self> {
        if denominator <= 0 {
            return Err(invalid(0, "denominator must be positive"));
        }
        let g = gcd(numerator.unsigned_abs(), denominator as u128);
        Ok(Self {
            numerator: numerator / (g as i128),
            denominator: denominator / (g as i128),
        })
    }
    #[doc = events_doc!(Rational.numerator)]
    pub fn numerator(&self) -> i128 {
        self.numerator
    }
    #[doc = events_doc!(Rational.denominator)]
    pub fn denominator(&self) -> i128 {
        self.denominator
    }
    #[doc = events_doc!(checked_add)]
    pub fn checked_add(self, rhs: Self) -> io::Result<Self> {
        let g = gcd(self.denominator as u128, rhs.denominator as u128) as i128;
        let a = self.denominator / g;
        let b = rhs.denominator / g;
        let n = self
            .numerator
            .checked_mul(b)
            .and_then(|v| rhs.numerator.checked_mul(a).and_then(|r| v.checked_add(r)))
            .ok_or_else(|| invalid(0, "rational overflow"))?;
        Self::new(
            n,
            a.checked_mul(rhs.denominator)
                .ok_or_else(|| invalid(0, "rational overflow"))?,
        )
    }
    #[doc = events_doc!(checked_sub)]
    pub fn checked_sub(self, rhs: Self) -> io::Result<Self> {
        let g = gcd(self.denominator as u128, rhs.denominator as u128) as i128;
        let a = self.denominator / g;
        let b = rhs.denominator / g;
        let n = self
            .numerator
            .checked_mul(b)
            .and_then(|v| rhs.numerator.checked_mul(a).and_then(|r| v.checked_sub(r)))
            .ok_or_else(|| invalid(0, "rational overflow"))?;
        Self::new(
            n,
            a.checked_mul(rhs.denominator)
                .ok_or_else(|| invalid(0, "rational overflow"))?,
        )
    }
    #[doc = events_doc!(multiply)]
    pub fn multiply(self, n: i128, d: i128) -> io::Result<Self> {
        let rhs = Self::new(n, d)?;
        let a = gcd(self.numerator.unsigned_abs(), rhs.denominator as u128) as i128;
        let b = gcd(rhs.numerator.unsigned_abs(), self.denominator as u128) as i128;
        Self::new(
            (self.numerator / a)
                .checked_mul(rhs.numerator / b)
                .ok_or_else(|| invalid(0, "rational overflow"))?,
            (self.denominator / b)
                .checked_mul(rhs.denominator / a)
                .ok_or_else(|| invalid(0, "rational overflow"))?,
        )
    }
    #[doc = events_doc!(Rational.round)]
    pub fn round(self, allow_rounding: bool) -> io::Result<(i128, Self)> {
        let q = self.numerator.div_euclid(self.denominator);
        let r = self.numerator.rem_euclid(self.denominator);
        if r != 0 && !allow_rounding {
            return Err(invalid(0, "conversion requires rounding permission"));
        }
        let up = r > self.denominator - r || r == self.denominator - r && q % 2 != 0;
        let result = q + i128::from(up);
        let error = Self::new(
            result
                .checked_mul(self.denominator)
                .and_then(|v| v.checked_sub(self.numerator))
                .ok_or_else(|| invalid(0, "rounding overflow"))?,
            self.denominator,
        )?;
        Ok((result, error))
    }
}
pub(crate) fn tempo_field(bpm: Rational, units_per_second: i128, maximum: u32) -> io::Result<u32> {
    if bpm.numerator() <= 0 {
        return Err(invalid(0, "BPM must be positive"));
    }
    let period =
        Rational::new(bpm.denominator(), bpm.numerator())?.multiply(60 * units_per_second, 1)?;
    if period.denominator() != 1 {
        return Err(invalid(
            0,
            "tempo cannot be represented exactly in the MIDI field",
        ));
    }
    u32::try_from(period.numerator())
        .ok()
        .filter(|value| *value <= maximum)
        .ok_or_else(|| invalid(0, "tempo exceeds the MIDI field range"))
}
fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

/// Opaque conversion/connection generation identity. It is not a timestamp origin.
pub(crate) fn fresh_identity(kind: &str) -> io::Result<String> {
    use std::sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    };
    static NAMESPACE: OnceLock<String> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let namespace = NAMESPACE
        .get_or_init(|| format!("{}:{:?}", std::process::id(), std::time::SystemTime::now()));
    let mut n = NEXT.load(Ordering::Relaxed);
    loop {
        let next = n
            .checked_add(1)
            .ok_or_else(|| invalid(0, "clock generation space exhausted"))?;
        match NEXT.compare_exchange_weak(n, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Ok(format!("{namespace}:{kind}:{n}")),
            Err(current) => n = current,
        }
    }
}
pub(crate) fn source_matches(input: &str, source: Option<&str>) -> bool {
    source.is_some_and(|source| {
        source == input
            || source
                .strip_prefix(input)
                .is_some_and(|s| s.starts_with('/'))
    })
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(PortInfo)]
pub struct PortInfo {
    #[doc = events_doc!(PortInfo.identity)]
    pub identity: String,
    #[doc = events_doc!(PortInfo.name)]
    pub name: String,
    #[doc = events_doc!(PortInfo.backend)]
    pub backend: crate::transport::Backend,
    #[doc = events_doc!(PortInfo.backend_id)]
    pub backend_id: u64,
}
impl PortInfo {
    #[doc = events_doc!(PortInfo.from_port)]
    pub fn from_port(port: &crate::transport::Port) -> io::Result<Self> {
        Self::new(port.name().into(), port.backend(), port.backend_id())
    }

    #[doc = events_doc!(PortInfo.new)]
    pub fn new(
        name: String,
        backend: crate::transport::Backend,
        backend_id: u64,
    ) -> std::io::Result<Self> {
        Ok(Self {
            identity: fresh_identity("port")?,
            name,
            backend,
            backend_id,
        })
    }
}
