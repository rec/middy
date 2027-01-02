use crate::events::Payload;
pub use crate::file_timing::{ClipReader as TimedMessages, ClipTimeline as Timeline};
use crate::files::{invalid, Source};
use crate::ump::{self, PacketValue, UmpValue};
use std::io::{self, Read, Write};
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = clip_doc!(Entry)]
pub struct Entry {
    tick: Option<u64>,
    in_sequence: bool,
    message: Payload,
}
impl Entry {
    /// Construct a single entry. Ordering and accumulated time depend on the clip.
    pub fn new(
        tick: Option<u64>,
        in_sequence: bool,
        message: impl Into<Payload>,
    ) -> io::Result<Self> {
        let message = message.into();
        validate_packet(&message, 0)?;
        message.encode_words()?;
        match (&message, tick) {
            (Payload::Ump(PacketValue::SysEx7(_)), None) if !in_sequence => (),
            (_, None) => return Err(invalid(0, "only profile-tag packets may omit a tick")),
            (Payload::Ump(PacketValue::DeltaClockstamp(delta)), Some(tick))
                if tick < u64::from(delta.ticks()) =>
            {
                return Err(invalid(0, "clip tick is less than the delta clockstamp"));
            }
            (Payload::Ump(PacketValue::DeltaClockstampTicksPerQuarter(_)), Some(tick))
                if tick != 0 || in_sequence =>
            {
                return Err(invalid(0, "DCTPQ belongs before the sequence at tick zero"));
            }
            (Payload::Ump(PacketValue::Stream(marker)), Some(_))
                if matches!(marker.status(), 32 | 33) && !in_sequence =>
            {
                return Err(invalid(0, "clip markers belong in the sequence"));
            }
            _ => (),
        }
        Ok(Self {
            tick,
            in_sequence,
            message,
        })
    }
    #[doc = clip_doc!(Entry.tick)]
    pub fn tick(&self) -> Option<u64> {
        self.tick
    }
    #[doc = clip_doc!(Entry.in_sequence)]
    pub fn in_sequence(&self) -> bool {
        self.in_sequence
    }
    #[doc = clip_doc!(Entry.message)]
    pub fn message(&self) -> &Payload {
        &self.message
    }
}
#[derive(Default, Clone)]
struct State {
    tick: u64,
    dcs: bool,
    tpq: bool,
    started: bool,
    ended: bool,
    last_dcs: bool,
    header_events: usize,
    tempo: bool,
    signature: bool,
    previous_tempo: bool,
}
impl State {
    fn accept(&mut self, v: Payload, offset: u64) -> io::Result<Entry> {
        if self.ended {
            return Err(invalid(offset, "data after EndOfClip"));
        }
        let is_dcs = matches!(v, Payload::Ump(PacketValue::DeltaClockstamp(_)));
        if let Payload::Ump(PacketValue::DeltaClockstamp(d)) = &v {
            if !self.tpq && (self.dcs || d.ticks() != 0) {
                return Err(invalid(offset, "first DCS must be zero before DCTPQ"));
            }
            if self.last_dcs {
                return Err(invalid(
                    offset,
                    "DCS needs an intervening event; use Noop for long gaps",
                ));
            }
            self.tick = self
                .tick
                .checked_add(u64::from(d.ticks()))
                .ok_or_else(|| invalid(offset, "clip tick overflow"))?;
            self.dcs = true;
        } else if let Payload::Ump(PacketValue::DeltaClockstampTicksPerQuarter(_)) = &v {
            if self.tpq || !self.last_dcs || self.tick != 0 {
                return Err(invalid(offset, "DCTPQ must follow initial zero DCS"));
            }
            self.tpq = true;
        } else if !self.tpq {
            // Optional profile-tag SysEx packets are retained but never negotiated/executed.
            if !matches!(v, Payload::Ump(PacketValue::SysEx7(_))) || self.dcs {
                return Err(invalid(
                    offset,
                    "expected optional profile packets or DCS/DCTPQ",
                ));
            }
        } else {
            if !self.dcs {
                return Err(invalid(offset, "message lacks DCS"));
            }
            if let Payload::Ump(PacketValue::Stream(s)) = &v {
                match s.status() {
                    32 => {
                        if self.started || !self.last_dcs {
                            return Err(invalid(offset, "StartOfClip must follow DCS once"));
                        }
                        self.started = true;
                    }
                    33 => {
                        if !self.started || !self.last_dcs {
                            return Err(invalid(offset, "EndOfClip must follow DCS in sequence"));
                        }
                        self.ended = true;
                    }
                    _ => {}
                }
            }
            if !self.started {
                let is_tempo = matches!(&v,Payload::Ump(PacketValue::FlexData(f)) if f.status_bank()==0&&f.status()==0);
                let is_sig = matches!(&v,Payload::Ump(PacketValue::FlexData(f)) if f.status_bank()==0&&f.status()==1);
                if is_tempo {
                    if self.tempo || self.header_events != 0 || self.tick != 0 {
                        return Err(invalid(offset, "configuration tempo must be first at zero"));
                    }
                    self.tempo = true;
                }
                if is_sig {
                    if self.signature || !self.previous_tempo || self.tick != 0 {
                        return Err(invalid(
                            offset,
                            "configuration signature must follow tempo at zero",
                        ));
                    }
                    self.signature = true;
                }
                self.previous_tempo = is_tempo;
                self.header_events += 1;
            }
        }
        self.last_dcs = is_dcs;
        Ok(Entry {
            tick: self.dcs.then_some(self.tick),
            in_sequence: self.started,
            message: v,
        })
    }
    fn finish(&self, offset: u64) -> io::Result<()> {
        if !self.ended {
            return Err(invalid(offset, "missing EndOfClip"));
        }
        Ok(())
    }
}
#[doc = clip_doc!(Reader)]
pub struct Reader<R> {
    source: Source<R>,
    state: State,
    preserve_unknown: bool,
    failed: bool,
}
impl<R: Read> Reader<R> {
    #[doc = fields_doc!(Reader.new)]
    pub fn new(inner: R, preserve_unknown: bool) -> io::Result<Self> {
        let mut source = Source::new(inner, 16)?;
        if source.array::<8>()? != *b"SMF2CLIP" {
            return Err(invalid(0, "expected SMF2CLIP"));
        }
        Ok(Self {
            source,
            state: State::default(),
            preserve_unknown,
            failed: false,
        })
    }
    #[doc = clip_doc!(Reader.timed)]
    pub fn timed(
        self,
        stream: String,
        include_configuration: bool,
    ) -> io::Result<TimedMessages<R>> {
        if self.failed || self.source.offset != 8 {
            return Err(invalid(
                self.source.offset,
                "select a reading mode before iteration starts",
            ));
        }
        TimedMessages::new(self, stream, include_configuration)
    }
    fn read_entry(&mut self) -> io::Result<Option<Entry>> {
        let Some(a) = self.source.optional_byte()? else {
            self.state.finish(self.source.offset)?;
            return Ok(None);
        };
        let b = self.source.array::<3>()?;
        let first = u32::from_be_bytes([a, b[0], b[1], b[2]]);
        let mut words = vec![first];
        for _ in 1..ump::word_count(first) {
            words.push(u32::from_be_bytes(self.source.array()?));
        }
        let v = ump::decode(&words, self.preserve_unknown)
            .map_err(|e| invalid(self.source.offset, e))?;
        self.state.accept(v, self.source.offset).map(Some)
    }
}
impl<R: Read> Iterator for Reader<R> {
    type Item = io::Result<Entry>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        match self.read_entry() {
            Ok(v) => v.map(Ok),
            Err(e) => {
                self.failed = true;
                Some(Err(e))
            }
        }
    }
}
#[doc = clip_doc!(Writer)]
pub struct Writer<W> {
    inner: W,
    state: State,
    offset: u64,
    closed: bool,
}
impl<W: Write> Writer<W> {
    #[doc = fields_doc!(Writer.new)]
    pub fn new(mut inner: W) -> io::Result<Self> {
        inner.write_all(b"SMF2CLIP")?;
        Ok(Self {
            inner,
            state: State::default(),
            offset: 8,
            closed: false,
        })
    }
    #[doc = clip_doc!(Writer.write)]
    pub fn write(&mut self, message: &Payload) -> io::Result<()> {
        self.write_packet(message, None)
    }
    pub(crate) fn write_entry(&mut self, entry: &Entry) -> io::Result<()> {
        self.write_packet(entry.message(), Some((entry.tick(), entry.in_sequence())))
    }
    fn write_packet(
        &mut self,
        message: &Payload,
        supplied_time: Option<(Option<u64>, bool)>,
    ) -> io::Result<()> {
        if self.closed {
            return Err(invalid(self.offset, "writer closed or failed"));
        }
        let result = (|| {
            validate_packet(message, self.offset)?;
            let mut state = self.state.clone();
            let entry = state.accept(message.clone(), self.offset)?;
            if supplied_time.is_some_and(|time| time != (entry.tick(), entry.in_sequence())) {
                return Err(invalid(
                    self.offset,
                    "clip entry timing differs from its packet sequence",
                ));
            }
            let bytes = ump::words_to_bytes(&message.encode_words()?, false);
            self.inner.write_all(&bytes)?;
            self.offset += bytes.len() as u64;
            self.state = state;
            Ok(())
        })();
        if result.is_err() {
            self.closed = true;
        }
        result
    }
    #[doc = clip_doc!(Writer.finish)]
    pub fn finish(&mut self) -> io::Result<()> {
        if self.closed {
            return Err(invalid(self.offset, "writer closed or failed"));
        }
        self.state.finish(self.offset)?;
        self.closed = true;
        self.inner.flush()
    }
}

fn validate_packet(message: &Payload, offset: u64) -> io::Result<()> {
    if matches!(
        message,
        Payload::Command(_) | Payload::Message(crate::messages::AnyMessage::SysEx(_))
    ) {
        return Err(invalid(
            offset,
            "expand commands and packetize complete SysEx explicitly for clip storage",
        ));
    }
    Ok(())
}

impl Reader<std::io::BufReader<std::fs::File>> {
    #[doc = fields_doc!(open)]
    pub fn open(path: impl AsRef<std::path::Path>) -> io::Result<Self> {
        Self::new(std::io::BufReader::new(std::fs::File::open(path)?), false)
    }
}
