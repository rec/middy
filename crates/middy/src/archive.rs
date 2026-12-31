use crate::events::{Clock, Payload, SourceSpan, Timestamp};
use crate::files::{invalid, Source};
use crate::messages::Message;
use crate::messages::{self as m, PrimitiveMessage};
#[doc(hidden)]
pub use crate::recording::RecordingSources;
pub use crate::recording::{Recorder, RecordingReport};
use crate::ump::{self, UmpValue};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
#[doc = archive_doc!(MAGIC)]
pub const MAGIC: &[u8; 12] = b"MIDDY\0\r\n\0\x02\0\0";
#[doc = archive_doc!(DEFAULT_DESCRIPTOR_LIMIT)]
pub const DEFAULT_DESCRIPTOR_LIMIT: usize = 4_096;

/// Per-record payload bytes and total clock and stream declarations per archive.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    #[doc = fields_doc!(payload_limit)]
    pub payload_limit: usize,
    #[doc = fields_doc!(descriptor_limit)]
    pub descriptor_limit: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self::from(crate::files::DEFAULT_PAYLOAD_LIMIT)
    }
}

impl From<usize> for Limits {
    fn from(payload_limit: usize) -> Self {
        Self {
            payload_limit,
            descriptor_limit: DEFAULT_DESCRIPTOR_LIMIT,
        }
    }
}

impl Limits {
    #[doc = archive_doc!(Limits.trailer_reason_limit)]
    pub fn trailer_reason_limit(self) -> io::Result<usize> {
        // The trailer contains a kind, record count, completion flag and string length.
        const TRAILER_BYTES: usize = 2 + 8 + 1 + 4;
        self.validate()?
            .payload_limit
            .min(u32::MAX as usize)
            .checked_sub(TRAILER_BYTES)
            .ok_or_else(|| invalid(0, "archive payload limit must fit a 15-byte trailer"))
    }

    pub(crate) fn validate(self) -> io::Result<Self> {
        if self.payload_limit == 0 {
            return Err(invalid(0, "payload limit must be positive"));
        }
        if self.descriptor_limit == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "descriptor limit must be positive",
            ));
        }
        Ok(self)
    }
}
#[derive(Clone, Debug)]
#[doc = archive_doc!(Record)]
pub enum Record {
    #[doc = archive_doc!(Clock)]
    Clock(Clock),
    #[doc = archive_doc!(Stream)]
    Stream {
        #[doc = archive_doc!(id)]
        id: String,
        #[doc = archive_doc!(label)]
        label: String,
        #[doc = archive_doc!(clock_identity)]
        clock_identity: Option<String>,
    },
    #[doc = archive_doc!(Event)]
    Event(Box<Payload>),
    #[doc = archive_doc!(Gap)]
    Gap {
        #[doc = fields_doc!(stream)]
        stream: String,
        #[doc = fields_doc!(lost)]
        lost: u64,
        #[doc = fields_doc!(reason)]
        reason: String,
    },
    #[doc = archive_doc!(Metadata)]
    Metadata {
        #[doc = archive_doc!(key)]
        key: String,
        #[doc = fields_doc!(data)]
        data: Vec<u8>,
        #[doc = fields_doc!(stream)]
        stream: Option<String>,
        #[doc = fields_doc!(timestamp)]
        timestamp: Option<Timestamp>,
    },
    #[doc = archive_doc!(Discontinuity)]
    Discontinuity {
        #[doc = fields_doc!(stream)]
        stream: String,
        #[doc = fields_doc!(reason)]
        reason: String,
    },
    #[doc = archive_doc!(Opaque)]
    Opaque {
        #[doc = archive_doc!(kind)]
        kind: u16,
        #[doc = fields_doc!(data)]
        data: Vec<u8>,
    },
}
// Records compare occurrences, unlike musical message values.
impl PartialEq for Record {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Clock(a), Self::Clock(b)) => a == b,
            (
                Self::Stream {
                    id: a,
                    label: b,
                    clock_identity: c,
                },
                Self::Stream {
                    id: x,
                    label: y,
                    clock_identity: z,
                },
            ) => (a, b, c) == (x, y, z),
            (Self::Event(a), Self::Event(b)) => a == b && a.metadata() == b.metadata(),
            (
                Self::Gap {
                    stream: a,
                    lost: b,
                    reason: c,
                },
                Self::Gap {
                    stream: x,
                    lost: y,
                    reason: z,
                },
            ) => (a, b, c) == (x, y, z),
            (
                Self::Metadata {
                    key: a,
                    data: b,
                    stream: c,
                    timestamp: d,
                },
                Self::Metadata {
                    key: w,
                    data: x,
                    stream: y,
                    timestamp: z,
                },
            ) => (a, b, c, d) == (w, x, y, z),
            (
                Self::Discontinuity {
                    stream: a,
                    reason: b,
                },
                Self::Discontinuity {
                    stream: x,
                    reason: y,
                },
            ) => (a, b) == (x, y),
            (Self::Opaque { kind: a, data: b }, Self::Opaque { kind: x, data: y }) => {
                (a, b) == (x, y)
            }
            _ => false,
        }
    }
}
impl Eq for Record {}
impl std::hash::Hash for Record {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Self::Clock(c) => c.hash(state),
            Self::Stream {
                id,
                label,
                clock_identity,
            } => (id, label, clock_identity).hash(state),
            Self::Event(m) => (m, m.metadata()).hash(state),
            Self::Gap {
                stream,
                lost,
                reason,
            } => (stream, lost, reason).hash(state),
            Self::Metadata {
                key,
                data,
                stream,
                timestamp,
            } => (key, data, stream, timestamp).hash(state),
            Self::Discontinuity { stream, reason } => (stream, reason).hash(state),
            Self::Opaque { kind, data } => (kind, data).hash(state),
        }
    }
}
#[derive(Default)]
struct Registry {
    ports: BTreeMap<String, std::sync::Arc<crate::events::PortInfo>>,
    clocks: BTreeMap<String, Clock>,
    streams: BTreeMap<std::sync::Arc<str>, (String, Option<String>)>,
    bytes: usize,
    records: u64,
    descriptor_limit: usize,
}
impl Registry {
    fn reserve_descriptor(&mut self, bytes: usize) -> io::Result<()> {
        if self.clocks.len() + self.streams.len() >= self.descriptor_limit {
            return Err(invalid(
                0,
                format_args!("descriptor count limit ({})", self.descriptor_limit),
            ));
        }
        if bytes > 8_388_608usize.saturating_sub(self.bytes) {
            return Err(invalid(0, "descriptor byte limit"));
        }
        self.bytes += bytes;
        Ok(())
    }

