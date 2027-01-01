//! Source-local typed decoding with explicit packet loss and completion-time spans.
use crate::messages::Message;
use crate::{
    events::{Clock, Payload, SourceSpan, Timestamp},
    files::invalid,
    midi1,
    transport::{Encoding, Packet},
    ump,
};
use std::io;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(StreamDiagnosticKind)]
pub enum DiagnosticKind {
    #[doc = events_doc!(Loss)]
    Loss,
    #[doc = events_doc!(Malformed)]
    Malformed,
    #[doc = events_doc!(ClockChange)]
    ClockChange,
    #[doc = events_doc!(Truncated)]
    Truncated,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(StreamDiagnostic)]
pub struct Diagnostic {
    #[doc = fields_doc!(stream)]
    pub stream: String,
    #[doc = events_doc!(StreamDiagnostic.packet)]
    pub packet: u64,
    #[doc = events_doc!(kind)]
    pub kind: DiagnosticKind,
    #[doc = fields_doc!(lost)]
    pub lost: u64,
    #[doc = fields_doc!(reason)]
    pub reason: String,
}

pub(crate) const INPUT_WORKER_DISCONNECTED: &str = "MIDI input worker disconnected";
pub(crate) const INPUT_PORT_DISCONNECTED: &str = "MIDI input port disconnected";

