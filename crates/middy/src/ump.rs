pub use crate::event_views::Ump as Assembler;
use crate::events::Payload;
use crate::messages::{AnyMessage, Message, PrimitiveMessage, SysEx, ValueError};
use crate::midi1::{DecodeItem, Decoder as ByteDecoder};
#[path = "ump_stream.rs"]
mod streams;
pub(crate) use streams::AssemblyState;
pub use streams::{
    packetize_flex_text, packetize_stream_text, AssembledData, AssemblyDiagnostic, AssemblyItem,
    DataKind, DecodeDiagnostic, DecodeOutput, Decoder,
};
#[path = "ump_helpers.rs"]
mod helpers;
pub use helpers::{
    device_identity, end_of_clip, endpoint_discovery, endpoint_info, function_block_discovery,
    function_block_info, key_signature, metronome, start_of_clip, stream_configuration, tempo,
    time_signature,
};
include!("ump_values.rs");

#[doc = ump_doc!(UmpValue)]
pub trait UmpValue: Message {
    #[doc = ump_doc!(encode_words)]
    fn encode_words(&self) -> Result<Vec<u32>, ValueError>;
}
macro_rules! scalar {
    ($($name:ident [$first:expr,$second:expr] {$($field:ident:$ty:ty = $lo:literal ..= $hi:literal => [$word:literal,$shift:literal,$mask:literal,$bias:literal]),*};)*)=>{
        $(#[derive(Clone,Debug)]
        #[doc = ump_doc!($name)]
        pub struct $name {metadata: Option<std::sync::Arc<crate::messages::Metadata>>, $($field:$ty),*}
        impl $name {
            #[allow(clippy::too_many_arguments)]
            #[doc = ump_doc!(create)]
            pub fn new($($field:i64),*)->Result<Self,ValueError>{
                $(let $field=bounded($field,$lo,$hi,stringify!($field))? as $ty;)*
                let result=Self{metadata: None, $($field),*};validate_scalar(&result.encode_words()?)?;Ok(result)
            }
            $(#[doc = ump_doc!($field)] pub fn $field(&self)->$ty{self.$field})*
        }
        crate::messages::value_metadata!($name { $($field),* });
        impl UmpValue for $name {fn encode_words(&self)->Result<Vec<u32>,ValueError>{
            let mut words=vec![$first as u32,$second as u32];
            $(words[$word]|=((self.$field as i64+$bias) as u32)<<$shift;)*
            words.truncate(word_count(words[0]));Ok(words)
        }})*
        #[derive(Clone,Debug,PartialEq,Eq,Hash)]
        #[doc = ump_doc!(PacketValue)]
        pub enum PacketValue {$(#[doc = ump_doc!($name)] $name($name),)* #[doc = ump_doc!(SysEx7)] SysEx7(SysEx7Packet),#[doc = ump_doc!(SysEx8)] SysEx8(SysEx8Packet),#[doc = ump_doc!(MixedDataSet)] MixedDataSet(MixedDataSet),#[doc = ump_doc!(FlexData)] FlexData(FlexData),#[doc = ump_doc!(Stream)] Stream(StreamMessage),#[doc = ump_doc!(Opaque)] Opaque(OpaquePacket)}
        impl PacketValue {
            #[doc = fields_doc!(with_group)]
            pub fn with_group(mut self, group: i64) -> Result<Self, ValueError> {
                let group = crate::messages::checked_group(group)?;
                match &mut self {
                    Self::SysEx7(v) => v.group = group, Self::SysEx8(v) => v.group = group,
                    Self::MixedDataSet(v) => v.group = group, Self::FlexData(v) => v.group = group,
                    Self::Opaque(_) => return Err(ValueError("opaque packet addressing requires raw editing".into())),
                    _ => {},
                }
                Ok(self)
            }
            pub(crate) fn message_type(&self) -> u32 { match self {
                $(Self::$name(_) => ($first as u32) >> 28,)*
                Self::SysEx7(_) => 3, Self::SysEx8(_) | Self::MixedDataSet(_) => 5,
                Self::FlexData(_) => 13, Self::Stream(_) => 15, Self::Opaque(v) => v.words()[0] >> 28,
            } }
            #[doc = fields_doc!(group)]
            pub fn group(&self) -> Option<u8> { match self {
                $(Self::$name(_) => None,)*
                Self::SysEx7(v) => Some(v.group()),
                Self::SysEx8(v) => Some(v.group()), Self::MixedDataSet(v) => Some(v.group()),
                Self::FlexData(v) => Some(v.group()), Self::Stream(_) => None,
                Self::Opaque(v) => matches!(self.message_type(),1..=5|13).then_some(((v.words()[0] >> 24) & 15) as u8 + 1),
            } }
            pub(crate) fn encoded_len(&self) -> usize { word_count(self.message_type() << 28) }
        }
        impl PacketValue { pub(crate) fn kind(&self) -> &'static str { match self {
            $(Self::$name(_) => stringify!($name),)*
            Self::SysEx7(_) => "SysEx7Packet",
            Self::SysEx8(_) => "SysEx8Packet", Self::MixedDataSet(_) => "MixedDataSet",
            Self::FlexData(_) => "FlexData", Self::Stream(_) => "StreamMessage",
            Self::Opaque(_) => "OpaquePacket",
        } } }
        crate::messages::enum_metadata!(PacketValue { $($name,)* SysEx7, SysEx8, MixedDataSet, FlexData, Stream, Opaque });
        impl UmpValue for PacketValue {fn encode_words(&self)->Result<Vec<u32>,ValueError>{match self{$(Self::$name(v)=>v.encode_words(),)*Self::SysEx7(v)=>v.encode_words(),Self::SysEx8(v)=>v.encode_words(),Self::MixedDataSet(v)=>v.encode_words(),Self::FlexData(v)=>v.encode_words(),Self::Stream(v)=>v.encode_words(),Self::Opaque(v)=>v.encode_words()}}}
        fn scalar_decode(words:&[u32])->Result<Option<PacketValue>,ValueError>{
            let key=if words[0]>>28==0{words[0]&0xfff00000}else{words[0]&0xf0f00000};
            $(if key==$first {
                $(let raw=(words[$word]>>$shift)&$mask;let $field=if stringify!($ty)=="i32"&&($bias as i64)==0{(raw as i32) as i64}else{i64::from(raw)-$bias};)*
                let value=$name::new($($field),*)?;
                if value.encode_words()?!=words{return Err(ValueError("nonzero reserved scalar fields".into()));}
                return Ok(Some(PacketValue::$name(value)));
            })*Ok(None)
        }
    };
}
scalar_values!(scalar);
pub(crate) fn validate_scalar(words: &[u32]) -> Result<(), ValueError> {
    if words[0] >> 28 == 4 {
        let status = (words[0] >> 20) & 15;
        let attr = words[0] & 255;
        if status == 0 && !matches!(attr,1..=3|7|8|10|11|70..=79|91..=95) {
            return Err(ValueError("reserved registered per-note controller".into()));
        }
        // CC indexes replaced by unified messages are retained as raw values;
        // their receiver semantics are deliberately not inferred.
    }
    Ok(())
}
#[doc = ump_doc!(word_count)]
pub fn word_count(first: u32) -> usize {
    match first >> 28 {
        0..=2 | 6 | 7 => 1,
        3 | 4 | 8..=10 => 2,
        11 | 12 => 3,
        _ => 4,
    }
}
#[doc = ump_doc!(encode)]
pub fn encode(value: &(impl UmpValue + ?Sized)) -> Result<Vec<u32>, ValueError> {
    value.encode_words()
}

#[derive(Clone, Debug)]
#[doc = ump_doc!(SysEx7Packet)]
pub struct SysEx7Packet {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    group: u8,
    format: u8,
    data: Vec<u8>,
}
impl SysEx7Packet {
    #[doc = ump_doc!(SysEx7Packet.new)]
    pub fn new(group: i64, format: i64, data: Vec<u8>) -> Result<Self, ValueError> {
        if data.len() > 6 || data.iter().any(|&b| b > 127) {
            return Err(ValueError(
                "SysEx7 packet requires at most six seven-bit bytes".into(),
            ));
        }
        Ok(Self {
            metadata: None,
            group: bounded(group, 1, 16, "group")? as u8,
            format: bounded(format, 0, 3, "format")? as u8,
            data,
        })
    }
    #[doc = ump_doc!(SysEx7Packet.group)]
    pub fn group(&self) -> u8 {
        self.group
    }
    #[doc = ump_doc!(SysEx7Packet.format)]
    pub fn format(&self) -> u8 {
        self.format
    }
    #[doc = ump_doc!(SysEx7Packet.data)]
    pub fn data(&self) -> &[u8] {
        &self.data
    }
}
crate::messages::value_metadata!(SysEx7Packet {
    group,
    format,
    data
});
impl UmpValue for SysEx7Packet {
    fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
        let mut b = [0u8; 8];
        b[0] = 0x30 | (self.group - 1);
        b[1] = self.format << 4 | self.data.len() as u8;
        b[2..2 + self.data.len()].copy_from_slice(&self.data);
        Ok(bytes_words(&b))
    }
}
#[derive(Clone, Debug)]
#[doc = ump_doc!(SysEx8Packet)]
pub struct SysEx8Packet {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    group: u8,
    format: u8,
    stream_id: u8,
    data: Vec<u8>,
    aborted: bool,
}
impl SysEx8Packet {
    #[doc = ump_doc!(SysEx8Packet.new)]
    pub fn new(
        group: i64,
        format: i64,
        stream_id: i64,
        data: Vec<u8>,
        aborted: bool,
    ) -> Result<Self, ValueError> {
        let format = bounded(format, 0, 3, "format")? as u8;
        if data.len() > 13 || aborted && (format != 3 || !data.is_empty()) {
            return Err(ValueError(
                "SysEx8 requires at most 13 payload bytes; abort requires empty End".into(),
            ));
        }
        Ok(Self {
            metadata: None,
            group: bounded(group, 1, 16, "group")? as u8,
            format,
            stream_id: bounded(stream_id, 0, 255, "stream_id")? as u8,
            data,
            aborted,
        })
    }
    #[doc = ump_doc!(SysEx8Packet.group)]
    pub fn group(&self) -> u8 {
        self.group
    }
    #[doc = ump_doc!(SysEx8Packet.format)]
    pub fn format(&self) -> u8 {
        self.format
    }
    #[doc = ump_doc!(SysEx8Packet.stream_id)]
    pub fn stream_id(&self) -> u8 {
        self.stream_id
    }
    #[doc = ump_doc!(SysEx8Packet.data)]
    pub fn data(&self) -> &[u8] {
        &self.data
    }
    #[doc = ump_doc!(SysEx8Packet.aborted)]
    pub fn aborted(&self) -> bool {
        self.aborted
    }
}
crate::messages::value_metadata!(SysEx8Packet {
    group,
    format,
    stream_id,
    data,
    aborted
});
impl UmpValue for SysEx8Packet {
    fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
        let mut b = [0u8; 16];
        b[0] = 0x50 | (self.group - 1);
        b[1] = self.format << 4
            | if self.aborted {
                15
            } else {
                self.data.len() as u8 + 1
            };
        b[2] = self.stream_id;
        b[3..3 + self.data.len()].copy_from_slice(&self.data);
        Ok(bytes_words(&b))
    }
}
#[derive(Clone, Debug)]
#[doc = ump_doc!(MixedDataSet)]
pub struct MixedDataSet {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    group: u8,
    header: bool,
    mds_id: u8,
    data: [u8; 14],
}
impl MixedDataSet {
    #[doc = ump_doc!(MixedDataSet.new)]
    pub fn new(group: i64, header: bool, mds_id: i64, data: Vec<u8>) -> Result<Self, ValueError> {
        let data: [u8; 14] = data
            .try_into()
            .map_err(|_| ValueError("MDS packet requires exactly fourteen bytes".into()))?;
        if header && u16::from_be_bytes([data[0], data[1]]) < 16 {
            return Err(ValueError(
                "MDS valid chunk byte count includes its 16-byte header".into(),
            ));
        }
        Ok(Self {
            metadata: None,
            group: bounded(group, 1, 16, "group")? as u8,
            header,
            mds_id: bounded(mds_id, 0, 15, "mds_id")? as u8,
            data,
        })
    }
    #[doc = ump_doc!(MixedDataSet.group)]
    pub fn group(&self) -> u8 {
        self.group
    }
    #[doc = ump_doc!(MixedDataSet.header)]
    pub fn header(&self) -> bool {
        self.header
    }
    #[doc = ump_doc!(MixedDataSet.mds_id)]
    pub fn mds_id(&self) -> u8 {
        self.mds_id
    }
    #[doc = ump_doc!(MixedDataSet.data)]
    pub fn data(&self) -> &[u8] {
        &self.data
    }
}
crate::messages::value_metadata!(MixedDataSet {
    group,
    header,
    mds_id,
    data
});
impl UmpValue for MixedDataSet {
    fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
        let mut b = [0u8; 16];
        b[0] = 0x50 | (self.group - 1);
        b[1] = if self.header { 0x80 } else { 0x90 } | self.mds_id;
        b[2..].copy_from_slice(&self.data);
        Ok(bytes_words(&b))
    }
}
#[derive(Clone, Debug)]
#[doc = ump_doc!(FlexData)]
pub struct FlexData {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    group: u8,
    format: u8,
    channel: Option<u8>,
    status_bank: u8,
    status: u8,
    data: [u32; 3],
}
impl FlexData {
    #[doc = ump_doc!(FlexData.new)]
    pub fn new(
        group: i64,
        format: i64,
        channel: Option<i64>,
        status_bank: i64,
        status: i64,
        data: Vec<u32>,
    ) -> Result<Self, ValueError> {
        let data: [u32; 3] = data
            .try_into()
            .map_err(|_| ValueError("FlexData requires three data words".into()))?;
        let value = Self {
            metadata: None,
            group: bounded(group, 1, 16, "group")? as u8,
            format: bounded(format, 0, 3, "format")? as u8,
            channel: channel
                .map(|v| bounded(v, 1, 16, "channel").map(|v| v as u8))
                .transpose()?,
            status_bank: bounded(status_bank, 0, 255, "status_bank")? as u8,
            status: bounded(status, 0, 255, "status")? as u8,
            data,
        };
        validate_flex(&value)?;
        Ok(value)
    }
    #[doc = ump_doc!(FlexData.group)]
    pub fn group(&self) -> u8 {
        self.group
    }
    #[doc = ump_doc!(FlexData.format)]
    pub fn format(&self) -> u8 {
        self.format
    }
    #[doc = ump_doc!(FlexData.channel)]
    pub fn channel(&self) -> Option<u8> {
        self.channel
    }
    pub(crate) fn set_channel(&mut self, channel: i64) -> Result<(), ValueError> {
        self.channel = Some(bounded(channel, 1, 16, "channel")? as u8);
        Ok(())
    }
    #[doc = ump_doc!(FlexData.status_bank)]
    pub fn status_bank(&self) -> u8 {
        self.status_bank
    }
    #[doc = ump_doc!(FlexData.status)]
    pub fn status(&self) -> u8 {
        self.status
    }
    #[doc = ump_doc!(FlexData.data)]
    pub fn data(&self) -> &[u32] {
        &self.data
    }
}
crate::messages::value_metadata!(FlexData {
    group,
    format,
    channel,
    status_bank,
    status,
    data
});
impl UmpValue for FlexData {
    fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
        Ok(vec![
            0xd0000000
                | u32::from(self.group - 1) << 24
                | u32::from(self.format) << 22
                | self.channel.map_or(1 << 20, |c| u32::from(c - 1) << 16)
                | u32::from(self.status_bank) << 8
                | u32::from(self.status),
            self.data[0],
            self.data[1],
            self.data[2],
        ])
    }
}
fn validate_flex(v: &FlexData) -> Result<(), ValueError> {
    if v.status_bank == 0 {
        if v.format != 0 {
            return Err(ValueError(
                "setup/performance FlexData must be complete".into(),
            ));
        }
        let d = &v.data;
        let invalid = match v.status {
            0 => v.channel.is_some() || d[1] != 0 || d[2] != 0,
            1 => v.channel.is_some() || d[0] & 255 != 0 || d[1] != 0 || d[2] != 0,
            2 => v.channel.is_some() || d[1] & 65535 != 0 || d[2] != 0,
            5 => d[0] & 0x00ffffff != 0 || d[1] != 0 || d[2] != 0 || (d[0] >> 24) & 15 > 7,
            6 => {
                let b = words_to_bytes(d, false);
                let tonic_ok = matches!(b[0] >> 4, 0..=2 | 14 | 15) && b[0] & 15 <= 7;
                let bass_ok = matches!(b[8] >> 4, 0..=2 | 8 | 14 | 15)
                    && b[8] & 15 <= 7
                    && (b[8] >> 4 != 8 || b[8] & 15 == 0);
                !tonic_ok
                    || !bass_ok
                    || b[1] > 27
                    || b[9] > 27
                    || [b[2], b[3], b[4], b[5], b[10], b[11]]
                        .iter()
                        .any(|v| v >> 4 > 4)
                    || d[1] & 65535 != 0
            }
            _ => return Err(ValueError("unknown FlexData setup status".into())),
        };
        if invalid {
            return Err(ValueError(
                "invalid FlexData addressing or reserved fields".into(),
            ));
        }
    } else if !(v.status_bank == 1 && v.status <= 12 || v.status_bank == 2 && v.status <= 4) {
        return Err(ValueError("unknown FlexData text status".into()));
    }
    Ok(())
}
#[derive(Clone, Debug)]
#[doc = ump_doc!(StreamMessage)]
pub struct StreamMessage {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    format: u8,
    status: u16,
    data: Vec<u8>,
}
impl StreamMessage {
    /// Exactly fourteen bytes after the Stream header, including zero padding.
    pub fn new(format: i64, status: i64, data: Vec<u8>) -> Result<Self, ValueError> {
        if data.len() != 14 {
            return Err(ValueError(
                "StreamMessage requires fourteen data bytes".into(),
            ));
        }
        let value = Self {
            metadata: None,
            format: bounded(format, 0, 3, "format")? as u8,
            status: bounded(status, 0, 1023, "status")? as u16,
            data,
        };
        validate_stream(&value)?;
        Ok(value)
    }
    #[doc = ump_doc!(StreamMessage.format)]
    pub fn format(&self) -> u8 {
        self.format
    }
    #[doc = ump_doc!(StreamMessage.status)]
    pub fn status(&self) -> u16 {
        self.status
    }
    #[doc = ump_doc!(StreamMessage.data)]
    pub fn data(&self) -> &[u8] {
        &self.data
    }
}
crate::messages::value_metadata!(StreamMessage {
    format,
    status,
    data
});
impl UmpValue for StreamMessage {
    fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
        let mut b = [0u8; 16];
        let h = 0xf0000000 | u32::from(self.format) << 26 | u32::from(self.status) << 16;
        b[..4].copy_from_slice(&h.to_be_bytes());
        b[2..].copy_from_slice(&self.data);
        Ok(bytes_words(&b))
    }
}
fn validate_stream(v: &StreamMessage) -> Result<(), ValueError> {
    let d = &v.data;
    if !matches!(v.status, 3 | 4 | 18) && v.format != 0 {
        return Err(ValueError("this stream status cannot be segmented".into()));
    }
    let invalid = match v.status {
        0 => d[2..5].iter().any(|&b| b != 0) || d[5] & !31 != 0 || d[6..].iter().any(|&b| b != 0),
        1 => {
            d[2] & 127 > 32
                || d[3] != 0
                || d[4] & !3 != 0
                || d[5] & !3 != 0
                || d[6..].iter().any(|&b| b != 0)
        }
        2 => d[..3].iter().any(|&b| b != 0) || d.iter().any(|&b| b > 127),
        3 | 4 => false,
        5 | 6 => !matches!(d[0], 1 | 2) || d[1] & !3 != 0 || d[2..].iter().any(|&b| b != 0),
        16 => !(d[0] <= 31 || d[0] == 255) || d[1] & !3 != 0 || d[2..].iter().any(|&b| b != 0),
        17 => {
            d[0] & 127 > 31
                || d[1] & 0xc0 != 0
                || d[1] & 3 == 0
                || (d[1] >> 2) & 3 == 3
                || d[2] > 15
                || !(1..=16).contains(&d[3])
                || usize::from(d[2]) + usize::from(d[3]) > 16
                || ((d[1] >> 2) & 3 != 0 && d[3] != 1)
                || d[6..].iter().any(|&b| b != 0)
        }
        18 => d[0] > 31,
        32 | 33 => d.iter().any(|&b| b != 0),
        _ => return Err(ValueError("unknown stream status".into())),
    };
    if invalid {
        return Err(ValueError("invalid stream fields or reserved bits".into()));
    }
    Ok(())
}
#[derive(Clone, Debug)]
#[doc = ump_doc!(OpaquePacket)]
pub struct OpaquePacket {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    words: Vec<u32>,
}
impl OpaquePacket {
    #[doc = ump_doc!(OpaquePacket.new)]
    pub fn new(words: Vec<u32>) -> Result<Self, ValueError> {
        if words.is_empty() || words.len() != word_count(words[0]) {
            return Err(ValueError("invalid opaque UMP length".into()));
        }
        Ok(Self {
            metadata: None,
            words,
        })
    }
    #[doc = ump_doc!(OpaquePacket.words)]
    pub fn words(&self) -> &[u32] {
        &self.words
    }
}
crate::messages::value_metadata!(OpaquePacket { words });
impl UmpValue for OpaquePacket {
    fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
        Ok(self.words.clone())
    }
}