    fn check_event_header(
        &self,
        stream: &str,
        timestamp: Option<&Timestamp>,
        span: Option<&SourceSpan>,
    ) -> io::Result<()> {
        if !self.streams.contains_key(stream) {
            return Err(invalid(0, "event stream is undeclared"));
        }
        if let Some(s) = span {
            s.validate(timestamp)?;
        }
        for t in timestamp.into_iter().chain(
            span.into_iter()
                .flat_map(|s| s.first_timestamp.iter().chain(s.last_timestamp.iter())),
        ) {
            if t.clock.mode() == Some(crate::transport::TimestampMode::Off) {
                return Err(invalid(0, "disabled clock cannot have a timestamp"));
            }
            if self
                .streams
                .get(stream)
                .and_then(|s| s.1.as_ref())
                .is_some_and(|id| id != t.clock.identity())
            {
                return Err(invalid(0, "event clock differs from its stream descriptor"));
            }
            if self.clocks.get(t.clock.identity()) != Some(&t.clock) {
                return Err(invalid(0, "timestamp clock is undeclared or inconsistent"));
            }
        }
        Ok(())
    }

    fn check(&mut self, r: &Record) -> io::Result<()> {
        match r {
            Record::Clock(c) => {
                if self.clocks.contains_key(c.identity()) {
                    return Err(invalid(0, "duplicate clock descriptor"));
                }
                self.reserve_descriptor(c.identity().len() + c.origin().len())?;
                self.clocks.insert(c.identity().into(), c.clone());
            }
            Record::Stream {
                id,
                label,
                clock_identity,
            } => {
                if id.is_empty() || self.streams.contains_key(id.as_str()) {
                    return Err(invalid(0, "invalid/duplicate stream descriptor"));
                }
                if clock_identity
                    .as_ref()
                    .is_some_and(|id| !self.clocks.contains_key(id))
                {
                    return Err(invalid(0, "stream clock is undeclared"));
                }
                let n = id.len() + label.len() + clock_identity.as_ref().map_or(0, |id| id.len());
                self.reserve_descriptor(n)?;
                self.streams
                    .insert(id.as_str().into(), (label.clone(), clock_identity.clone()));
            }
            Record::Event(e) => {
                self.check_event_header(e.stream().unwrap_or_default(), e.timestamp(), e.span())?;
            }
            Record::Metadata {
                stream,
                timestamp,
                key,
                data,
            } => {
                if stream
                    .as_ref()
                    .is_some_and(|s| !self.streams.contains_key(s.as_str()))
                {
                    return Err(invalid(0, "metadata stream is undeclared"));
                }
                if key == "middy.port" {
                    let stream = stream
                        .as_ref()
                        .ok_or_else(|| invalid(0, "port metadata requires a stream"))?;
                    let port = decode_port(data)?;
                    if self.ports.get(stream).is_some_and(|p| p.as_ref() != &port) {
                        return Err(invalid(0, "port identity changed within a stream"));
                    }
                    if !self.ports.contains_key(stream) {
                        let n = port.identity.len() + port.name.len();
                        if n > 8_388_608usize.saturating_sub(self.bytes) {
                            return Err(invalid(0, "descriptor byte limit"));
                        }
                        self.bytes += n;
                    }
                    self.ports.insert(stream.clone(), port.into());
                }
                if let Some(t) = timestamp {
                    if t.clock.mode() == Some(crate::transport::TimestampMode::Off)
                        || self.clocks.get(t.clock.identity()) != Some(&t.clock)
                    {
                        return Err(invalid(
                            0,
                            "metadata timestamp clock is disabled, undeclared or inconsistent",
                        ));
                    }
                    if stream
                        .as_ref()
                        .and_then(|s| self.streams.get(s.as_str()))
                        .and_then(|s| s.1.as_ref())
                        .is_some_and(|id| id != t.clock.identity())
                    {
                        return Err(invalid(0, "metadata clock differs from its stream"));
                    }
                }
            }
            Record::Gap { stream, .. } | Record::Discontinuity { stream, .. }
                if !self.streams.contains_key(stream.as_str()) =>
            {
                return Err(invalid(0, "diagnostic stream is undeclared"));
            }
            _ => {}
        }
        self.records = self
            .records
            .checked_add(1)
            .ok_or_else(|| invalid(0, "record count overflow"))?;
        Ok(())
    }
}
#[doc = archive_doc!(crc32)]
pub fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < table.len() {
            let mut crc = i as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = (crc >> 1) ^ if crc & 1 != 0 { 0xedb88320 } else { 0 };
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    let mut crc = !0u32;
    for &b in bytes {
        crc = (crc >> 8) ^ TABLE[usize::from(crc as u8 ^ b)];
    }
    !crc
}
fn string(out: &mut Vec<u8>, s: &str) -> io::Result<()> {
    blob(out, s.as_bytes())
}
fn blob(out: &mut Vec<u8>, b: &[u8]) -> io::Result<()> {
    out.extend(
        u32::try_from(b.len())
            .map_err(|_| invalid(0, "field too long"))?
            .to_be_bytes(),
    );
    out.extend(b);
    Ok(())
}
fn timestamp(out: &mut Vec<u8>, t: Option<&Timestamp>) -> io::Result<()> {
    out.push(u8::from(t.is_some()));
    if let Some(t) = t {
        out.extend(t.ticks.to_be_bytes());
        string(out, t.clock.identity())?;
    }
    Ok(())
}
/// Port descriptions use an ordinary metadata record; the archive framing is unchanged.
pub fn port_record(stream: &str, port: &crate::events::PortInfo) -> io::Result<Record> {
    let mut data = vec![1];
    string(&mut data, &port.identity)?;
    string(&mut data, &port.name)?;
    data.extend((port.backend as u64).to_be_bytes());
    data.extend(port.backend_id.to_be_bytes());
    Ok(Record::Metadata {
        stream: Some(stream.into()),
        timestamp: None,
        key: "middy.port".into(),
        data,
    })
}
fn decode_port(data: &[u8]) -> io::Result<crate::events::PortInfo> {
    let mut fields = Fields::new(data);
    if fields.byte()? != 1 {
        return Err(invalid(0, "unsupported port metadata version"));
    }
    let identity = fields.string()?;
    if identity.is_empty() {
        return Err(invalid(0, "empty port identity"));
    }
    let name = fields.string()?;
    use crate::transport::Backend;
    let backend = i32::try_from(fields.u64()?)
        .ok()
        .and_then(Backend::from_id)
        .ok_or_else(|| invalid(0, "invalid port backend"))?;
    let backend_id = fields.u64()?;
    fields.finish()?;
    Ok(crate::events::PortInfo {
        identity,
        name,
        backend,
        backend_id,
    })
}
fn command_fields<T>(c: &m::AnyCommand, fields: impl FnOnce(u16, &[i64]) -> T) -> io::Result<T> {
    use m::AnyCommand::*;
    let channel =
        |channel: Option<u8>| channel.ok_or_else(|| invalid(0, "message channel is unassigned"));
    Ok(match c {
        ControlChange(v) if v.resolution() == 14 => fields(
            1,
            &[
                channel(v.channel())?.into(),
                v.controller().into(),
                v.value().into(),
            ],
        ),
        ControlChange(_) => {
            return Err(invalid(0, "controller command requires 14-bit resolution"))
        }
        ParameterSet(v) => fields(
            match v.family() {
                crate::controls::ParameterFamily::Rpn => 2,
                crate::controls::ParameterFamily::Nrpn => 3,
            },
            &[
                channel(v.channel())?.into(),
                v.parameter().into(),
                v.value().into(),
                v.resolution().into(),
            ],
        ),
        ParameterStep(v) => fields(
            match (v.family(), v.direction()) {
                (
                    crate::controls::ParameterFamily::Rpn,
                    crate::controls::StepDirection::Increment,
                ) => 4,
                (
                    crate::controls::ParameterFamily::Rpn,
                    crate::controls::StepDirection::Decrement,
                ) => 5,
                (
                    crate::controls::ParameterFamily::Nrpn,
                    crate::controls::StepDirection::Increment,
                ) => 6,
                (
                    crate::controls::ParameterFamily::Nrpn,
                    crate::controls::StepDirection::Decrement,
                ) => 7,
            },
            &[channel(v.channel())?.into(), v.parameter().into()],
        ),
        ProgramChange(v) => fields(
            8,
            &[
                channel(v.channel())?.into(),
                v.bank_msb()
                    .ok_or_else(|| invalid(0, "banked program command requires a bank"))?
                    .into(),
                v.bank_lsb()
                    .ok_or_else(|| invalid(0, "banked program command requires a bank"))?
                    .into(),
                v.program().into(),
            ],
        ),
        ZoneConfiguration(v) => fields(9, &[v.manager_channel().into(), v.members().into()]),
    })
}
#[doc = archive_doc!(encode)]
pub fn encode(r: &Record) -> io::Result<Vec<u8>> {
    let mut body = Vec::with_capacity(payload_size(r)?);
    encode_into(r, &mut body)?;
    Ok(body)
}

