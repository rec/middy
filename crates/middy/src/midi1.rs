use crate::events::Payload;
use crate::messages::*;
use std::borrow::Cow;

#[doc = midi1_doc!(encode)]
pub fn encode(message: &(impl PrimitiveMessage + ?Sized)) -> Result<Vec<u8>, ValueError> {
    message.encode()
}

#[doc = midi1_doc!(expand)]
pub fn expand(command: &(impl Command + ?Sized)) -> Result<Vec<AnyMessage>, ValueError> {
    command.expand()
}

#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum OutputChannel {
    Preserve,
    Resolve(Option<u8>),
}

#[doc(hidden)]
pub enum PreparedOutput {
    Message(Vec<u8>),
    Command(Vec<Vec<u8>>),
}

/// Prepare typed MIDI 1 output for Rust playback and the Python binding.
#[doc(hidden)]
#[inline]
pub fn prepare_output(
    payload: Cow<'_, Payload>,
    channel: OutputChannel,
) -> Result<PreparedOutput, ValueError> {
    payload.validate()?;
    let payload = match channel {
        OutputChannel::Preserve => payload,
        OutputChannel::Resolve(channel) => {
            if let Payload::Message(message) = payload.as_ref() {
                if message
                    .channel()
                    .is_some_and(|assigned| channel.is_none_or(|channel| channel == assigned))
                {
                    return message.encode().map(PreparedOutput::Message);
                }
            }
            Cow::Owned(payload.into_owned().resolve_channel(channel)?)
        }
    };
    match payload.as_ref() {
        Payload::Message(message) => message.encode().map(PreparedOutput::Message),
        Payload::Command(command) => {
            let packets = command
                .expand()?
                .iter()
                .map(PrimitiveMessage::encode)
                .collect::<Result<_, _>>()?;
            Ok(PreparedOutput::Command(packets))
        }
        Payload::Ump(_) => Err(ValueError(
            "message and output protocols differ; no automatic translation".into(),
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = midi1_doc!(DiagnosticKind)]
pub enum DiagnosticKind {
    #[doc = midi1_doc!(UnexpectedData)]
    UnexpectedData,
    #[doc = midi1_doc!(UndefinedStatus)]
    UndefinedStatus,
    #[doc = midi1_doc!(UnexpectedEnd)]
    UnexpectedEnd,
    #[doc = midi1_doc!(InterruptedMessage)]
    InterruptedMessage,
    #[doc = midi1_doc!(InterruptedSysEx)]
    InterruptedSysEx,
    #[doc = midi1_doc!(SysExTooLarge)]
    SysExTooLarge,
    #[doc = midi1_doc!(TruncatedMessage)]
    TruncatedMessage,
    #[doc = midi1_doc!(TruncatedSysEx)]
    TruncatedSysEx,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = midi1_doc!(Diagnostic)]
pub struct Diagnostic {
    #[doc = midi1_doc!(Diagnostic.kind)]
    pub kind: DiagnosticKind,
    #[doc = midi1_doc!(Diagnostic.offset)]
    pub offset: usize,
    #[doc = midi1_doc!(Diagnostic.byte)]
    pub byte: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = midi1_doc!(DecodeItem)]
pub enum DecodeItem {
    #[doc = fields_doc!(Message)]
    Message(AnyMessage),
    #[doc = midi1_doc!(Diagnostic)]
    Diagnostic(Diagnostic),
}

#[derive(Clone, Debug)]
#[doc = midi1_doc!(Decoder)]
pub struct Decoder {
    sysex_limit: usize,
    offset: usize,
    message_start: usize,
    running: Option<u8>,
    pending: Option<u8>,
    data: [u8; 2],
    length: usize,
    sysex: SysExState,
}

impl Decoder {
    #[doc = midi1_doc!(DEFAULT_SYSEX_LIMIT)]
    pub const DEFAULT_SYSEX_LIMIT: usize = 1_048_576;

    #[doc = midi1_doc!(Decoder.new)]
    pub fn new(sysex_limit: usize) -> Result<Self, ValueError> {
        if sysex_limit == 0 {
            return Err(ValueError("sysex_limit must be positive".into()));
        }
        Ok(Self {
            sysex_limit,
            offset: 0,
            message_start: 0,
            running: None,
            pending: None,
            data: [0; 2],
            length: 0,
            sysex: SysExState::Idle,
        })
    }

    #[doc = midi1_doc!(Decoder.sysex_limit)]
    pub fn sysex_limit(&self) -> usize {
        self.sysex_limit
    }

    #[doc = midi1_doc!(Decoder.feed)]
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<DecodeItem> {
        self.decode(bytes, |item, _, _| item)
    }
    /// Absolute byte offsets for contributing bytes, inclusive. Realtime messages
    /// have their own span and do not consume the pending message's start.
    pub(crate) fn feed_spanned(&mut self, bytes: &[u8]) -> Vec<(DecodeItem, usize, usize)> {
        self.decode(bytes, |item, start, end| (item, start, end))
    }

    fn decode<T>(
        &mut self,
        mut bytes: &[u8],
        map: impl Fn(DecodeItem, usize, usize) -> T,
    ) -> Vec<T> {
        let mut result = Vec::new();
        while let Some((&byte, rest)) = bytes.split_first() {
            if byte < 128 && !matches!(self.sysex, SysExState::Idle) {
                // A status (including realtime) must still go through normal decoding.
                let count = if bytes.is_ascii() {
                    bytes.len()
                } else {
                    bytes.iter().position(|&b| b >= 128).unwrap()
                };
                if let SysExState::Collecting(data) = &mut self.sysex {
                    let remaining = self.sysex_limit - data.len();
                    if count > remaining {
                        self.sysex = SysExState::Discarding;
                        let offset = self.offset.saturating_add(remaining);
                        let item = DecodeItem::Diagnostic(Diagnostic {
                            kind: DiagnosticKind::SysExTooLarge,
                            offset,
                            byte: Some(bytes[remaining]),
                        });
                        result.push(map(item, offset, offset));
                    } else {
                        data.extend_from_slice(&bytes[..count]);
                    }
                }
                self.offset = self.offset.saturating_add(count);
                bytes = &bytes[count..];
                continue;
            }
            if byte < 128 && self.pending.is_none() || (128..247).contains(&byte) {
                self.message_start = self.offset;
            }
            let start = self.message_start;
            let end = self.offset;
            self.accept(byte, &mut |item| {
                let first = if byte >= 248 || matches!(item, DecodeItem::Diagnostic(_)) {
                    end
                } else {
                    start
                };
                result.push(map(item, first, end));
            });
            self.offset = self.offset.saturating_add(1);
            bytes = rest;
        }
        result
    }
    pub(crate) fn offset(&self) -> usize {
        self.offset
    }
    pub(crate) fn pending_start(&self) -> Option<usize> {
        if self.pending.is_some() || matches!(self.sysex, SysExState::Collecting(_)) {
            Some(self.message_start)
        } else {
            None
        }
    }

    #[doc = midi1_doc!(Decoder.finish)]
    pub fn finish(&mut self) -> Vec<DecodeItem> {
        let mut output = Vec::new();
        if matches!(self.sysex, SysExState::Collecting(_)) {
            output.push(self.diagnostic(DiagnosticKind::TruncatedSysEx, None));
        } else if self.pending.is_some() {
            output.push(self.diagnostic(DiagnosticKind::TruncatedMessage, None));
        }
        self.reset();
        output
    }

    #[doc = midi1_doc!(Decoder.reset)]
    pub fn reset(&mut self) {
        self.running = None;
        self.pending = None;
        self.length = 0;
        self.sysex = SysExState::Idle;
    }

    fn diagnostic(&self, kind: DiagnosticKind, byte: Option<u8>) -> DecodeItem {
        DecodeItem::Diagnostic(Diagnostic {
            kind,
            offset: self.offset,
            byte,
        })
    }

    fn accept(&mut self, byte: u8, output: &mut impl FnMut(DecodeItem)) {
        // All real-time statuses, including reserved ones, preserve unfinished
        // messages, SysEx and running status. SystemReset is a wire value here;
        // interpreting its effects on an instrument is outside the codec.
        if byte >= 0xf8 {
            let message = match byte {
                0xf8 => Some(AnyMessage::TimingClock(
                    TimingClock::new().expect("valid system message"),
                )),
                0xfa => Some(AnyMessage::Start(
                    Start::new().expect("valid system message"),
                )),
                0xfb => Some(AnyMessage::Continue(
                    Continue::new().expect("valid system message"),
                )),
                0xfc => Some(AnyMessage::Stop(Stop::new().expect("valid system message"))),
                0xfe => Some(AnyMessage::ActiveSensing(
                    ActiveSensing::new().expect("valid system message"),
                )),
                0xff => Some(AnyMessage::SystemReset(
                    SystemReset::new().expect("valid system message"),
                )),
                _ => None,
            };
            if let Some(message) = message {
                output(DecodeItem::Message(message));
            } else {
                output(self.diagnostic(DiagnosticKind::UndefinedStatus, Some(byte)));
            }
            return;
        }
        if byte < 0x80 {
            if self.pending.is_none() {
                self.pending = self.running;
            }
            let Some(status) = self.pending else {
                output(self.diagnostic(DiagnosticKind::UnexpectedData, Some(byte)));
                return;
            };
            self.data[self.length] = byte;
            self.length += 1;
            if self.length == data_length(status) {
                output(DecodeItem::Message(short_message(status, self.data)));
                self.pending = None;
                self.length = 0;
            }
            return;
        }

        match std::mem::replace(&mut self.sysex, SysExState::Idle) {
            SysExState::Collecting(data) if byte == 0xf7 => {
                // Only seven-bit bytes are admitted above.
                output(DecodeItem::Message(AnyMessage::SysEx(
                    SysEx::new(data).expect("decoder admits only seven-bit SysEx payload"),
                )));
                return;
            }
            SysExState::Discarding if byte == 0xf7 => return,
            SysExState::Collecting(_) => {
                output(self.diagnostic(DiagnosticKind::InterruptedSysEx, Some(byte)));
            }
            _ => {}
        }
        if self.pending.take().is_some() {
            output(self.diagnostic(DiagnosticKind::InterruptedMessage, Some(byte)));
        }
        self.length = 0;
        self.running = (byte < 0xf0).then_some(byte);
        match byte {
            0xf0 => self.sysex = SysExState::Collecting(Vec::new()),
            0xf4 | 0xf5 => output(self.diagnostic(DiagnosticKind::UndefinedStatus, Some(byte))),
            0xf6 => output(DecodeItem::Message(AnyMessage::TuneRequest(
                TuneRequest::new().expect("valid system message"),
            ))),
            0xf7 => output(self.diagnostic(DiagnosticKind::UnexpectedEnd, Some(byte))),
            _ => self.pending = Some(byte),
        }
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new(Self::DEFAULT_SYSEX_LIMIT).expect("nonzero default limit")
    }
}

#[derive(Clone, Debug)]
enum SysExState {
    Idle,
    Collecting(Vec<u8>),
    Discarding,
}

fn data_length(status: u8) -> usize {
    match status {
        0xc0..=0xdf | 0xf1 | 0xf3 => 1,
        _ => 2,
    }
}

fn short_message(status: u8, data: [u8; 2]) -> AnyMessage {
    let channel = i64::from((status & 15) + 1);
    let [a, b] = data.map(i64::from);
    // Status and data ranges are established by accept(); no caller-provided
    // unchecked indexing or unchecked message constructor is exposed.
    match status {
        0x80..=0x8f => AnyMessage::NoteOff(
            NoteOff::new(a)
                .and_then(|m| m.with_velocity(b))
                .and_then(|m| m.with_channel(channel))
                .unwrap(),
        ),
        0x90..=0x9f => AnyMessage::NoteOn(
            NoteOn::new(a)
                .and_then(|m| m.with_velocity(b))
                .and_then(|m| m.with_channel(channel))
                .unwrap(),
        ),
        0xa0..=0xaf => AnyMessage::PolyPressure(
            PolyPressure::new(a)
                .and_then(|m| m.with_pressure(b))
                .and_then(|m| m.with_channel(channel))
                .unwrap(),
        ),
        0xb0..=0xbf => AnyMessage::ControlChange(
            ControlChange::new(a, b)
                .and_then(|m| m.with_channel(channel))
                .unwrap(),
        ),
        0xc0..=0xcf => AnyMessage::ProgramChange(
            ProgramChange::new(a + 1)
                .and_then(|m| m.with_channel(channel))
                .unwrap(),
        ),
        0xd0..=0xdf => AnyMessage::ChannelPressure(
            ChannelPressure::new()
                .and_then(|m| m.with_pressure(a))
                .and_then(|m| m.with_channel(channel))
                .unwrap(),
        ),
        0xe0..=0xef => AnyMessage::PitchBend(
            PitchBend::new()
                .and_then(|m| m.with_value(a + (b << 7) - 8192))
                .and_then(|m| m.with_channel(channel))
                .unwrap(),
        ),
        0xf1 => AnyMessage::QuarterFrame(QuarterFrame::new(a >> 4, a & 15).unwrap()),
        0xf2 => AnyMessage::SongPosition(SongPosition::new(a + (b << 7)).unwrap()),
        0xf3 => AnyMessage::SongSelect(SongSelect::new(a).unwrap()),
        _ => unreachable!("only data-bearing statuses reach short_message"),
    }
}

macro_rules! encode_short {
    ($($name:ident ($value:ident) => $bytes:expr;)*) => {
        $(impl PrimitiveMessage for $name {
            fn encode(&$value) -> Result<Vec<u8>, ValueError> { require_ungrouped($value.group())?; Ok($bytes) }
        })*
        impl PrimitiveMessage for AnyMessage {
            fn encode(&self) -> Result<Vec<u8>, ValueError> {
                match self {
                    $(Self::$name(message) => message.encode(),)*
                    Self::SysEx(message) => message.encode(),
                    _ => Err(ValueError("MIDI 2 requires UMP encoding; convert explicitly for MIDI 1".into())),
                }
            }
        }
    };
}

impl SysEx {
    pub(crate) fn append_midi1(&self, bytes: &mut Vec<u8>) {
        bytes.push(0xf0);
        bytes.extend_from_slice(self.data());
        bytes.push(0xf7);
    }
}

impl PrimitiveMessage for SysEx {
    fn encode(&self) -> Result<Vec<u8>, ValueError> {
        require_ungrouped(self.group())?;
        let mut bytes = Vec::with_capacity(self.data().len() + 2);
        self.append_midi1(&mut bytes);
        Ok(bytes)
    }
}

fn cc(channel: u8, controller: u8, value: u8) -> ControlChange {
    ControlChange::new(controller.into(), value.into())
        .and_then(|m| m.with_channel(channel.into()))
        .expect("expanded fields have validated wire ranges")
}

fn parameter_command(channel: u8, parameter: u16, msb: u8, data: &[(u8, u8)]) -> Vec<AnyMessage> {
    let mut messages = Vec::with_capacity(data.len() + 4);
    let mut push = |controller, value| {
        messages.push(AnyMessage::ControlChange(cc(channel, controller, value)));
    };
    push(msb, (parameter >> 7) as u8);
    push(msb - 1, (parameter & 127) as u8);
    for &(controller, value) in data {
        push(controller, value);
    }
    push(101, 127);
    push(100, 127);
    messages
}

impl Command for ControlChange {
    fn expand(&self) -> Result<Vec<AnyMessage>, ValueError> {
        if self.version() != 1 {
            return Err(ValueError(
                "MIDI 2 requires UMP encoding; convert explicitly for MIDI 1".into(),
            ));
        }
        if self.resolution() != 14 {
            self.resolved_channel()?;
            return Ok(vec![AnyMessage::ControlChange(self.clone())]);
        }
        inherit_command(
            self,
            self.group(),
            vec![
                cc(
                    self.resolved_channel()?,
                    self.controller(),
                    (self.value() >> 7) as u8,
                ),
                cc(
                    self.resolved_channel()?,
                    self.controller() + 32,
                    (self.value() & 127) as u8,
                ),
            ]
            .into_iter()
            .map(AnyMessage::ControlChange)
            .collect(),
        )
    }
}

impl Command for ParameterSet {
    fn expand(&self) -> Result<Vec<AnyMessage>, ValueError> {
        let data: &[(u8, u8)] = if self.resolution() == 7 {
            &[(6, self.value() as u8)]
        } else {
            &[
                (6, (self.value() >> 7) as u8),
                (38, (self.value() & 127) as u8),
            ]
        };
        let selector = match self.family() {
            crate::controls::ParameterFamily::Rpn => 101,
            crate::controls::ParameterFamily::Nrpn => 99,
        };
        inherit_command(
            self,
            self.group(),
            parameter_command(self.resolved_channel()?, self.parameter(), selector, data),
        )
    }
}
impl Command for AnyCommand {
    fn expand(&self) -> Result<Vec<AnyMessage>, ValueError> {
        match self {
            Self::ControlChange(command) => command.expand(),
            Self::ParameterSet(command) => command.expand(),
            Self::ParameterStep(command) => command.expand(),
            Self::ProgramChange(command) => command.expand(),
            Self::ZoneConfiguration(command) => command.expand(),
        }
    }
}

impl Command for ProgramChange {
    fn expand(&self) -> Result<Vec<AnyMessage>, ValueError> {
        if self.version() != 1 {
            return Err(ValueError("MIDI 2 program changes use UMP encoding".into()));
        }
        let channel = self.resolved_channel()?;
        let mut values = Vec::new();
        if let (Some(msb), Some(lsb)) = (self.bank_msb(), self.bank_lsb()) {
            values.extend([
                AnyMessage::ControlChange(cc(channel, 0, msb)),
                AnyMessage::ControlChange(cc(channel, 32, lsb)),
            ]);
        }
        values.push(AnyMessage::ProgramChange(
            ProgramChange::new(self.program().into())?.with_channel(channel.into())?,
        ));
        inherit_command(self, self.group(), values)
    }
}

impl Command for ParameterStep {
    fn expand(&self) -> Result<Vec<AnyMessage>, ValueError> {
        use crate::controls::{ParameterFamily, StepDirection};
        let selector = match self.family() {
            ParameterFamily::Rpn => 101,
            ParameterFamily::Nrpn => 99,
        };
        let controller = match self.direction() {
            StepDirection::Increment => 96,
            StepDirection::Decrement => 97,
        };
        inherit_command(
            self,
            self.group(),
            parameter_command(
                self.resolved_channel()?,
                self.parameter(),
                selector,
                &[(controller, 0)],
            ),
        )
    }
}

encode_short! {
    NoteOn(self) => vec![0x90 | (self.midi1_channel()? - 1), self.note().number(), self.velocity() as u8];
    NoteOff(self) => vec![0x80 | (self.midi1_channel()? - 1), self.note().number(), self.velocity() as u8];
    PolyPressure(self) => vec![0xa0 | (self.midi1_channel()? - 1), self.note().number(), self.pressure() as u8];
    ControlChange(self) => vec![0xb0 | (self.midi1_channel()? - 1), self.controller(), self.value() as u8];
    ProgramChange(self) => vec![0xc0 | (self.midi1_channel()? - 1), self.program() - 1];
    ChannelPressure(self) => vec![0xd0 | (self.midi1_channel()? - 1), self.pressure() as u8];
    PitchBend(self) => {
        let channel = self.midi1_channel()?;
        let wire = (self.value() + 8192) as u16;
        vec![0xe0 | (channel - 1), (wire & 127) as u8, (wire >> 7) as u8]
    };
    QuarterFrame(self) => vec![0xf1, (self.message_type() << 4) | self.value()];
    SongPosition(self) => vec![0xf2, (self.position() & 127) as u8, (self.position() >> 7) as u8];
    SongSelect(self) => vec![0xf3, self.song()];
    TuneRequest(self) => vec![0xf6];
    TimingClock(self) => vec![0xf8];
    Start(self) => vec![0xfa];
    Continue(self) => vec![0xfb];
    Stop(self) => vec![0xfc];
    ActiveSensing(self) => vec![0xfe];
    SystemReset(self) => vec![0xff];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sysex_runs_preserve_offsets_across_realtime_and_limit_boundaries() {
        let wire = [0xf0, 1, 2, 0xf8, 3, 4, 5, 6, 0xf7, 0xf0, 7, 8, 0xf7];
        for cut in 0..=wire.len() {
            let mut decoder = Decoder::new(4).unwrap();
            let mut items = decoder.feed_spanned(&wire[..cut]);
            items.extend(decoder.feed_spanned(&wire[cut..]));
            assert_eq!(items.len(), 3);
            assert!(matches!(
                items[0],
                (DecodeItem::Message(AnyMessage::TimingClock(_)), 3, 3)
            ));
            assert!(matches!(&items[1], (DecodeItem::Diagnostic(d), 6, 6)
                if d.kind == DiagnosticKind::SysExTooLarge && d.offset == 6 && d.byte == Some(5)));
            assert!(
                matches!(&items[2], (DecodeItem::Message(AnyMessage::SysEx(v)), 9, 12)
                if v.data() == [7, 8])
            );
            assert_eq!(decoder.offset(), wire.len());
            assert!(decoder.finish().is_empty());
        }
    }
}