#[doc = ump_doc!(decode)]
pub fn decode(words: &[u32], preserve_unknown: bool) -> Result<Payload, ValueError> {
    if words.is_empty() || words.len() != word_count(words[0]) {
        return Err(ValueError("expected exactly one complete UMP".into()));
    }
    let fallback = |error: ValueError| {
        if preserve_unknown {
            Ok(Payload::Ump(PacketValue::Opaque(OpaquePacket::new(
                words.to_vec(),
            )?)))
        } else {
            Err(error)
        }
    };
    match decode_known(words) {
        Ok(Some(v)) => Ok(v),
        Ok(None) => fallback(ValueError("unknown UMP type/status".into())),
        Err(e) => fallback(e),
    }
}
fn decode_known(words: &[u32]) -> Result<Option<Payload>, ValueError> {
    match words[0] >> 28 {
        1 | 2 => {
            let b = words[0].to_be_bytes();
            let len = match b[1] {
                0x80..=0xbf | 0xe0..=0xef | 0xf2 => 3,
                0xc0..=0xdf | 0xf1 | 0xf3 => 2,
                0xf6 | 0xf8 | 0xfa..=0xfc | 0xfe | 0xff => 1,
                _ => return Err(ValueError("unknown system/channel status".into())),
            };
            if (b[0] >> 4 == 1) != (b[1] >= 240) || b[1 + len..].iter().any(|&v| v != 0) {
                return Err(ValueError("invalid MIDI 1 UMP type or padding".into()));
            }
            let mut decoder = ByteDecoder::new(1)?;
            let mut items = decoder.feed(&b[1..1 + len]);
            items.extend(decoder.finish());
            if items.len() != 1 {
                return Err(ValueError("invalid MIDI 1 UMP data".into()));
            }
            let DecodeItem::Message(message) = items.remove(0) else {
                return Err(ValueError("invalid MIDI 1 UMP data".into()));
            };
            Ok(Some(message.with_group(i64::from(b[0] & 15) + 1)?.into()))
        }
        4 => Ok(crate::messages::decode_musical(words)?
            .or(channel_decode(words)?)
            .map(Payload::from)),
        _ => Ok(decode_packet(words)?.map(Payload::Ump)),
    }
}
fn decode_packet(words: &[u32]) -> Result<Option<PacketValue>, ValueError> {
    let b = words
        .iter()
        .flat_map(|w| w.to_be_bytes())
        .collect::<Vec<_>>();
    let group = i64::from(b[0] & 15) + 1;
    match b[0] >> 4 {
        0 => scalar_decode(words),
        3 => {
            let n = usize::from(b[1] & 15);
            if n > 6 || b[2 + n..].iter().any(|&b| b != 0) {
                return Err(ValueError("invalid SysEx7 byte count/padding".into()));
            }
            Ok(Some(PacketValue::SysEx7(SysEx7Packet::new(
                group,
                i64::from(b[1] >> 4),
                b[2..2 + n].to_vec(),
            )?)))
        }
        5 => {
            let status = b[1] >> 4;
            if status == 8 || status == 9 {
                return Ok(Some(PacketValue::MixedDataSet(MixedDataSet::new(
                    group,
                    status == 8,
                    i64::from(b[1] & 15),
                    b[2..].to_vec(),
                )?)));
            }
            let n = usize::from(b[1] & 15);
            let abort = status == 3 && n == 15;
            if !(1..=14).contains(&n) && !abort {
                return Err(ValueError("invalid SysEx8 byte count".into()));
            }
            if b[if abort { 3 } else { 2 + n }..].iter().any(|&b| b != 0) {
                return Err(ValueError("nonzero SysEx8 padding".into()));
            }
            Ok(Some(PacketValue::SysEx8(SysEx8Packet::new(
                group,
                i64::from(status),
                b[2].into(),
                if abort { vec![] } else { b[3..2 + n].to_vec() },
                abort,
            )?)))
        }
        13 => {
            let address = (b[1] >> 4) & 3;
            if address > 1 || address == 1 && b[1] & 15 != 0 {
                return Err(ValueError("invalid FlexData address".into()));
            }
            Ok(Some(PacketValue::FlexData(FlexData::new(
                group,
                i64::from(b[1] >> 6),
                if address == 0 {
                    Some(i64::from(b[1] & 15) + 1)
                } else {
                    None
                },
                b[2].into(),
                b[3].into(),
                words[1..].to_vec(),
            )?)))
        }
        15 => Ok(Some(PacketValue::Stream(StreamMessage::new(
            i64::from((b[0] >> 2) & 3),
            i64::from(((u16::from(b[0]) & 3) << 8) | u16::from(b[1])),
            b[2..].to_vec(),
        )?))),
        _ => Ok(None),
    }
}
#[doc = ump_doc!(DEFAULT_SYSEX_PAYLOAD_LIMIT)]
pub const DEFAULT_SYSEX_PAYLOAD_LIMIT: usize = 1_048_576;