fn encode_into(r: &Record, out: &mut Vec<u8>) -> io::Result<()> {
    let start = out.len();
    out.extend([0, 0]);
    let kind: u16 = match r {
        Record::Clock(c) => {
            string(out, c.identity())?;
            out.extend(c.tick_numerator().to_be_bytes());
            out.extend(c.tick_denominator().to_be_bytes());
            string(out, c.origin())?;
            out.push(u8::from(c.resolution_ticks().is_some()));
            if let Some(n) = c.resolution_ticks() {
                out.extend(n.to_be_bytes());
            }
            out.push(u8::from(c.backend_id().is_some()));
            if let Some(b) = c.backend_id() {
                out.extend(b.to_be_bytes());
            }
            out.push(match c.mode() {
                None => 0,
                Some(crate::transport::TimestampMode::Off) => 1,
                Some(crate::transport::TimestampMode::Absolute) => 2,
            });
            1
        }
        Record::Stream {
            id,
            label,
            clock_identity,
        } => {
            string(out, id)?;
            string(out, label)?;
            out.push(u8::from(clock_identity.is_some()));
            if let Some(id) = clock_identity {
                string(out, id)?;
            }
            2
        }
        Record::Event(e) => {
            e.validate()?;
            if e.stream().is_none() {
                return Err(invalid(0, "empty stream identity"));
            }
            string(out, e.stream().unwrap_or_default())?;
            timestamp(out, e.timestamp())?;
            out.push(u8::from(e.span().is_some()));
            if let Some(s) = &e.span() {
                out.extend(s.first_packet.to_be_bytes());
                out.extend(s.last_packet.to_be_bytes());
                timestamp(out, s.first_timestamp.as_ref())?;
                timestamp(out, s.last_timestamp.as_ref())?;
            }
            match e.as_ref() {
                Payload::Message(v) if v.version() == 1 => {
                    out.push(1);
                    out.push(v.group().unwrap_or(0));
                    match v {
                        m::AnyMessage::SysEx(dump) => dump.append_midi1(out),
                        _ if v.group().is_none() => out.extend(v.encode()?),
                        _ => out.extend(v.clone().without_group()?.encode()?),
                    }
                }
                Payload::Message(v) => {
                    out.push(4);
                    out.extend(v.encode_words()?.into_iter().flat_map(u32::to_be_bytes));
                }
                Payload::Ump(ump::PacketValue::Opaque(v)) => {
                    out.push(5);
                    out.extend(v.words().iter().flat_map(|w| w.to_be_bytes()));
                }
                Payload::Ump(v) => {
                    out.push(2);
                    out.extend(v.encode_words()?.into_iter().flat_map(u32::to_be_bytes));
                }
                Payload::Command(v) => {
                    out.push(3);
                    out.push(v.group().unwrap_or(0));
                    command_fields(v, |id, fields| {
                        out.extend(id.to_be_bytes());
                        for n in fields {
                            out.extend(n.to_be_bytes());
                        }
                    })?;
                }
            }
            3
        }
        Record::Gap {
            stream,
            lost,
            reason,
        } => {
            string(out, stream)?;
            out.extend(lost.to_be_bytes());
            string(out, reason)?;
            4
        }
        Record::Metadata {
            key,
            data,
            stream,
            timestamp: time,
        } => {
            out.push(u8::from(stream.is_some()));
            if let Some(stream) = stream {
                string(out, stream)?;
            }
            timestamp(out, time.as_ref())?;
            string(out, key)?;
            blob(out, data)?;
            5
        }
        Record::Discontinuity { stream, reason } => {
            string(out, stream)?;
            string(out, reason)?;
            6
        }
        Record::Opaque { kind, data } => {
            if matches!(kind, 0..=2 | 4..=6 | 65535) {
                return Err(invalid(0, "opaque kind is reserved"));
            }
            out.extend(data);
            *kind
        }
    };
    out[start..start + 2].copy_from_slice(&kind.to_be_bytes());
    Ok(())
}
struct Fields<'a> {
    source: Source<&'a [u8]>,
}
impl<'a> Fields<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self {
            source: Source::new(b, b.len().max(1)).expect("positive"),
        }
    }
    fn byte(&mut self) -> io::Result<u8> {
        self.source.byte()
    }
    fn flag(&mut self) -> io::Result<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid(self.source.offset, "invalid flag")),
        }
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_be_bytes(self.source.array()?))
    }
    fn i64(&mut self) -> io::Result<i64> {
        Ok(i64::from_be_bytes(self.source.array()?))
    }
    fn blob(&mut self) -> io::Result<&'a [u8]> {
        let n = u32::from_be_bytes(self.source.array()?) as usize;
        let (data, rest) = self
            .source
            .inner
            .split_at_checked(n)
            .ok_or_else(|| invalid(self.source.offset, "field length exceeds record"))?;
        self.source.inner = rest;
        self.source.offset += n as u64;
        Ok(data)
    }
    fn text(&mut self) -> io::Result<&'a str> {
        std::str::from_utf8(self.blob()?)
            .map_err(|_| invalid(self.source.offset, "invalid UTF-8 field"))
    }
    fn string(&mut self) -> io::Result<String> {
        self.text().map(str::to_owned)
    }
    fn rest(&mut self) -> &'a [u8] {
        self.source.offset += self.source.inner.len() as u64;
        std::mem::take(&mut self.source.inner)
    }
    fn timestamp(&mut self, clocks: &BTreeMap<String, Clock>) -> io::Result<Option<Timestamp>> {
        if !self.flag()? {
            return Ok(None);
        }
        let ticks = self.i64()?;
        let id = self.text()?;
        let clock = clocks
            .get(id)
            .ok_or_else(|| invalid(self.source.offset, "unknown timestamp clock"))?
            .clone();
        Ok(Some(Timestamp { ticks, clock }))
    }
    fn finish(&self) -> io::Result<()> {
        if !self.source.inner.is_empty() {
            return Err(invalid(self.source.offset, "extra record bytes"));
        }
        Ok(())
    }
}
fn decode(body: &[u8], registry: &Registry, preserve: bool) -> io::Result<Record> {
    let mut f = Fields::new(body);
    let kind = u16::from_be_bytes(f.source.array()?);
    let r = match kind {
        0 => return Err(invalid(0, "reserved record kind")),
        1 => {
            let id = f.string()?;
            let n = f.u64()?;
            let d = f.u64()?;
            let origin = f.string()?;
            let resolution = if f.flag()? { Some(f.u64()?) } else { None };
            let backend = if f.flag()? {
                Some(i32::from_be_bytes(f.source.array()?))
            } else {
                None
            };
            let mode = match f.byte()? {
                0 => None,
                1 => Some(crate::transport::TimestampMode::Off),
                2 => Some(crate::transport::TimestampMode::Absolute),
                _ => return Err(invalid(0, "unknown timestamp mode")),
            };
            let mut c = Clock::new(id, n, d, origin, resolution)?;
            if backend.is_some() != mode.is_some() {
                return Err(invalid(0, "partial transport clock descriptor"));
            }
            if let (Some(b), Some(m)) = (backend, mode) {
                c = c.with_backend_id(b, m);
            }
            Record::Clock(c)
        }
        2 => {
            let id = f.string()?;
            let label = f.string()?;
            let clock_identity = if f.flag()? { Some(f.string()?) } else { None };
            Record::Stream {
                id,
                label,
                clock_identity,
            }
        }
        3 => {
            let stream = f.text()?;
            let timestamp = f.timestamp(&registry.clocks)?;
            let span = if f.flag()? {
                Some(SourceSpan {
                    first_packet: f.u64()?,
                    last_packet: f.u64()?,
                    first_timestamp: f.timestamp(&registry.clocks)?,
                    last_timestamp: f.timestamp(&registry.clocks)?,
                })
            } else {
                None
            };
            let tag = f.byte()?;
            let data = f.rest();
            let preserve_event = || {
                registry.check_event_header(stream, timestamp.as_ref(), span.as_ref())?;
                Ok(Record::Opaque {
                    kind: 3,
                    data: body[2..].to_vec(),
                })
            };
            let message = match tag {
                1 => {
                    let (&group, data) = data
                        .split_first()
                        .ok_or_else(|| invalid(0, "missing message group"))?;
                    if group > 16 {
                        return Err(invalid(0, "invalid message group"));
                    }
                    let v = decode_midi1(data)?;
                    if group == 0 {
                        v.into()
                    } else {
                        v.with_group(group.into())?.into()
                    }
                }
                2 | 4 => {
                    let value = ump::decode(
                        &ump::bytes_to_words(data, false).map_err(|e| invalid(0, e))?,
                        preserve,
                    )
                    .map_err(|e| invalid(0, e))?;
                    if !matches!((&value, tag), (Payload::Ump(_), 2))
                        && !matches!((&value,tag), (Payload::Message(v),4) if v.version() == 2)
                    {
                        return Err(invalid(
                            0,
                            "message representation does not match its category",
                        ));
                    }
                    value
                }
                5 => Payload::Ump(ump::PacketValue::Opaque(
                    ump::OpaquePacket::new(
                        ump::bytes_to_words(data, false).map_err(|e| invalid(0, e))?,
                    )
                    .map_err(|e| invalid(0, e))?,
                )),
                3 => match data
                    .split_first()
                    .ok_or_else(|| invalid(0, "missing command group"))
                {
                    Ok((&group, _)) if group > 16 => {
                        return Err(invalid(0, "invalid command group"))
                    }
                    Ok((&group, data)) => match decode_command(data) {
                        Ok(v) => Payload::Command(if group == 0 {
                            v
                        } else {
                            v.with_group(group.into())?
                        }),
                        Err(e) if preserve && e.kind() == io::ErrorKind::Unsupported => {
                            return preserve_event();
                        }
                        Err(e) => return Err(e),
                    },
                    Err(e) => return Err(e),
                },
                _ => {
                    if preserve {
                        return preserve_event();
                    }
                    return Err(invalid(0, "unknown message representation"));
                }
            };
            Record::Event(Box::new(
                (message).with_metadata(crate::messages::Metadata {
                    port: registry.ports.get(stream).cloned(),
                    stream: Some(
                        registry
                            .streams
                            .get_key_value(stream)
                            .ok_or_else(|| invalid(0, "event stream is undeclared"))?
                            .0
                            .clone(),
                    ),
                    timestamp,
                    span,
                })?,
            ))
        }
        4 => Record::Gap {
            stream: f.string()?,
            lost: f.u64()?,
            reason: f.string()?,
        },
        5 => {
            let stream = if f.flag()? { Some(f.string()?) } else { None };
            let timestamp = f.timestamp(&registry.clocks)?;
            Record::Metadata {
                stream,
                timestamp,
                key: f.string()?,
                data: f.blob()?.to_vec(),
            }
        }
        6 => Record::Discontinuity {
            stream: f.string()?,
            reason: f.string()?,
        },
        _ => {
            if !preserve {
                return Err(invalid(0, "unknown record kind"));
            }
            Record::Opaque {
                kind,
                data: f.rest().to_vec(),
            }
        }
    };
    f.finish()?;
    Ok(r)
}
fn decode_midi1(data: &[u8]) -> io::Result<m::AnyMessage> {
    let invalid_count = || invalid(0, "expected exactly one complete MIDI 1 message");
    if let [0xf0, payload @ .., 0xf7] = data {
        return m::SysEx::from_slice(payload)
            .map(m::AnyMessage::SysEx)
            .map_err(|_| invalid_count());
    }
    // Only SysEx can exceed three bytes. Reject other long input before
    // building a decoder result for every byte in a malformed record.
    if data.len() > 3 {
        return Err(invalid_count());
    }
    let mut decoder = crate::midi1::Decoder::default();
    let mut items = decoder.feed(data);
    if !decoder.finish().is_empty() || items.len() != 1 {
        return Err(invalid_count());
    }
    match items.pop() {
        Some(crate::midi1::DecodeItem::Message(v)) => Ok(v),
        _ => Err(invalid(0, "invalid MIDI 1 payload")),
    }
}