impl Diagnostic {
    pub(crate) fn is_recoverable_disconnect(&self) -> bool {
        match self.kind {
            DiagnosticKind::ClockChange => matches!(
                self.reason.as_str(),
                INPUT_WORKER_DISCONNECTED | INPUT_PORT_DISCONNECTED
            ),
            DiagnosticKind::Truncated => [INPUT_WORKER_DISCONNECTED, INPUT_PORT_DISCONNECTED]
                .iter()
                .any(|reason| {
                    self.reason
                        .strip_prefix(reason)
                        .is_some_and(|s| s.starts_with(": "))
                }),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(InputItem)]
pub enum Item<T = Payload> {
    #[doc = fields_doc!(Message)]
    Message(Box<T>),
    #[doc = fields_doc!(Diagnostic)]
    Diagnostic(Diagnostic),
}
#[derive(Clone)]
struct Marker {
    index: u64,
    time: Option<Timestamp>,
}
#[doc = events_doc!(PacketDecoder)]
pub struct Decoder {
    port: Option<std::sync::Arc<crate::events::PortInfo>>,
    stream: std::sync::Arc<str>,
    encoding: Encoding,
    bytes: midi1::Decoder,
    words: ump::Decoder,
    pending: Option<Marker>,
    expected: u64,
    clock: Option<Clock>,
    stopped: bool,
}
impl Decoder {
    #[doc = events_doc!(PacketDecoder.new)]
    pub fn new(stream: String, encoding: Encoding, limit: usize) -> io::Result<Self> {
        if stream.is_empty() {
            return Err(invalid(0, "empty source identity"));
        }
        Ok(Self {
            port: None,
            stream: stream.into(),
            encoding,
            bytes: midi1::Decoder::new(limit).map_err(|e| invalid(0, e))?,
            words: ump::Decoder::new(false),
            pending: None,
            expected: 0,
            clock: None,
            stopped: false,
        })
    }
    fn diagnostic(&self, kind: DiagnosticKind, lost: u64, reason: String, packet: u64) -> Item {
        Item::Diagnostic(Diagnostic {
            stream: self.stream.to_string(),
            packet,
            kind,
            lost,
            reason,
        })
    }
    pub(crate) fn begin_at(&mut self, index: u64) {
        self.expected = index;
    }
    #[doc = events_doc!(with_port)]
    pub fn with_port(mut self, port: crate::events::PortInfo) -> Self {
        self.port = Some(port.into());
        self
    }
    #[doc = events_doc!(pending)]
    pub fn pending(&self) -> bool {
        self.bytes.pending_start().is_some() || self.words.pending_start().is_some()
    }
    #[doc = fields_doc!(reset)]
    pub fn reset(&mut self) {
        self.bytes.reset();
        self.words.reset();
        self.pending = None;
    }
    #[doc = events_doc!(loss)]
    pub fn loss(&mut self, lost: u64, reason: String) -> Item {
        self.reset();
        self.diagnostic(DiagnosticKind::Loss, lost, reason, self.expected)
    }
    #[doc = events_doc!(PacketDecoder.skip_lost_packets)]
    pub fn skip_lost_packets(&mut self, lost: u64, reason: String) -> Item {
        let item = self.loss(lost, reason);
        self.expected = self.expected.saturating_add(lost);
        item
    }
    #[doc = fields_doc!(feed)]
    pub fn feed(&mut self, packet: &crate::events::ReceivedPacket) -> io::Result<Vec<Item>> {
        packet.clock.validate_packet_time(packet.timestamp_ns)?;
        self.feed_parts(
            &packet.packet,
            &packet.clock,
            packet.timestamp_ns,
            packet.sequence,
        )
    }

    // The Python binding borrows already validated packet storage here.
    // Rust callers use feed, which also checks the clock and timestamp.
    #[doc(hidden)]
    pub fn feed_parts(
        &mut self,
        packet: &Packet,
        clock: &Clock,
        timestamp: Option<i64>,
        sequence: Option<u64>,
    ) -> io::Result<Vec<Item>> {
        if self.stopped {
            return Err(invalid(0, "decoder is finished"));
        }
        let index = sequence.unwrap_or(self.expected);
        let mut out = vec![];
        if index != self.expected {
            let lost = index.saturating_sub(self.expected);
            self.reset();
            out.push(
                self.diagnostic(
                    DiagnosticKind::Loss,
                    lost,
                    if index < self.expected {
                        "packet order regressed"
                    } else {
                        "packet sequence gap"
                    }
                    .into(),
                    index,
                ),
            );
        }
        self.expected = index
            .checked_add(1)
            .ok_or_else(|| invalid(0, "packet sequence exhausted"))?;
        if self.clock.as_ref().is_some_and(|c| c != clock) {
            self.reset();
            out.push(self.diagnostic(
                DiagnosticKind::ClockChange,
                0,
                "clock descriptor/generation changed".into(),
                index,
            ));
        }
        self.clock = Some(clock.clone());
        let time = timestamp.map(|ticks| Timestamp {
            ticks,
            clock: clock.clone(),
        });
        let current = Marker {
            index,
            time: time.clone(),
        };
        let previous = self.pending.take();
        let (mut decoded, offset, pending) = match (self.encoding, packet) {
            (Encoding::Midi1Bytes, Packet::Bytes(b)) => {
                let offset = self.bytes.offset();
                let values: Vec<_> = self
                    .bytes
                    .feed_spanned(b)
                    .into_iter()
                    .map(|(v, start, _)| {
                        (
                            match v {
                                midi1::DecodeItem::Message(v) => Ok(v.into()),
                                midi1::DecodeItem::Diagnostic(d) => {
                                    Err(format!("{:?} at byte {}", d.kind, d.offset))
                                }
                            },
                            start,
                        )
                    })
                    .collect();
                (values, offset, self.bytes.pending_start())
            }
            (Encoding::Ump, Packet::Ump(w)) => {
                let offset = self.words.offset();
                let values: Vec<_> = self
                    .words
                    .feed_spanned(w)
                    .into_iter()
                    .map(|(v, start, _)| {
                        (
                            match v {
                                ump::DecodeOutput::Message(v) => Ok(v),
                                ump::DecodeOutput::Diagnostic(d) => {
                                    Err(format!("{} at word {}", d.reason, d.word_offset))
                                }
                            },
                            start,
                        )
                    })
                    .collect();
                (values, offset, self.words.pending_start())
            }
            _ => {
                self.reset();
                out.push(self.diagnostic(
                    DiagnosticKind::Malformed,
                    0,
                    "packet encoding mismatch".into(),
                    index,
                ));
                return Ok(out);
            }
        };
        for (value, start) in decoded.drain(..) {
            match value {
                Ok(message) => {
                    let first = if start < offset {
                        previous.as_ref().unwrap_or(&current)
                    } else {
                        &current
                    };
                    let event = (message).with_metadata(crate::messages::Metadata {
                        port: self.port.clone(),
                        stream: Some(self.stream.clone()),
                        timestamp: time.clone(),
                        span: Some(SourceSpan {
                            first_packet: first.index,
                            last_packet: index,
                            first_timestamp: first.time.clone(),
                            last_timestamp: time.clone(),
                        }),
                    })?;

                    out.push(Item::Message(Box::new(event)));
                }
                Err(reason) => {
                    out.push(self.diagnostic(DiagnosticKind::Malformed, 0, reason, index))
                }
            }
        }
        self.pending = pending.map(|start| {
            if start < offset {
                previous.unwrap_or(current.clone())
            } else {
                current
            }
        });
        Ok(out)
    }
    #[doc = events_doc!(finish)]
    pub fn finish(&mut self) -> Vec<Item> {
        if self.stopped {
            return vec![];
        }
        self.stopped = true;
        let mut reasons = vec![];
        for d in self.bytes.finish() {
            if let midi1::DecodeItem::Diagnostic(d) = d {
                reasons.push(format!("{:?}", d.kind));
            }
        }
        for d in self.words.finish() {
            if let ump::DecodeOutput::Diagnostic(d) = d {
                reasons.push(d.reason);
            }
        }
        self.pending = None;
        reasons
            .into_iter()
            .map(|r| self.diagnostic(DiagnosticKind::Truncated, 0, r, self.expected))
            .collect()
    }
}

/// Typed output uses the existing owner-thread transport. No implicit encoding translation.
pub fn send_message(
    output: &crate::transport::OutputConnection,
    message: &Payload,
) -> crate::transport::Result<()> {
    use crate::messages::PrimitiveMessage;
    use crate::ump::UmpValue;
    match message {
        Payload::Command(_) => Err(crate::transport::Error::Capability(
            "use send_command for compound commands".into(),
        )),
        Payload::Message(v) => {
            let packet = if v.group().is_some() {
                Packet::Ump(
                    v.encode_words()
                        .map_err(|e| crate::transport::Error::Invalid(e.to_string()))?,
                )
            } else {
                Packet::Bytes(
                    v.encode()
                        .map_err(|e| crate::transport::Error::Invalid(e.to_string()))?,
                )
            };
            output.send(&packet)
        }
        Payload::Ump(
            ump::PacketValue::Opaque(_)
            | ump::PacketValue::DeltaClockstamp(_)
            | ump::PacketValue::DeltaClockstampTicksPerQuarter(_),
        ) => Err(crate::transport::Error::Capability(
            "opaque/file-only UMP requires deliberate raw handling".into(),
        )),
        Payload::Ump(ump::PacketValue::Stream(v)) if matches!(v.status(), 32 | 33) => Err(
            crate::transport::Error::Capability("clip markers are file-only records".into()),
        ),
        Payload::Ump(v) => output.send(&Packet::Ump(v.encode_words().map_err(|_| {
            crate::transport::Error::Invalid("invalid or incomplete UMP message".into())
        })?)),
    }
}