#[doc = ump_doc!(packetize_sysex7)]
pub fn packetize_sysex7(
    message: &SysEx,
    payload_limit: Option<usize>,
) -> Result<Vec<SysEx7Packet>, ValueError> {
    let group = i64::from(
        message
            .group()
            .ok_or_else(|| ValueError("UMP encoding requires a group".into()))?,
    );
    let data = message.data();
    check_sysex_payload_limit(data, payload_limit)?;
    bounded(group, 1, 16, "group")?;
    if data.iter().any(|&b| b > 127) {
        return Err(ValueError("SysEx7 requires seven-bit payload".into()));
    }
    let count = data.len().max(1).div_ceil(6);
    (0..count)
        .map(|i| {
            SysEx7Packet::new(
                group,
                segment_format(i, count),
                data[i * 6..data.len().min((i + 1) * 6)].to_vec(),
            )
        })
        .collect()
}
#[doc = ump_doc!(packetize_sysex8)]
pub fn packetize_sysex8(
    group: i64,
    stream_id: i64,
    data: &[u8],
    payload_limit: Option<usize>,
) -> Result<Vec<SysEx8Packet>, ValueError> {
    check_sysex_payload_limit(data, payload_limit)?;
    bounded(group, 1, 16, "group")?;
    bounded(stream_id, 0, 255, "stream_id")?;
    let count = data.len().max(1).div_ceil(13);
    (0..count)
        .map(|i| {
            SysEx8Packet::new(
                group,
                segment_format(i, count),
                stream_id,
                data[i * 13..data.len().min((i + 1) * 13)].to_vec(),
                false,
            )
        })
        .collect()
}
fn check_sysex_payload_limit(data: &[u8], limit: Option<usize>) -> Result<(), ValueError> {
    if limit == Some(0) {
        return Err(ValueError("payload_limit must be positive".into()));
    }
    if data.len() > limit.unwrap_or(DEFAULT_SYSEX_PAYLOAD_LIMIT) {
        return Err(ValueError("SysEx payload exceeds payload_limit".into()));
    }
    Ok(())
}
#[doc = ump_doc!(segment_format)]
pub fn segment_format(index: usize, count: usize) -> i64 {
    if count == 1 {
        0
    } else if index == 0 {
        1
    } else if index + 1 == count {
        3
    } else {
        2
    }
}
#[doc = ump_doc!(words_to_bytes)]
pub fn words_to_bytes(words: &[u32], little_endian: bool) -> Vec<u8> {
    words
        .iter()
        .flat_map(|w| {
            if little_endian {
                w.to_le_bytes()
            } else {
                w.to_be_bytes()
            }
        })
        .collect()
}
#[doc = ump_doc!(bytes_to_words)]
pub fn bytes_to_words(bytes: &[u8], little_endian: bool) -> Result<Vec<u32>, ValueError> {
    if !bytes.chunks_exact(4).remainder().is_empty() {
        return Err(ValueError("byte length must be divisible by four".into()));
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|v| {
            let b = [v[0], v[1], v[2], v[3]];
            if little_endian {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            }
        })
        .collect())
}
fn bytes_words(b: &[u8]) -> Vec<u32> {
    bytes_to_words(b, false).expect("word-sized internal packet")
}
fn bounded(value: i64, lo: i64, hi: i64, name: &str) -> Result<i64, ValueError> {
    if (lo..=hi).contains(&value) {
        Ok(value)
    } else {
        Err(ValueError(format!("{name} must be {lo}..{hi}")))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = ump_doc!(Capabilities)]
pub struct Capabilities {
    #[doc = ump_doc!(Capabilities.midi1)]
    pub midi1: bool,
    #[doc = ump_doc!(Capabilities.midi2)]
    pub midi2: bool,
    #[doc = ump_doc!(Capabilities.sysex8_streams)]
    pub sysex8_streams: u8,
}
impl Capabilities {
    #[doc = ump_doc!(Capabilities.new)]
    pub fn new(midi1: bool, midi2: bool, sysex8_streams: i64) -> Result<Self, ValueError> {
        Ok(Self {
            midi1,
            midi2,
            sysex8_streams: bounded(sysex8_streams, 0, 255, "sysex8_streams")? as u8,
        })
    }
    #[doc = ump_doc!(Capabilities.supports)]
    pub fn supports(&self, message: &Payload) -> Option<bool> {
        match message {
            Payload::Message(v) => Some(if v.version() == 2 {
                self.midi2
            } else if matches!(
                v,
                AnyMessage::NoteOn(_)
                    | AnyMessage::NoteOff(_)
                    | AnyMessage::PolyPressure(_)
                    | AnyMessage::ControlChange(_)
                    | AnyMessage::ProgramChange(_)
                    | AnyMessage::ChannelPressure(_)
                    | AnyMessage::PitchBend(_)
            ) {
                self.midi1
            } else {
                self.midi1 || self.midi2
            }),
            Payload::Command(_) => Some(self.midi1),
            Payload::Ump(message) => match message {
                PacketValue::Opaque(_)
                | PacketValue::MixedDataSet(_)
                | PacketValue::FlexData(_)
                | PacketValue::Stream(_) => None,
                PacketValue::SysEx8(v) => Some(v.stream_id() < self.sysex8_streams),
                PacketValue::SysEx7(_) => Some(self.midi1 || self.midi2),
                _ => None,
            },
        }
    }
}

fn channel_header(
    version: u8,
    group: Option<u8>,
    channel: Option<u8>,
    status: u32,
) -> Result<u32, ValueError> {
    if version != 2 {
        return Err(ValueError("MIDI 2 channel encoding required".into()));
    }
    let channel = channel.ok_or_else(|| ValueError("message channel is unassigned".into()))?;
    Ok(0x40000000
        | u32::from(group.expect("MIDI 2 group") - 1) << 24
        | status << 20
        | u32::from(channel - 1) << 16)
}
macro_rules! channel_encoding {
    ($($name:ident($v:ident) => ($status:expr, $first:expr, $second:expr);)*) => {$(
        impl UmpValue for crate::messages::$name {
            fn encode_words(&$v) -> Result<Vec<u32>, ValueError> {
                if $v.version() == 1 {
                    return AnyMessage::$name($v.clone()).encode_words();
                }
                let head = channel_header($v.version(), $v.group(), $v.channel(), $status)?;
                Ok(vec![head | $first, $second])
            }
        }
    )*};
}

fn encode_midi1(message: &AnyMessage) -> Result<Vec<u32>, ValueError> {
    let group = message
        .group()
        .ok_or_else(|| ValueError("UMP encoding requires a group".into()))?;
    let bytes = message.clone().without_group()?.encode()?;
    let mut packet = [0; 4];
    packet[0] = (if bytes[0] >= 240 { 0x10 } else { 0x20 }) | (group - 1);
    packet[1..1 + bytes.len()].copy_from_slice(&bytes);
    Ok(vec![u32::from_be_bytes(packet)])
}
macro_rules! system_encoding {
    ($($name:ident),*) => { $(impl UmpValue for crate::messages::$name {
        fn encode_words(&self) -> Result<Vec<u32>, ValueError> { encode_midi1(&AnyMessage::$name(self.clone())) }
    })* };
}
system_encoding!(
    QuarterFrame,
    SongPosition,
    SongSelect,
    TuneRequest,
    TimingClock,
    Start,
    Continue,
    Stop,
    ActiveSensing,
    SystemReset
);

impl UmpValue for AnyMessage {
    fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
        match self {
            Self::SysEx(v) => v.encode_words(),
            v if v.version() == 1 => match Payload::from(v.clone()) {
                Payload::Message(v) => encode_midi1(&v),
                v => v.encode_words(),
            },
            v => {
                macro_rules! channels { ($($name:ident),*) => { match v {
                    $(Self::$name(v) => v.encode_words(),)*
                    _ => unreachable!("MIDI 2 semantic types"),
                } }; }
                channels!(
                    NoteOn,
                    NoteOff,
                    PolyPressure,
                    ControlChange,
                    ProgramChange,
                    ChannelPressure,
                    PitchBend,
                    PerNoteController,
                    PerNoteManagement,
                    ParameterController,
                    RelativeParameterController,
                    PerNotePitchBend
                )
            }
        }
    }
}