fn decode_command(b: &[u8]) -> io::Result<m::AnyCommand> {
    let mut f = Fields::new(b);
    let id = u16::from_be_bytes(f.source.array()?);
    use m::AnyCommand::*;
    let r = match id {
        1 => {
            let channel = f.i64()?;
            let controller = f.i64()?;
            let value = f.i64()?;
            ControlChange(
                m::ControlChange::new_with(controller, value, 14)
                    .and_then(|m| m.with_channel(channel))
                    .map_err(|e| invalid(0, e))?,
            )
        }
        2 | 3 => {
            let channel = f.i64()?;
            let parameter = f.i64()?;
            let value = f.i64()?;
            let resolution = f.i64()?;
            ParameterSet(
                m::ParameterSet::new(0, value)
                    .and_then(|m| {
                        m.with_family(if id == 2 {
                            crate::controls::ParameterFamily::Rpn
                        } else {
                            crate::controls::ParameterFamily::Nrpn
                        })
                    })
                    .and_then(|m| m.with_parameter(parameter))
                    .and_then(|m| m.with_resolution(resolution))
                    .and_then(|m| m.with_channel(channel))
                    .map_err(|e| invalid(0, e))?,
            )
        }
        4..=7 => {
            let channel = f.i64()?;
            let parameter = f.i64()?;
            use crate::controls::{ParameterFamily, StepDirection};
            ParameterStep(
                m::ParameterStep::new(0)
                    .and_then(|m| {
                        m.with_family(if id < 6 {
                            ParameterFamily::Rpn
                        } else {
                            ParameterFamily::Nrpn
                        })
                    })
                    .and_then(|m| m.with_parameter(parameter))
                    .map(|m| {
                        m.with_direction(if id % 2 == 0 {
                            StepDirection::Increment
                        } else {
                            StepDirection::Decrement
                        })
                    })
                    .and_then(|m| m.with_channel(channel))
                    .map_err(|e| invalid(0, e))?,
            )
        }
        8 => {
            let channel = f.i64()?;
            let bank_msb = f.i64()?;
            let bank_lsb = f.i64()?;
            let program = f.i64()?;
            ProgramChange(
                m::ProgramChange::new(program)
                    .and_then(|m| m.with_bank(bank_msb, bank_lsb))
                    .and_then(|m| m.with_channel(channel))
                    .map_err(|e| invalid(0, e))?,
            )
        }
        9 => ZoneConfiguration(
            crate::mpe::ZoneConfiguration::new(f.i64()?, f.i64()?).map_err(|e| invalid(0, e))?,
        ),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unknown command ID",
            ))
        }
    };
    f.finish()?;
    Ok(r)
}
#[doc = archive_doc!(payload_size)]
pub fn payload_size(r: &Record) -> io::Result<usize> {
    fn timestamp_size(t: Option<&Timestamp>) -> usize {
        t.map_or(1, |t| 13 + t.clock.identity().len())
    }
    let n = match r {
        Record::Clock(c) => {
            2 + 4
                + c.identity().len()
                + 16
                + 4
                + c.origin().len()
                + 1
                + if c.resolution_ticks().is_some() { 8 } else { 0 }
                + 1
                + if c.backend_id().is_some() { 4 } else { 0 }
                + 1
        }
        Record::Stream {
            id,
            label,
            clock_identity,
        } => 11 + id.len() + label.len() + clock_identity.as_ref().map_or(0, |id| 4 + id.len()),
        Record::Event(e) => {
            let p = match e.as_ref() {
                Payload::Message(v) if v.version() == 1 => v.midi1_len() + 1,
                Payload::Message(v) => v.encoded_len(),
                Payload::Ump(v) => v.encoded_len() * 4,
                Payload::Command(v) => {
                    1 + command_fields(v, |id, fields| {
                        std::mem::size_of_val(&id) + std::mem::size_of_val(fields)
                    })?
                }
            };
            7 + e.stream().unwrap_or_default().len()
                + timestamp_size(e.timestamp())
                + 1
                + e.span().map_or(0, |s| {
                    16 + timestamp_size(s.first_timestamp.as_ref())
                        + timestamp_size(s.last_timestamp.as_ref())
                })
                + p
        }
        Record::Gap { stream, reason, .. } => 18 + stream.len() + reason.len(),
        Record::Discontinuity { stream, reason } => discontinuity_payload_size(stream, reason),
        Record::Metadata {
            key,
            data,
            stream,
            timestamp,
        } => {
            11 + key.len()
                + data.len()
                + stream.as_ref().map_or(0, |s| 4 + s.len())
                + timestamp_size(timestamp.as_ref())
        }
        Record::Opaque { data, .. } => 2 + data.len(),
    };
    Ok(n)
}

