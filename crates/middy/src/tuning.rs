pub use crate::event_views::Tuning as Decoder;
use crate::{
    drivers::{self, Receiver, Sender},
    events::InputItemRef,
    events::Payload,
    messages::{AnyMessage, Message, PrimitiveMessage, SysEx, ValueError},
    midi,
    playback::{Cancellation, MonotonicClock, PlaybackClock},
    tuning,
};
use std::io::{self, Write};

const STEPS: f64 = 16384.0;
const MAX_PITCH: u32 = 2_097_150; // 7F 7F 7F is not a frequency.

#[doc = tuning_doc!(bulk_dump)]
pub fn bulk_dump(
    result: &[NoteTuning],
    device_id: i64,
    program: i64,
    name: String,
    bank: Option<i64>,
) -> Result<TuningMessage, ValueError> {
    check_selection(result)?;
    let mut values = [TuningValue::NoChange; 128];
    for change in result {
        values[change.note.number() as usize] = change.pitch;
    }
    let table = TuningTable(values);
    let mut value = BulkDump::new(device_id, program, name, table)?;
    if let Some(bank) = bank {
        value = value.with_bank(bank)?;
    }
    Ok(value.into())
}

#[doc = tuning_doc!(note_changes)]
pub fn note_changes(
    result: &[NoteTuning],
    device_id: i64,
    program: i64,
    realtime: bool,
    bank: Option<i64>,
) -> Result<Vec<TuningMessage>, ValueError> {
    if bank.is_none() && !realtime {
        return Err(error(
            "unbanked note changes are real-time; use a bank for non-real-time",
        ));
    }
    check_selection(result)?;
    result
        .chunks(127)
        .map(|part| {
            let mut value = NoteChange::new(device_id, program, part.to_vec())?;
            if let Some(bank) = bank {
                value = value.with_bank(bank)?;
            }
            Ok(value.with_realtime(realtime)?.into())
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = tuning_doc!(Pitch)]
pub struct Pitch(u32);
impl Pitch {
    #[doc = tuning_doc!(Pitch.new)]
    pub fn new(semitone: i64, fraction: i64) -> Result<Self, ValueError> {
        let semitone = range(semitone, 127, "semitone")?;
        let fraction = range(fraction, 16383, "fraction")?;
        let units = semitone * 16384 + fraction;
        if units > MAX_PITCH {
            return Err(error("reserved no-change pitch"));
        }
        Ok(Self(units))
    }
    #[doc = tuning_doc!(Pitch.semitone)]
    pub fn semitone(self) -> u8 {
        (self.0 / 16384) as u8
    }
    #[doc = tuning_doc!(Pitch.fraction)]
    pub fn fraction(self) -> u16 {
        (self.0 % 16384) as u16
    }
    #[doc = tuning_doc!(Pitch.frequency_hz)]
    pub fn frequency_hz(self) -> f64 {
        440.0 * 2.0_f64.powf((self.0 as f64 / STEPS - 69.0) / 12.0)
    }
    #[doc = tuning_doc!(Pitch.from_frequency)]
    pub fn from_frequency(frequency_hz: f64) -> Result<PitchConversion, ValueError> {
        if !frequency_hz.is_finite() || frequency_hz <= 0.0 {
            return Err(error("frequency_hz must be finite and positive"));
        }
        // Check Hz before log2/subtraction can round an out-of-range value
        // onto an endpoint of the finite pitch range.
        if frequency_hz < Self(0).frequency_hz() || frequency_hz > Self(MAX_PITCH).frequency_hz() {
            return Err(error("frequency_hz outside the MTS frequency range"));
        }
        Self::quantize(69.0 + 12.0 * (frequency_hz / 440.0).log2())
    }
    #[doc = tuning_doc!(Pitch.from_cents)]
    pub fn from_cents(
        note: impl crate::notes::IntoNote,
        cents: f64,
    ) -> Result<PitchConversion, ValueError> {
        let note = crate::Note::new(note)?.number();
        Self::quantize(note as f64 + cents / 100.0)
    }
    fn quantize(semitones: f64) -> Result<PitchConversion, ValueError> {
        let requested = semitones * STEPS;
        if !requested.is_finite() || requested < 0.0 || requested > MAX_PITCH as f64 {
            return Err(error("pitch outside the MTS frequency range"));
        }
        let pitch = Self(requested.round_ties_even() as u32);
        Ok(PitchConversion {
            pitch,
            error_cents: (pitch.0 as f64 - requested) * 100.0 / STEPS,
        })
    }
    fn bytes(self) -> [u8; 3] {
        [
            self.semitone(),
            (self.fraction() >> 7) as u8,
            (self.fraction() & 127) as u8,
        ]
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc = tuning_doc!(PitchConversion)]
pub struct PitchConversion {
    #[doc = tuning_doc!(PitchConversion.pitch)]
    pub pitch: Pitch,
    #[doc = tuning_doc!(PitchConversion.error_cents)]
    pub error_cents: f64,
}

/// The reserved triplet is preserved rather than converted to a frequency.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TuningValue {
    #[doc = tuning_doc!(Pitch)]
    Pitch(Pitch),
    #[doc = tuning_doc!(NoChange)]
    NoChange,
}
impl TuningValue {
    fn bytes(self) -> [u8; 3] {
        match self {
            Self::Pitch(pitch) => pitch.bytes(),
            Self::NoChange => [127; 3],
        }
    }
    fn decode(bytes: &[u8]) -> Self {
        if bytes == [127; 3] {
            Self::NoChange
        } else {
            Self::Pitch(Pitch(
                (bytes[0] as u32 * 16384) + bytes[1] as u32 * 128 + bytes[2] as u32,
            ))
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = tuning_doc!(TuningTable)]
pub struct TuningTable([TuningValue; 128]);
impl TuningTable {
    #[doc = tuning_doc!(TuningTable.new)]
    pub fn new(values: Vec<TuningValue>) -> Result<Self, ValueError> {
        Ok(Self(values.try_into().map_err(|_| {
            error("table must contain exactly 128 pitches or NoChange values")
        })?))
    }
    #[doc = tuning_doc!(TuningTable.values)]
    pub fn values(&self) -> &[TuningValue; 128] {
        &self.0
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = tuning_doc!(NoteTuning)]
pub struct NoteTuning {
    note: crate::Note,
    pitch: TuningValue,
}
impl NoteTuning {
    #[doc = tuning_doc!(NoteTuning.new)]
    pub fn new(note: impl crate::notes::IntoNote, pitch: TuningValue) -> Result<Self, ValueError> {
        Ok(Self {
            note: crate::Note::new(note)?,
            pitch,
        })
    }
    #[doc = tuning_doc!(NoteTuning.note)]
    pub fn note(&self) -> crate::Note {
        self.note.clone()
    }
    #[doc = tuning_doc!(NoteTuning.pitch)]
    pub fn pitch(&self) -> TuningValue {
        self.pitch
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = tuning_doc!(ScaleOffsets)]
pub struct ScaleOffsets {
    resolution: u8,
    values: [i16; 12],
}
impl ScaleOffsets {
    #[doc = tuning_doc!(ScaleOffsets.new)]
    pub fn new(resolution: i64, values: Vec<i64>) -> Result<Self, ValueError> {
        let bound = match resolution {
            7 => 64,
            14 => 8192,
            _ => return Err(error("resolution must be 7 or 14")),
        };
        let values: [i64; 12] = values
            .try_into()
            .map_err(|_| error("scale must contain exactly 12 offsets, C through B"))?;
        if values
            .iter()
            .any(|value| *value < -bound || *value >= bound)
        {
            return Err(error("scale offset outside its encoding range"));
        }
        Ok(Self {
            resolution: resolution as u8,
            values: values.map(|value| value as i16),
        })
    }
    #[doc = tuning_doc!(ScaleOffsets.resolution)]
    pub fn resolution(&self) -> u8 {
        self.resolution
    }
    #[doc = tuning_doc!(ScaleOffsets.values)]
    pub fn values(&self) -> &[i16; 12] {
        &self.values
    }
    #[doc = tuning_doc!(ScaleOffsets.from_cents)]
    pub fn from_cents(resolution: i64, cents: Vec<f64>) -> Result<ScaleConversion, ValueError> {
        let (step, bound) = match resolution {
            7 => (1.0, 64.0),
            14 => (100.0 / 8192.0, 8192.0),
            _ => return Err(error("resolution must be 7 or 14")),
        };
        if cents.len() != 12 {
            return Err(error("scale must contain exactly 12 offsets"));
        }
        let mut values = Vec::with_capacity(12);
        let mut errors = [0.0; 12];
        for (i, cents) in cents.into_iter().enumerate() {
            let requested = cents / step;
            if !requested.is_finite() || requested < -bound || requested > bound - 1.0 {
                return Err(error("scale offset outside its encoding range"));
            }
            let value = requested.round_ties_even();
            values.push(value as i64);
            errors[i] = value * step - cents;
        }
        Ok(ScaleConversion {
            offsets: Self::new(resolution, values)?,
            error_cents: errors,
        })
    }
    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(24);
        for value in self.values {
            let raw = (value as i32 + if self.resolution == 7 { 64 } else { 8192 }) as u16;
            if self.resolution == 14 {
                out.push((raw >> 7) as u8);
            }
            out.push((raw & 127) as u8);
        }
        out
    }
    fn decode(resolution: u8, data: &[u8]) -> Self {
        let mut values = [0; 12];
        for (i, value) in values.iter_mut().enumerate() {
            *value = if resolution == 7 {
                data[i] as i16 - 64
            } else {
                (data[i * 2] as i16 * 128 + data[i * 2 + 1] as i16) - 8192
            };
        }
        Self { resolution, values }
    }
}
#[derive(Clone, Debug, PartialEq)]
#[doc = tuning_doc!(ScaleConversion)]
pub struct ScaleConversion {
    #[doc = tuning_doc!(ScaleConversion.offsets)]
    pub offsets: ScaleOffsets,
    #[doc = tuning_doc!(ScaleConversion.error_cents)]
    pub error_cents: [f64; 12],
}

#[derive(Clone, Debug)]
#[doc = tuning_doc!(BulkDumpRequest)]
pub struct BulkDumpRequest {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    device_id: u8,
    program: u8,
    bank: Option<u8>,
}
crate::messages::value_metadata!(BulkDumpRequest {
    device_id,
    program,
    bank
});
impl BulkDumpRequest {
    #[doc = tuning_doc!(BulkDumpRequest.new)]
    pub fn new(device_id: i64, program: i64) -> Result<Self, ValueError> {
        Ok(Self {
            metadata: None,
            device_id: range(device_id, 127, "device_id")? as u8,
            program: range(program, 127, "program")? as u8,
            bank: None,
        })
    }
    #[doc = tuning_doc!(BulkDumpRequest.device_id)]
    pub fn device_id(&self) -> u8 {
        self.device_id
    }
    #[doc = tuning_doc!(BulkDumpRequest.program)]
    pub fn program(&self) -> u8 {
        self.program
    }
    #[doc = tuning_doc!(BulkDumpRequest.bank)]
    pub fn bank(&self) -> Option<u8> {
        self.bank
    }
    #[doc = tuning_doc!(with_bank)]
    pub fn with_bank(mut self, bank: i64) -> Result<Self, ValueError> {
        self.bank = Some(range(bank, 127, "bank")? as u8);
        Ok(self)
    }
    #[doc = tuning_doc!(without_bank)]
    pub fn without_bank(mut self) -> Self {
        self.bank = None;
        self
    }
}

#[derive(Clone, Debug)]
#[doc = tuning_doc!(BulkDump)]
pub struct BulkDump {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    device_id: u8,
    program: u8,
    bank: Option<u8>,
    name: String,
    table: Box<TuningTable>,
}
crate::messages::value_metadata!(BulkDump {
    device_id,
    program,
    bank,
    name,
    table
});
impl BulkDump {
    #[doc = tuning_doc!(BulkDump.new)]
    pub fn new(
        device_id: i64,
        program: i64,
        name: String,
        table: TuningTable,
    ) -> Result<Self, ValueError> {
        if !name.is_ascii() || name.len() > 16 {
            return Err(error("tuning name must be at most 16 ASCII characters"));
        }
        Ok(Self {
            metadata: None,
            device_id: range(device_id, 127, "device_id")? as u8,
            program: range(program, 127, "program")? as u8,
            bank: None,
            name: format!("{name:<16}"),
            table: Box::new(table),
        })
    }
    #[doc = tuning_doc!(BulkDump.device_id)]
    pub fn device_id(&self) -> u8 {
        self.device_id
    }
    #[doc = tuning_doc!(BulkDump.program)]
    pub fn program(&self) -> u8 {
        self.program
    }
    #[doc = tuning_doc!(BulkDump.bank)]
    pub fn bank(&self) -> Option<u8> {
        self.bank
    }
    #[doc = tuning_doc!(BulkDump.name)]
    pub fn name(&self) -> &str {
        &self.name
    }
    #[doc = tuning_doc!(BulkDump.table)]
    pub fn table(&self) -> &TuningTable {
        &self.table
    }
    #[doc = tuning_doc!(with_bank)]
    pub fn with_bank(mut self, bank: i64) -> Result<Self, ValueError> {
        self.bank = Some(range(bank, 127, "bank")? as u8);
        Ok(self)
    }
    #[doc = tuning_doc!(without_bank)]
    pub fn without_bank(mut self) -> Self {
        self.bank = None;
        self
    }
}

macro_rules! dumps {
    ($($name:ident {$($extra:ident),*} $value:ident : $ty:ty;)*) => { $(
        #[derive(Clone, Debug)]
        #[doc = tuning_doc!($name)]
        pub struct $name {metadata: Option<std::sync::Arc<crate::messages::Metadata>>, device_id:u8, $($extra:u8,)* program:u8, name:String, $value:$ty}
        crate::messages::value_metadata!($name { device_id, $($extra,)* program, name, $value });
        impl $name {
            #[doc = tuning_doc!(create)]
            pub fn new(device_id:i64, $($extra:i64,)* program:i64, name:String, $value:$ty)->Result<Self,ValueError> {
                if !name.is_ascii() || name.len()>16 {return Err(error("tuning name must be at most 16 ASCII characters"));}
                Ok(Self {metadata: None, device_id:range(device_id,127,"device_id")? as u8,$($extra:range($extra,127,stringify!($extra))? as u8,)* program:range(program,127,"program")? as u8,name:format!("{name:<16}"),$value})
            }
            #[doc = fields_doc!(device_id)]
            pub fn device_id(&self)->u8 {self.device_id}
            $(#[doc = tuning_doc!($extra)] pub fn $extra(&self)->u8 {self.$extra})*
            #[doc = tuning_doc!(program)]
            pub fn program(&self)->u8 {self.program}
            #[doc = tuning_doc!(name)]
            pub fn name(&self)->&str {&self.name}
            #[doc = tuning_doc!($value)]
            pub fn $value(&self)->&$ty {&self.$value}
        }
    )* };
}
dumps! {
    ScaleOctaveDump {bank} offsets:ScaleOffsets;
}
#[derive(Clone, Debug)]
#[doc = tuning_doc!(NoteChange)]
pub struct NoteChange {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    device_id: u8,
    program: u8,
    bank: Option<u8>,
    realtime: bool,
    changes: Box<[NoteTuning]>,
}
impl NoteChange {
    #[doc = tuning_doc!(NoteChange.new)]
    pub fn new(device_id: i64, program: i64, changes: Vec<NoteTuning>) -> Result<Self, ValueError> {
        check_changes(&changes)?;
        Ok(Self {
            metadata: None,
            device_id: range(device_id, 127, "device_id")? as u8,
            program: range(program, 127, "program")? as u8,
            bank: None,
            realtime: true,
            changes: changes.into_boxed_slice(),
        })
    }
    #[doc = tuning_doc!(NoteChange.device_id)]
    pub fn device_id(&self) -> u8 {
        self.device_id
    }
    #[doc = tuning_doc!(NoteChange.program)]
    pub fn program(&self) -> u8 {
        self.program
    }
    #[doc = tuning_doc!(NoteChange.changes)]
    pub fn changes(&self) -> &[NoteTuning] {
        &self.changes
    }
    #[doc = tuning_doc!(NoteChange.bank)]
    pub fn bank(&self) -> Option<u8> {
        self.bank
    }
    #[doc = tuning_doc!(NoteChange.realtime)]
    pub fn realtime(&self) -> bool {
        self.realtime
    }
    #[doc = tuning_doc!(with_bank)]
    pub fn with_bank(mut self, bank: i64) -> Result<Self, ValueError> {
        self.bank = Some(range(bank, 127, "bank")? as u8);
        Ok(self)
    }
    #[doc = tuning_doc!(without_bank)]
    pub fn without_bank(mut self) -> Result<Self, ValueError> {
        if !self.realtime {
            return Err(error("unbanked note changes must be real-time"));
        }
        self.bank = None;
        Ok(self)
    }
    #[doc = tuning_doc!(with_realtime)]
    pub fn with_realtime(mut self, realtime: bool) -> Result<Self, ValueError> {
        if self.bank.is_none() && !realtime {
            return Err(error("unbanked note changes must be real-time"));
        }
        self.realtime = realtime;
        Ok(self)
    }
}
#[derive(Clone, Debug)]
#[doc = tuning_doc!(ScaleOctaveChange)]
pub struct ScaleOctaveChange {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    device_id: u8,
    realtime: bool,
    channels: Box<[u8]>,
    offsets: ScaleOffsets,
}
impl ScaleOctaveChange {
    #[doc = tuning_doc!(ScaleOctaveChange.new)]
    pub fn new(
        device_id: i64,
        realtime: bool,
        channels: Vec<i64>,
        offsets: ScaleOffsets,
    ) -> Result<Self, ValueError> {
        if channels.len() > 16 {
            return Err(error(
                "channels must contain at most 16 distinct channel numbers",
            ));
        }
        let mut selected = Vec::with_capacity(channels.len());
        for channel in channels {
            if !(1..=16).contains(&channel) {
                return Err(error("channels must be in 1..=16"));
            }
            selected.push(channel as u8);
        }
        selected.sort_unstable();
        if selected.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(error("channels must be distinct"));
        }
        Ok(Self {
            metadata: None,
            device_id: range(device_id, 127, "device_id")? as u8,
            realtime,
            channels: selected.into_boxed_slice(),
            offsets,
        })
    }
    #[doc = tuning_doc!(ScaleOctaveChange.device_id)]
    pub fn device_id(&self) -> u8 {
        self.device_id
    }
    #[doc = tuning_doc!(ScaleOctaveChange.realtime)]
    pub fn realtime(&self) -> bool {
        self.realtime
    }
    #[doc = tuning_doc!(ScaleOctaveChange.channels)]
    pub fn channels(&self) -> &[u8] {
        &self.channels
    }
    #[doc = tuning_doc!(ScaleOctaveChange.offsets)]
    pub fn offsets(&self) -> &ScaleOffsets {
        &self.offsets
    }
}

macro_rules! message_types {
    ($($name:ident),*) => {
        #[derive(Clone,Debug,PartialEq,Eq,Hash)]
        #[doc = tuning_doc!(TuningMessage)]
        pub enum TuningMessage {$(#[doc = tuning_doc!($name)] $name($name)),*}
        crate::messages::enum_metadata!(TuningMessage { $($name),* });
        $(
        impl From<$name> for TuningMessage {fn from(value:$name)->Self {Self::$name(value)}}
        impl PrimitiveMessage for $name {fn encode(&self) -> Result<Vec<u8>, crate::messages::ValueError> {TuningMessage::from(self.clone()).encode()}})*
    };
}
message_types!(
    BulkDumpRequest,
    BulkDump,
    ScaleOctaveDump,
    NoteChange,
    ScaleOctaveChange
);
impl PrimitiveMessage for TuningMessage {
    fn encode(&self) -> Result<Vec<u8>, crate::messages::ValueError> {
        let mut payload = Vec::new();
        let mut checksum = false;
        match self {
            Self::BulkDumpRequest(value) => {
                if let Some(bank) = value.bank {
                    payload.extend([126, value.device_id, 8, 3, bank, value.program]);
                } else {
                    payload.extend([126, value.device_id, 8, 0, value.program]);
                }
            }
            Self::BulkDump(value) => {
                if let Some(bank) = value.bank {
                    payload.extend([126, value.device_id, 8, 4, bank, value.program]);
                } else {
                    payload.extend([126, value.device_id, 8, 1, value.program]);
                }
                payload.extend(value.name.bytes());
                push_table(&mut payload, &value.table);
                checksum = true;
            }
            Self::ScaleOctaveDump(value) => {
                payload.extend([
                    126,
                    value.device_id,
                    8,
                    if value.offsets.resolution == 7 { 5 } else { 6 },
                    value.bank,
                    value.program,
                ]);
                payload.extend(value.name.bytes());
                payload.extend(value.offsets.bytes());
                checksum = true;
            }
            Self::NoteChange(value) => {
                let rt = if value.realtime { 127 } else { 126 };
                if let Some(bank) = value.bank {
                    payload.extend([
                        rt,
                        value.device_id,
                        8,
                        7,
                        bank,
                        value.program,
                        value.changes.len() as u8,
                    ]);
                } else {
                    payload.extend([
                        rt,
                        value.device_id,
                        8,
                        2,
                        value.program,
                        value.changes.len() as u8,
                    ]);
                }
                push_changes(&mut payload, &value.changes);
            }
            Self::ScaleOctaveChange(value) => {
                payload.extend([
                    if value.realtime { 127 } else { 126 },
                    value.device_id,
                    8,
                    if value.offsets.resolution == 7 { 8 } else { 9 },
                ]);
                let mask = value
                    .channels
                    .iter()
                    .fold(0u16, |mask, channel| mask | (1u16 << (*channel - 1)));
                payload.extend([
                    (mask >> 14) as u8,
                    ((mask >> 7) & 127) as u8,
                    (mask & 127) as u8,
                ]);
                payload.extend(value.offsets.bytes());
            }
        }
        if checksum {
            payload.push(xor(&payload));
        }
        let mut wire = Vec::with_capacity(payload.len() + 2);
        wire.push(240);
        wire.extend(payload);
        wire.push(247);
        Ok(wire)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = tuning_doc!(ChecksumStatus)]
pub enum ChecksumStatus {
    #[doc = tuning_doc!(NotPresent)]
    NotPresent,
    #[doc = tuning_doc!(Matches)]
    Matches,
    #[doc = tuning_doc!(LegacyMismatch)]
    LegacyMismatch,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = tuning_doc!(Decoded)]
pub struct Decoded {
    #[doc = tuning_doc!(Decoded.message)]
    pub message: TuningMessage,
    #[doc = tuning_doc!(Decoded.checksum)]
    pub checksum: ChecksumStatus,
}
#[doc = tuning_doc!(decode)]
pub fn decode(message: &SysEx) -> Result<Option<Decoded>, ValueError> {
    let p = message.data();
    if p.len() < 3 || !matches!(p[0], 126 | 127) || p[2] != 8 {
        return Ok(None);
    }
    if p.len() < 4 {
        return Err(error("truncated MTS header"));
    }
    let rt = p[0] == 127;
    let id = p[1] as i64;
    let kind = p[3];
    let known = matches!(
        (rt, kind),
        (false, 0 | 1 | 3 | 4 | 5 | 6) | (true, 2) | (_, 7..=9)
    );
    if !known {
        return Ok(None);
    }
    let mut checksum = ChecksumStatus::NotPresent;
    let message = match kind {
        0 => {
            length(p, 5)?;
            BulkDumpRequest::new(id, p[4] as i64)?.into()
        }
        3 => {
            length(p, 6)?;
            BulkDumpRequest::new(id, p[5] as i64)?
                .with_bank(p[4] as i64)?
                .into()
        }
        1 | 4 | 5 | 6 => {
            let header = if kind == 1 { 5 } else { 6 };
            let size = match kind {
                1 | 4 => 384,
                5 => 12,
                _ => 24,
            };
            length(p, header + 16 + size + 1)?;
            checksum = if xor(p) == 0 {
                ChecksumStatus::Matches
            } else if kind == 1 {
                ChecksumStatus::LegacyMismatch
            } else {
                return Err(error("invalid MTS dump checksum"));
            };
            let name = String::from_utf8(p[header..header + 16].to_vec())
                .map_err(|_| error("invalid ASCII name"))?;
            let data = &p[header + 16..p.len() - 1];
            match kind {
                1 => BulkDump::new(id, p[4] as i64, name, decode_table(data))?.into(),
                4 => BulkDump::new(id, p[5] as i64, name, decode_table(data))?
                    .with_bank(p[4] as i64)?
                    .into(),
                _ => ScaleOctaveDump::new(
                    id,
                    p[4] as i64,
                    p[5] as i64,
                    name,
                    ScaleOffsets::decode(if kind == 5 { 7 } else { 14 }, data),
                )?
                .into(),
            }
        }
        2 | 7 => {
            let header = if kind == 2 { 6 } else { 7 };
            if p.len() < header {
                return Err(error("truncated single-note tuning header"));
            }
            let count = p[header - 1] as usize;
            length(p, header + count * 4)?;
            let changes = p[header..]
                .chunks_exact(4)
                .map(|entry| NoteTuning::new(entry[0], TuningValue::decode(&entry[1..])))
                .collect::<Result<Vec<_>, _>>()?;
            if kind == 2 {
                NoteChange::new(id, p[4] as i64, changes)?.into()
            } else {
                NoteChange::new(id, p[5] as i64, changes)?
                    .with_bank(p[4] as i64)?
                    .with_realtime(rt)?
                    .into()
            }
        }
        _ => {
            let resolution = if kind == 8 { 7 } else { 14 };
            length(p, 7 + if resolution == 7 { 12 } else { 24 })?;
            if p[4] & 124 != 0 {
                return Err(error("reserved scale channel bits must be zero"));
            }
            let mask = (p[4] as u16) << 14 | (p[5] as u16) << 7 | p[6] as u16;
            let channels = (1..=16)
                .filter(|channel| mask & (1 << (*channel - 1)) != 0)
                .collect();
            ScaleOctaveChange::new(id, rt, channels, ScaleOffsets::decode(resolution, &p[7..]))?
                .into()
        }
    };
    Ok(Some(Decoded { message, checksum }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = tuning_doc!(RequestStatus)]
pub enum RequestStatus {
    #[doc = tuning_doc!(Pending)]
    Pending,
    #[doc = tuning_doc!(Completed)]
    Completed,
    #[doc = tuning_doc!(TimedOut)]
    TimedOut,
    #[doc = tuning_doc!(Cancelled)]
    Cancelled,
}
#[derive(Clone, Debug)]
#[doc = tuning_doc!(ReplyTracker)]
pub struct ReplyTracker {
    device_id: u8,
    bank: Option<u8>,
    program: u8,
    deadline_ns: u64,
    last_ns: u64,
    status: RequestStatus,
}
impl ReplyTracker {
    #[doc = tuning_doc!(ReplyTracker.new)]
    pub fn new(request: &TuningMessage, now_ns: u64, timeout_ns: u64) -> Result<Self, ValueError> {
        let (device_id, bank, program) = match request {
            TuningMessage::BulkDumpRequest(value) => (value.device_id, value.bank, value.program),
            _ => return Err(error("tracker requires a dump request")),
        };
        if device_id == 127 {
            return Err(error(
                "reply tracking requires a specific device_id, not broadcast",
            ));
        }
        if timeout_ns == 0 {
            return Err(error("timeout_ns must be positive"));
        }
        let deadline_ns = now_ns
            .checked_add(timeout_ns)
            .ok_or_else(|| error("deadline exceeds u64 nanoseconds"))?;
        Ok(Self {
            device_id,
            bank,
            program,
            deadline_ns,
            last_ns: now_ns,
            status: RequestStatus::Pending,
        })
    }
    #[doc = tuning_doc!(ReplyTracker.status)]
    pub fn status(&self) -> RequestStatus {
        self.status
    }
    #[doc = tuning_doc!(ReplyTracker.deadline_ns)]
    pub fn deadline_ns(&self) -> u64 {
        self.deadline_ns
    }
    #[doc = tuning_doc!(ReplyTracker.poll)]
    pub fn poll(&mut self, now_ns: u64) -> Result<RequestStatus, ValueError> {
        if now_ns < self.last_ns {
            return Err(error("now_ns must not move backwards"));
        }
        self.last_ns = now_ns;
        if self.status == RequestStatus::Pending && now_ns >= self.deadline_ns {
            self.status = RequestStatus::TimedOut;
        }
        Ok(self.status)
    }
    #[doc = tuning_doc!(ReplyTracker.cancel)]
    pub fn cancel(&mut self) -> RequestStatus {
        if self.status == RequestStatus::Pending {
            self.status = RequestStatus::Cancelled;
        }
        self.status
    }
    #[doc = tuning_doc!(ReplyTracker.observe)]
    pub fn observe(&mut self, message: &TuningMessage, now_ns: u64) -> Result<bool, ValueError> {
        if self.poll(now_ns)? != RequestStatus::Pending {
            return Ok(false);
        }
        let matches = match message {
            TuningMessage::BulkDump(value) => {
                self.bank == value.bank
                    && value.device_id == self.device_id
                    && value.program == self.program
            }
            TuningMessage::ScaleOctaveDump(value) => {
                self.bank == Some(value.bank)
                    && value.device_id == self.device_id
                    && value.program == self.program
            }
            _ => false,
        };
        if matches {
            self.status = RequestStatus::Completed;
        }
        Ok(matches)
    }
}
fn error(message: &str) -> ValueError {
    ValueError(message.into())
}
fn range(value: i64, max: i64, name: &str) -> Result<u32, ValueError> {
    if !(0..=max).contains(&value) {
        Err(ValueError(format!("{name} must be in 0..={max}")))
    } else {
        Ok(value as u32)
    }
}
fn length(data: &[u8], expected: usize) -> Result<(), ValueError> {
    if data.len() != expected {
        Err(error("incorrect MTS message length"))
    } else {
        Ok(())
    }
}
fn xor(data: &[u8]) -> u8 {
    data.iter().fold(0, |sum, byte| sum ^ byte) & 127
}
fn check_changes(changes: &[NoteTuning]) -> Result<(), ValueError> {
    if changes.len() > 127 {
        Err(error("changes must contain at most 127 entries"))
    } else {
        Ok(())
    }
}
fn check_selection(changes: &[NoteTuning]) -> Result<(), ValueError> {
    if !(1..=128).contains(&changes.len()) {
        return Err(error("select between one and 128 MIDI keys"));
    }
    let mut seen = [false; 128];
    for change in changes {
        if std::mem::replace(&mut seen[change.note.number() as usize], true) {
            return Err(error("selected MIDI keys must be distinct"));
        }
    }
    Ok(())
}
fn push_table(out: &mut Vec<u8>, table: &TuningTable) {
    for pitch in table.0 {
        out.extend(pitch.bytes());
    }
}
fn push_changes(out: &mut Vec<u8>, changes: &[NoteTuning]) {
    for change in changes {
        out.push(change.note.number());
        out.extend(change.pitch.bytes());
    }
}
fn decode_table(data: &[u8]) -> TuningTable {
    let mut values = [TuningValue::NoChange; 128];
    for (value, data) in values.iter_mut().zip(data.chunks_exact(3)) {
        *value = TuningValue::decode(data);
    }
    TuningTable(values)
}

crate::messages::value_metadata!(NoteChange {
    device_id,
    bank,
    program,
    realtime,
    changes
});

crate::messages::value_metadata!(ScaleOctaveChange {
    device_id,
    realtime,
    channels,
    offsets
});

#[derive(Clone, Debug)]
#[doc = tuning_doc!(QueryReport)]
pub struct QueryReport {
    #[doc = tuning_doc!(QueryReport.status)]
    pub status: &'static str,
    #[doc = tuning_doc!(QueryReport.request_sent)]
    pub request_sent: bool,
    #[doc = tuning_doc!(QueryReport.uncertain_send)]
    pub uncertain_send: bool,
    #[doc = tuning_doc!(QueryReport.ignored_events)]
    pub ignored_events: u64,
    #[doc = tuning_doc!(QueryReport.deadline_ns)]
    pub deadline_ns: Option<u64>,
    #[doc = tuning_doc!(QueryReport.reply)]
    pub reply: Option<SysEx>,
    #[doc = tuning_doc!(QueryReport.decoded)]
    pub decoded: Option<Decoded>,
    #[doc = tuning_doc!(QueryReport.reason)]
    pub reason: Option<String>,
}
#[doc = tuning_doc!(Query)]
pub struct Query {
    request: TuningMessage,
    stream: String,
    timeout_ns: u64,
    tracker: Option<ReplyTracker>,
    report: QueryReport,
}
impl Query {
    #[doc = tuning_doc!(Query.new)]
    pub fn new(
        request: TuningMessage,
        stream: String,
        timeout_ns: u64,
    ) -> Result<Self, ValueError> {
        if stream.is_empty() {
            return Err(invalid("query requires an input stream"));
        }
        ReplyTracker::new(&request, 0, timeout_ns)?;
        Ok(Self {
            request,
            stream,
            timeout_ns,
            tracker: None,
            report: QueryReport {
                status: "ready",
                request_sent: false,
                uncertain_send: false,
                ignored_events: 0,
                deadline_ns: None,
                reply: None,
                decoded: None,
                reason: None,
            },
        })
    }
    #[doc = tuning_doc!(Query.prepare)]
    pub fn prepare(&mut self, now_ns: u64) -> Result<SysEx, ValueError> {
        if self.report.status != "ready" {
            return Err(invalid("query must be fresh"));
        }
        let tracker = ReplyTracker::new(&self.request, now_ns, self.timeout_ns)?;
        self.report.deadline_ns = Some(tracker.deadline_ns());
        self.tracker = Some(tracker);
        self.report.status = "sending";
        let wire = self.request.encode().expect("validated system message");
        SysEx::new(wire[1..wire.len() - 1].to_vec())
    }
    #[doc = tuning_doc!(Query.confirm)]
    pub fn confirm(&mut self, now_ns: u64) -> Result<(), ValueError> {
        if self.report.status != "sending" {
            return Err(invalid("no query send is pending"));
        }
        // Validate time before recording the known whole-message handoff.
        let status = self.tracker.as_mut().expect("started query").poll(now_ns)?;
        self.report.request_sent = true;
        self.report.status = "waiting";
        if status == RequestStatus::TimedOut {
            self.finish("timed_out", "query deadline expired during send");
        }
        Ok(())
    }
    #[doc = tuning_doc!(Query.poll)]
    pub fn poll(&mut self, now_ns: u64) -> Result<(), ValueError> {
        if !matches!(self.report.status, "sending" | "waiting") {
            return Err(invalid("query is not active"));
        }
        if self.tracker.as_mut().expect("started query").poll(now_ns)? == RequestStatus::TimedOut {
            self.finish("timed_out", "query deadline expired");
        }
        Ok(())
    }
    #[doc = tuning_doc!(Query.feed)]
    pub fn feed<'a>(
        &mut self,
        item: impl Into<InputItemRef<'a>>,
        now_ns: u64,
    ) -> Result<(), ValueError> {
        if self.report.status != "waiting" {
            return Err(invalid("query must have a confirmed send before receiving"));
        }
        self.poll(now_ns)?;
        if self.report.status != "waiting" {
            return Ok(());
        }
        let event = match item.into() {
            InputItemRef::Diagnostic(d) => {
                self.fail(&format!("input diagnostic {:?}: {}", d.kind, d.reason));
                return Ok(());
            }
            InputItemRef::Message(e) => e,
        };
        if !crate::events::source_matches(&self.stream, event.stream()) {
            self.fail("query received an unrelated source");
            return Ok(());
        }
        match event {
            Payload::Message(AnyMessage::SysEx(raw)) => {
                let decoded = match tuning::decode(raw) {
                    Ok(v) => v,
                    Err(e) => {
                        self.fail(&e.to_string());
                        return Ok(());
                    }
                };
                if let Some(decoded) = decoded {
                    if self
                        .tracker
                        .as_mut()
                        .expect("started query")
                        .observe(&decoded.message, now_ns)?
                    {
                        self.report.reply = Some(raw.clone());
                        self.report.decoded = Some(decoded);
                        self.report.status = "completed";
                        return Ok(());
                    }
                }
            }
            Payload::Message(_) => {}
            _ => {
                self.fail("query requires MIDI 1 byte events");
                return Ok(());
            }
        }
        self.report.ignored_events = self
            .report
            .ignored_events
            .checked_add(1)
            .ok_or_else(|| invalid("query ignored-event count exhausted"))?;
        Ok(())
    }
    #[doc = tuning_doc!(Query.fail)]
    pub fn fail(&mut self, reason: &str) {
        if matches!(self.report.status, "ready" | "sending" | "waiting") {
            self.finish("failed", reason);
        }
    }
    #[doc = tuning_doc!(Query.cancel)]
    pub fn cancel(&mut self, reason: &str) {
        if matches!(self.report.status, "ready" | "sending" | "waiting") {
            self.finish("cancelled", reason);
        }
    }
    #[doc = tuning_doc!(Query.snapshot)]
    pub fn snapshot(&self) -> QueryReport {
        self.report.clone()
    }
    #[doc = tuning_doc!(Query.check_receiver_stream)]
    pub fn check_receiver_stream(&self, receiver_stream: &str) -> midi::Result<()> {
        use crate::events::source_matches;

        if receiver_stream.is_empty()
            || !(source_matches(&self.stream, Some(receiver_stream))
                || source_matches(receiver_stream, Some(&self.stream)))
        {
            return Err(drivers::invalid(
                "query stream is incompatible with the receiver stream",
            ));
        }
        Ok(())
    }
    #[doc = tuning_doc!(Query.write)]
    pub fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        let reply = self
            .report
            .reply
            .as_ref()
            .filter(|_| self.report.status == "completed")
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "only a completed query can be exported",
                )
            })?;
        crate::files::syx::write(writer, reply)?;
        writer.flush()
    }
    fn finish(&mut self, status: &'static str, reason: &str) {
        self.report.uncertain_send = self.report.status == "sending";
        self.report.status = status;
        self.report.reason = Some(reason.chars().take(1024).collect());
    }
}
fn invalid(reason: &str) -> ValueError {
    ValueError(reason.into())
}

#[doc = tuning_doc!(query)]
pub fn query(
    query: &mut Query,
    receiver: &mut impl crate::drivers::StreamReceiver,
    output: &mut impl Sender,
    cancel: Option<&Cancellation>,
) -> midi::Result<QueryReport> {
    if query.snapshot().status != "ready" {
        return Err(drivers::invalid("query must be fresh"));
    }
    query.check_receiver_stream(receiver.input_stream()?)?;
    query_with(
        query,
        receiver,
        output,
        &mut MonotonicClock::default(),
        cancel.unwrap_or(&Cancellation::default()),
    )
}
#[doc = tuning_doc!(query_with)]
pub fn query_with(
    query: &mut Query,
    receiver: &mut impl Receiver,
    output: &mut impl Sender,
    clock: &mut impl PlaybackClock,
    cancel: &Cancellation,
) -> midi::Result<QueryReport> {
    if query.snapshot().status != "ready" {
        return Err(drivers::invalid("query must be fresh"));
    }
    while matches!(query.snapshot().status, "ready" | "waiting") {
        if cancel.cancelled() {
            query.cancel("cancelled by caller");
            break;
        }
        if let Err(error) = receiver.check() {
            if drivers::interrupted(&error) {
                query.cancel("interrupted");
            } else {
                query.fail(&error.to_string());
            }
            break;
        }
        if query.snapshot().status == "ready" {
            let request = query.prepare(clock.now_ns())?;
            match output.send(crate::events::Payload::Message(
                crate::messages::AnyMessage::SysEx(request),
            )) {
                Ok(()) => query.confirm(clock.now_ns())?,
                Err(error) if drivers::interrupted(&error) => query.cancel("interrupted"),
                Err(error) => query.fail(&error.to_string()),
            }
            continue;
        }
        query.poll(clock.now_ns())?;
        let report = query.snapshot();
        if report.status != "waiting" {
            break;
        }
        let wait = drivers::remaining(clock, report.deadline_ns.expect("waiting query deadline"));
        match receiver.receive(wait) {
            Ok(item) => {
                if let Err(error) = receiver.check() {
                    if drivers::interrupted(&error) {
                        query.cancel("interrupted");
                    } else {
                        query.fail(&error.to_string());
                    }
                    break;
                }
                if cancel.cancelled() {
                    query.cancel("cancelled by caller");
                    break;
                }
                if let Some(item) = item {
                    query.feed(&item, clock.now_ns())?;
                }
            }
            Err(error) if drivers::interrupted(&error) => query.cancel("interrupted"),
            Err(error) => query.fail(&error.to_string()),
        }
    }
    Ok(query.snapshot())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::tests::{Clock, Input, Output};
    use crate::tuning::BulkDumpRequest;
    fn query() -> Query {
        Query::new(BulkDumpRequest::new(1, 2).unwrap().into(), "s".into(), 1000).unwrap()
    }
    #[test]
    fn query_sends_once_times_out_and_retains_uncertain_failure() {
        let mut clock = Clock::default();
        let mut input = Input {
            clock: clock.clone(),
            items: [].into(),
            lost: false,
        };
        let mut output = Output {
            clock: clock.clone(),
            sent: vec![],
            fail_at: None,
        };
        let report = query_with(
            &mut query(),
            &mut input,
            &mut output,
            &mut clock,
            &Cancellation::default(),
        )
        .unwrap();
        assert_eq!(report.status, "timed_out");
        assert!(report.request_sent);
        assert_eq!(output.sent.len(), 1);
        output.fail_at = Some(1);
        let report = query_with(
            &mut query(),
            &mut input,
            &mut output,
            &mut clock,
            &Cancellation::default(),
        )
        .unwrap();
        assert_eq!(report.status, "failed");
        assert!(report.uncertain_send);
        assert!(!report.request_sent);
        input.lost = true;
        let report = query_with(
            &mut query(),
            &mut input,
            &mut output,
            &mut clock,
            &Cancellation::default(),
        )
        .unwrap();
        assert!(!report.uncertain_send);
        assert_eq!(output.sent.len(), 1);
    }
}