impl UmpValue for SysEx {
    fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
        packetize_sysex7(self, Some(usize::MAX))?
            .iter()
            .try_fold(Vec::new(), |mut words, p| {
                words.extend(p.encode_words()?);
                Ok(words)
            })
    }
}

impl UmpValue for Payload {
    fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
        self.validate()?;
        match self {
            Self::Message(v) => v.encode_words(),
            Self::Ump(v) => v.encode_words(),
            Self::Command(v) => {
                use crate::messages::Command;
                v.expand()?.iter().try_fold(Vec::new(), |mut words, m| {
                    words.extend(m.encode_words()?);
                    Ok(words)
                })
            }
        }
    }
}
channel_encoding! {
    NoteOn(self) => (9, u32::from(self.note().number()) << 8 | u32::from(self.attribute_type().unwrap()), u32::from(self.velocity()) << 16 | u32::from(self.attribute_data().unwrap()));
    NoteOff(self) => (8, u32::from(self.note().number()) << 8 | u32::from(self.attribute_type().unwrap()), u32::from(self.velocity()) << 16 | u32::from(self.attribute_data().unwrap()));
    PolyPressure(self) => (10, u32::from(self.note().number()) << 8, self.pressure());
    ControlChange(self) => (11, u32::from(self.controller()) << 8, self.value());
    ProgramChange(self) => (12, u32::from(self.bank_msb().is_some()), u32::from(self.program() - 1) << 24 | u32::from(self.bank_msb().unwrap_or(0)) << 8 | u32::from(self.bank_lsb().unwrap_or(0)));
    ChannelPressure(self) => (13, 0, self.pressure());
    PitchBend(self) => (14, 0, (i64::from(self.value()) + 2147483648) as u32);
}
fn channel_decode(words: &[u32]) -> Result<Option<AnyMessage>, ValueError> {
    if words[0] >> 28 != 4 {
        return Ok(None);
    }
    use crate::messages as m;
    let group = i64::from((words[0] >> 24) & 15) + 1;
    let channel = i64::from((words[0] >> 16) & 15) + 1;
    let field = i64::from((words[0] >> 8) & 127);
    let kind = i64::from(words[0] & 255);
    let data = i64::from(words[1] & 65535);
    let value = match (words[0] >> 20) & 15 {
        8 => AnyMessage::NoteOff(
            m::NoteOff::new_midi2(field)?
                .with_group(group)?
                .with_channel(channel)?
                .with_velocity(i64::from(words[1] >> 16))?
                .with_attribute_type(kind)?
                .with_attribute_data(data)?,
        ),
        9 => AnyMessage::NoteOn(
            m::NoteOn::new_midi2(field)?
                .with_group(group)?
                .with_channel(channel)?
                .with_velocity(i64::from(words[1] >> 16))?
                .with_attribute_type(kind)?
                .with_attribute_data(data)?,
        ),
        10 => AnyMessage::PolyPressure(
            m::PolyPressure::new_midi2(field)?
                .with_group(group)?
                .with_channel(channel)?
                .with_pressure(i64::from(words[1]))?,
        ),
        11 => AnyMessage::ControlChange(
            m::ControlChange::new_midi2(field, i64::from(words[1]))?
                .with_group(group)?
                .with_channel(channel)?,
        ),
        12 => {
            let mut value = m::ProgramChange::new_midi2(i64::from((words[1] >> 24) & 127) + 1)?
                .with_group(group)?
                .with_channel(channel)?;
            if words[0] & 1 != 0 {
                value =
                    value.with_bank(i64::from((words[1] >> 8) & 127), i64::from(words[1] & 127))?;
            }
            AnyMessage::ProgramChange(value)
        }
        13 => AnyMessage::ChannelPressure(
            m::ChannelPressure::new_midi2()?
                .with_group(group)?
                .with_channel(channel)?
                .with_pressure(i64::from(words[1]))?,
        ),
        14 => AnyMessage::PitchBend(
            m::PitchBend::new_midi2()?
                .with_group(group)?
                .with_channel(channel)?
                .with_value(i64::from(words[1]) - 2147483648)?,
        ),
        _ => return Ok(None),
    };
    if value.encode_words()? != words {
        return Err(ValueError("nonzero reserved scalar fields".into()));
    }
    Ok(Some(value))
}