pub(crate) fn discontinuity_payload_size(stream: &str, reason: &str) -> usize {
    10 + stream.len() + reason.len()
}

#[doc = archive_doc!(Writer)]
pub struct Writer<W> {
    inner: W,
    buffer: Vec<u8>,
    registry: Registry,
    limit: usize,
    offset: u64,
    records_written: u64,
    state: WriterState,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum WriterState {
    Open,
    RejectedRecord,
    Closed,
}
impl Writer<io::Sink> {
    pub(crate) fn validator(payload_limit: usize) -> io::Result<Self> {
        Self::start(io::sink(), Limits::from(payload_limit).validate()?)
    }
}
impl<W: Write> Writer<W> {
    #[doc = fields_doc!(Writer.new)]
    pub fn new(inner: W, limits: impl Into<Limits>) -> io::Result<Self> {
        let limits = limits.into();
        limits.trailer_reason_limit()?;
        Self::start(inner, limits)
    }

    fn start(mut inner: W, limits: Limits) -> io::Result<Self> {
        inner.write_all(MAGIC)?;
        Ok(Self {
            inner,
            registry: Registry {
                descriptor_limit: limits.descriptor_limit,
                ..Registry::default()
            },
            limit: limits.payload_limit,
            offset: 12,
            records_written: 0,
            buffer: Vec::new(),
            state: WriterState::Open,
        })
    }
    pub(crate) fn records_written(&self) -> u64 {
        self.records_written
    }

    fn frame(&mut self) -> io::Result<()> {
        let body = &self.buffer[4..];
        if body.len() > self.limit {
            return Err(invalid(self.offset, "record payload limit"));
        }
        let length =
            u32::try_from(body.len()).map_err(|_| invalid(self.offset, "record too long"))?;
        let checksum = crc32(body);
        self.buffer[..4].copy_from_slice(&length.to_be_bytes());
        self.buffer.extend(checksum.to_be_bytes());
        self.inner.write_all(&self.buffer)?;
        self.offset += self.buffer.len() as u64;
        // Reuse storage for ordinary events without pinning a large instrument dump.
        if self.buffer.capacity() > 8192 {
            self.buffer = Vec::new();
        }
        Ok(())
    }
    #[doc = archive_doc!(Writer.write)]
    pub fn write(&mut self, r: &Record) -> io::Result<()> {
        if self.state != WriterState::Open {
            return Err(invalid(self.offset, "writer closed or failed"));
        }
        if let Record::Event(message) = r {
            if let (Some(stream), Some(port)) = (message.stream(), message.port()) {
                if self.registry.ports.get(stream).map(AsRef::as_ref) != Some(port) {
                    self.write(&port_record(stream, port)?)?;
                }
            }
        }
        self.state = WriterState::RejectedRecord;
        (|| {
            let size = payload_size(r)?;
            if size > self.limit {
                return Err(invalid(self.offset, "record payload limit"));
            }
            self.buffer.clear();
            self.buffer.reserve(size + 8);
            self.buffer.extend([0; 4]);
            encode_into(r, &mut self.buffer)?;
            debug_assert_eq!(self.buffer.len(), size + 4);
            if matches!(r, Record::Opaque { kind: 3, .. })
                && !matches!(
                    decode(&self.buffer[4..], &self.registry, true)?,
                    Record::Opaque { .. }
                )
            {
                return Err(invalid(
                    self.offset,
                    "known event cannot be written as opaque",
                ));
            }
            self.registry.check(r)?;
            self.state = WriterState::Closed;
            self.frame()?;
            self.records_written = self.registry.records;
            self.state = WriterState::Open;
            Ok(())
        })()
        .map_err(|e| {
            crate::files::at_location(
                format!("record {}, byte {}", self.registry.records, self.offset),
                e,
            )
        })
    }
    #[doc = archive_doc!(Writer.finish)]
    pub fn finish(&mut self, complete: bool, reason: &str) -> io::Result<()> {
        if self.state == WriterState::Closed
            || (complete && self.state == WriterState::RejectedRecord)
        {
            return Err(invalid(self.offset, "writer closed or failed"));
        }
        self.state = WriterState::Closed;
        if reason.len() > Limits::from(self.limit).trailer_reason_limit()? {
            return Err(invalid(self.offset, "trailer exceeds record payload limit"));
        }
        let body = &mut self.buffer;
        body.clear();
        body.extend([0; 4]);
        body.extend(65535u16.to_be_bytes());
        body.extend(self.records_written.to_be_bytes());
        body.push(u8::from(complete));
        string(body, reason)?;
        self.frame()?;
        self.inner.flush()
    }
}
#[doc = archive_doc!(Reader)]
pub struct Reader<R> {
    source: Source<R>,
    registry: Registry,
    preserve: bool,
    stopped: bool,
    #[doc = archive_doc!(Reader.complete)]
    pub complete: bool,
    #[doc = archive_doc!(Reader.failure)]
    pub failure: Option<String>,
}
impl Reader<std::io::BufReader<std::fs::File>> {
    /// Open an archive reader with the default 1 MiB record payload limit.
    /// Dropping the reader closes the file. Use `new` for custom limits/streams.
    pub fn open(path: impl AsRef<std::path::Path>) -> io::Result<Self> {
        Self::new(
            std::io::BufReader::new(std::fs::File::open(path)?),
            1_048_576,
            false,
        )
    }
}
impl<R: Read> Reader<R> {
    #[doc = fields_doc!(Reader.new)]
    pub fn new(inner: R, limits: impl Into<Limits>, preserve: bool) -> io::Result<Self> {
        let limits = limits.into().validate()?;
        let mut source = Source::new(inner, limits.payload_limit)?;
        if source.array::<12>()? != *MAGIC {
            return Err(invalid(0, "invalid archive magic/version"));
        }
        Ok(Self {
            source,
            registry: Registry {
                descriptor_limit: limits.descriptor_limit,
                ..Registry::default()
            },
            preserve,
            stopped: false,
            complete: false,
            failure: None,
        })
    }
    fn read_record(&mut self) -> io::Result<Option<Record>> {
        let a = self.source.byte()?;
        let t = self.source.array::<3>()?;
        let n = u32::from_be_bytes([a, t[0], t[1], t[2]]) as usize;
        let body = self.source.payload(n)?;
        let expected = u32::from_be_bytes(self.source.array()?);
        if crc32(&body) != expected {
            return Err(invalid(self.source.offset, "CRC mismatch"));
        }
        if body.len() < 2 {
            return Err(invalid(self.source.offset, "short record"));
        }
        if body[..2] == [255, 255] {
            let mut f = Fields::new(&body[2..]);
            if f.u64()? != self.registry.records {
                return Err(invalid(self.source.offset, "trailer record-count mismatch"));
            }
            let complete = f.flag()?;
            let reason = f.string()?;
            f.finish()?;
            if self.source.optional_byte()?.is_some() {
                return Err(invalid(self.source.offset, "data after trailer"));
            }
            if !complete {
                return Err(invalid(
                    self.source.offset,
                    format!("incomplete capture: {reason}"),
                ));
            }
            self.complete = true;
            self.stopped = true;
            return Ok(None);
        }
        let r = decode(&body, &self.registry, self.preserve)?;
        self.registry.check(&r)?;
        Ok(Some(r))
    }
}
impl<R: Read> Iterator for Reader<R> {
    type Item = io::Result<Record>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.stopped {
            return None;
        }
        match self.read_record() {
            Ok(v) => v.map(Ok),
            Err(e) => {
                self.stopped = true;
                let location = format!(
                    "record {}, byte {}",
                    self.registry.records, self.source.offset
                );
                let error = crate::files::at_location(location, e);
                self.failure = Some(error.to_string());
                Some(Err(error))
            }
        }
    }
}
