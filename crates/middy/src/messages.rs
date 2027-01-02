use crate::notes::{IntoNote, Note};
#[doc(hidden)]
pub use crate::sequence::{bend_value, schedule_notes, ResolvedNote};
pub use crate::sequence::{Beats, Chord, MusicalDuration, Rest, TimedNote};
use std::error::Error;
use std::fmt;

/// Optional provenance. It does not affect message equality, hashing or encoding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Metadata {
    #[doc = messages_doc!(port)]
    pub port: Option<std::sync::Arc<crate::events::PortInfo>>,
    #[doc = fields_doc!(timestamp)]
    pub timestamp: Option<crate::events::Timestamp>,
    /// Shared source identity. Convert owned strings with `.into()`.
    pub stream: Option<std::sync::Arc<str>>,
    #[doc = messages_doc!(span)]
    pub span: Option<crate::events::SourceSpan>,
}
impl Metadata {
    #[doc = messages_doc!(validate)]
    pub fn validate(&self) -> Result<(), ValueError> {
        if self.port.as_ref().is_some_and(|p| p.identity.is_empty()) {
            return Err(ValueError("empty port identity".into()));
        }
        if self.stream.as_ref().is_some_and(|s| s.is_empty()) {
            return Err(ValueError("empty source identity".into()));
        }
        if self
            .timestamp
            .as_ref()
            .is_some_and(|t| t.clock.mode() == Some(crate::transport::TimestampMode::Off))
        {
            return Err(ValueError("disabled clock cannot have a timestamp".into()));
        }
        if let Some(span) = &self.span {
            span.validate(self.timestamp.as_ref())
                .map_err(|e| ValueError(e.to_string()))?;
        }
        Ok(())
    }
}

#[doc = messages_doc!(Message)]
pub trait Message: fmt::Debug {
    #[doc = messages_doc!(metadata)]
    fn metadata(&self) -> Option<&Metadata>;
    #[doc = messages_doc!(with_metadata)]
    fn with_metadata(self, metadata: Metadata) -> Result<Self, ValueError>
    where
        Self: Sized;
    #[doc = messages_doc!(without_metadata)]
    fn without_metadata(self) -> Self
    where
        Self: Sized;

    #[doc = messages_doc!(Message.transpose)]
    fn transpose(self, semitones: i64) -> Option<Self>
    where
        Self: Sized,
    {
        self.transpose_with(semitones, crate::NoteOverflow::Drop)
            .expect("drop cannot fail")
    }

    #[doc = notes_doc!(NoteOverflow)]
    fn transpose_with(
        self,
        _semitones: i64,
        _options: impl Into<crate::TransposeOptions>,
    ) -> Result<Option<Self>, crate::NoteRangeError>
    where
        Self: Sized,
    {
        Ok(Some(self))
    }

    #[doc = messages_doc!(Message.timestamp)]
    fn timestamp(&self) -> Option<&crate::events::Timestamp> {
        self.metadata().and_then(|m| m.timestamp.as_ref())
    }
    #[doc = messages_doc!(Message.port)]
    fn port(&self) -> Option<&crate::events::PortInfo> {
        self.metadata().and_then(|m| m.port.as_deref())
    }
    #[doc = messages_doc!(with_port)]
    fn with_port(
        self,
        port: impl Into<std::sync::Arc<crate::events::PortInfo>>,
    ) -> Result<Self, ValueError>
    where
        Self: Sized,
    {
        let mut metadata = self.metadata().cloned().unwrap_or_default();
        metadata.port = Some(port.into());
        self.with_metadata(metadata)
    }
    #[doc = messages_doc!(Message.stream)]
    fn stream(&self) -> Option<&str> {
        self.metadata().and_then(|m| m.stream.as_deref())
    }
    #[doc = messages_doc!(Message.span)]
    fn span(&self) -> Option<&crate::events::SourceSpan> {
        self.metadata().and_then(|m| m.span.as_ref())
    }
    #[doc = messages_doc!(with_timestamp)]
    fn with_timestamp(self, timestamp: crate::events::Timestamp) -> Result<Self, ValueError>
    where
        Self: Sized,
    {
        let mut metadata = self.metadata().cloned().unwrap_or_default();
        metadata.timestamp = Some(timestamp);
        self.with_metadata(metadata)
    }
    #[doc = messages_doc!(with_stream)]
    fn with_stream(self, source: impl Into<String>) -> Result<Self, ValueError>
    where
        Self: Sized,
    {
        let mut metadata = self.metadata().cloned().unwrap_or_default();
        metadata.stream = Some(source.into().into());
        self.with_metadata(metadata)
    }
    #[doc = messages_doc!(with_span)]
    fn with_span(self, span: crate::events::SourceSpan) -> Result<Self, ValueError>
    where
        Self: Sized,
    {
        let mut metadata = self.metadata().cloned().unwrap_or_default();
        metadata.span = Some(span);
        self.with_metadata(metadata)
    }
}

macro_rules! transpose_methods {
    (@inherent; @field $field:ident) => {
        #[doc = messages_doc!(transpose)]
        pub fn transpose(self, semitones: i64) -> Option<Self> {
            crate::messages::Message::transpose(self, semitones)
        }
        #[doc = notes_doc!(NoteOverflow)]
        pub fn transpose_with(mut self, semitones: i64, options: impl Into<crate::TransposeOptions>) -> Result<Option<Self>, crate::NoteRangeError> {
            let Some(shifted) = self.$field.transpose_with(semitones, options)? else {
                return Ok(None);
            };
            self.$field = shifted;
            Ok(Some(self))
        }
    };
    (@trait; @field $field:ident) => {
        fn transpose_with(self, semitones: i64, options: impl Into<crate::TransposeOptions>) -> Result<Option<Self>, crate::NoteRangeError> {
            Self::transpose_with(self, semitones, options)
        }
    };
    (@$kind:ident; note $(, $rest:ident)*) => {
        crate::messages::transpose_methods!(@$kind; @field note);
    };
    (@$kind:ident; message $(, $rest:ident)*) => {
        crate::messages::transpose_methods!(@$kind; @field message);
    };
    (@$kind:ident; $field:ident $(, $rest:ident)*) => {
        crate::messages::transpose_methods!(@$kind; $($rest),*);
    };
    (@$kind:ident;) => {};
}
pub(crate) use transpose_methods;

macro_rules! value_metadata {
    ($name:ident { $($field:ident),* $(,)? }) => {
        impl $name {
            crate::messages::transpose_methods!(@inherent; $($field),*);
        }
        impl crate::messages::Message for $name {
            crate::messages::transpose_methods!(@trait; $($field),*);
            fn metadata(&self) -> Option<&crate::messages::Metadata> { self.metadata.as_deref() }
            fn with_metadata(mut self, metadata: crate::messages::Metadata) -> Result<Self, crate::messages::ValueError> {
                metadata.validate()?;
                self.metadata = Some(std::sync::Arc::new(metadata));
                Ok(self)
            }
            fn without_metadata(mut self) -> Self { self.metadata = None; self }
        }
        impl PartialEq for $name {
            fn eq(&self, _other: &Self) -> bool { true $(&& self.$field == _other.$field)* }
        }
        impl Eq for $name {}
        impl std::hash::Hash for $name {
            fn hash<H: std::hash::Hasher>(&self, _state: &mut H) {
                $(std::hash::Hash::hash(&self.$field, _state);)*
            }
        }
    };
}
pub(crate) use value_metadata;

macro_rules! enum_metadata {
    ($name:ident { $($variant:ident),* $(,)? }) => {
        impl crate::messages::Message for $name {
            fn transpose_with(self, semitones: i64, options: impl Into<crate::TransposeOptions>) -> Result<Option<Self>, crate::NoteRangeError> {
                match self { $(Self::$variant(v) => Ok(crate::messages::Message::transpose_with(v, semitones, options)?.map(Self::$variant))),* }
            }
            fn metadata(&self) -> Option<&crate::messages::Metadata> {
                match self { $(Self::$variant(v) => crate::messages::Message::metadata(v)),* }
            }
            fn with_metadata(self, metadata: crate::messages::Metadata) -> Result<Self, crate::messages::ValueError> {
                match self { $(Self::$variant(v) => Ok(Self::$variant(crate::messages::Message::with_metadata(v, metadata)?))),* }
            }
            fn without_metadata(self) -> Self {
                match self { $(Self::$variant(v) => Self::$variant(crate::messages::Message::without_metadata(v))),* }
            }
        }
    };
}
pub(crate) use enum_metadata;

#[doc = messages_doc!(PrimitiveMessage)]
pub trait PrimitiveMessage: Message {
    /// Encode one complete message, always including its status byte.
    /// Returns an error when a channel message still has an unassigned channel.
    fn encode(&self) -> Result<Vec<u8>, ValueError>;
}

#[doc = messages_doc!(Command)]
pub trait Command: Message {
    #[doc = midi1_doc!(expand)]
    fn expand(&self) -> Result<Vec<AnyMessage>, ValueError>;
}

pub(crate) fn require_ungrouped(group: Option<u8>) -> Result<(), ValueError> {
    if group.is_some() {
        return Err(ValueError(
            "remove the group explicitly before byte encoding".into(),
        ));
    }
    Ok(())
}

macro_rules! group_methods {
    () => {
        #[doc = fields_doc!(group)]
        pub fn group(&self) -> Option<u8> {
            self.group
        }
        #[doc = fields_doc!(with_group)]
        pub fn with_group(mut self, group: i64) -> Result<Self, crate::messages::ValueError> {
            self.group = Some(crate::messages::checked_group(group)?);
            Ok(self)
        }
        #[doc = messages_doc!(without_group)]
        pub fn without_group(mut self) -> Result<Self, crate::messages::ValueError> {
            self.group = None;
            Ok(self)
        }
    };
}
pub(crate) use group_methods;
pub(crate) fn checked_group(group: i64) -> Result<u8, ValueError> {
    Ok(bounded(group, "group", 1, 16)? as u8)
}

#[derive(Clone, Debug)]
#[doc = messages_doc!(ParameterSet)]
pub struct ParameterSet {
    metadata: Option<std::sync::Arc<Metadata>>,
    group: Option<u8>,
    channel: Option<u8>,
    parameter: u16,
    value: u16,
    resolution: u8,
    family: crate::controls::ParameterFamily,
}
value_metadata!(ParameterSet {
    group,
    channel,
    parameter,
    value,
    resolution,
    family
});
impl ParameterSet {
    group_methods!();
    #[doc = messages_doc!(ParameterSet.new)]
    pub fn new(parameter: i64, value: i64) -> Result<Self, ValueError> {
        validate_resolution(value, 14)?;
        Ok(Self {
            metadata: None,
            group: None,
            channel: None,
            parameter: bounded(parameter, "parameter", 0, 16382)? as u16,
            value: value as u16,
            resolution: 14,
            family: crate::controls::ParameterFamily::Rpn,
        })
    }
    #[doc = messages_doc!(ParameterSet.parameter)]
    pub fn parameter(&self) -> u16 {
        self.parameter
    }
    #[doc = messages_doc!(ParameterSet.value)]
    pub fn value(&self) -> u16 {
        self.value
    }
    #[doc = messages_doc!(ParameterSet.resolution)]
    pub fn resolution(&self) -> u8 {
        self.resolution
    }
    #[doc = messages_doc!(ParameterSet.family)]
    pub fn family(&self) -> crate::controls::ParameterFamily {
        self.family
    }
    #[doc = messages_doc!(ParameterSet.channel)]
    pub fn channel(&self) -> Option<u8> {
        self.channel
    }
    #[doc = messages_doc!(with_parameter)]
    pub fn with_parameter(mut self, parameter: i64) -> Result<Self, ValueError> {
        let maximum = if self.family == crate::controls::ParameterFamily::Rpn {
            16382
        } else {
            16383
        };
        self.parameter = bounded(parameter, "parameter", 0, maximum)? as u16;
        Ok(self)
    }
    #[doc = messages_doc!(with_value)]
    pub fn with_value(mut self, value: i64) -> Result<Self, ValueError> {
        validate_resolution(value, self.resolution.into())?;
        self.value = value as u16;
        Ok(self)
    }
    #[doc = messages_doc!(with_resolution)]
    pub fn with_resolution(mut self, resolution: i64) -> Result<Self, ValueError> {
        validate_resolution(self.value.into(), resolution)?;
        self.resolution = resolution as u8;
        Ok(self)
    }
    #[doc = messages_doc!(with_family)]
    pub fn with_family(
        mut self,
        family: crate::controls::ParameterFamily,
    ) -> Result<Self, ValueError> {
        self.family = family;
        let parameter = self.parameter;
        self.with_parameter(parameter.into())
    }
    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(mut self, channel: i64) -> Result<Self, ValueError> {
        self.channel = Some(bounded(channel, "channel", 1, 16)? as u8);
        Ok(self)
    }
    #[doc = messages_doc!(without_channel)]
    pub fn without_channel(mut self) -> Self {
        self.channel = None;
        self
    }
    pub(crate) fn resolved_channel(&self) -> Result<u8, ValueError> {
        self.channel
            .ok_or_else(|| ValueError("message channel is unassigned".into()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ChannelFormat {
    Midi1 { group: Option<u8> },
    Midi2 { group: u8 },
}

macro_rules! argument {
    (note) => { impl IntoNote };
    ($field:ident) => { i64 };
}
macro_rules! checked_field {
    (note, $ty:ty, $value:expr, $lo:expr, $hi:expr) => {
        Note::new($value)?
    };
    ($field:ident, $ty:ty, $value:expr, $lo:expr, $hi:expr) => {
        bounded($value, stringify!($field), $lo, $hi)? as $ty
    };
}
macro_rules! channel_values {
    ($($name:ident($($arg:ident),*) {
        $($field:ident: $ty:ty => $setter:ident = ($low1:expr, $high1:expr, $low2:expr, $high2:expr) => ($initial1:expr, $initial2:expr)),*
    } { $($extra:ident: $ety:ty => $esetter:ident = $max:expr),* };)*) => {$(
        #[derive(Clone, Debug)]
        #[doc = messages_doc!($name)]
        pub struct $name { metadata: Option<std::sync::Arc<Metadata>>, format: ChannelFormat, channel: Option<std::num::NonZeroU8>, $($field: $ty,)* $($extra: $ety,)* }
        value_metadata!($name { format, channel, $($field,)* $($extra,)* });
        impl $name {
            #[doc = messages_doc!(create)]
            pub fn new($($arg: impl IntoNote),*) -> Result<Self, ValueError> {
                Ok(Self { metadata: None, format: ChannelFormat::Midi1 { group: None }, channel: None,
                    $($field: checked_field!($field,$ty,$initial1,$low1,$high1),)* $($extra: 0,)* })
            }
            #[doc = messages_doc!(new_midi2)]
            pub fn new_midi2($($arg: impl IntoNote),*) -> Result<Self, ValueError> {
                Ok(Self { metadata: None, format: ChannelFormat::Midi2 { group: 1 }, channel: None,
                    $($field: checked_field!($field,$ty,$initial2,$low2,$high2),)* $($extra: 0,)* })
            }
            #[doc = fields_doc!(version)]
            pub fn version(&self) -> u8 { match self.format { ChannelFormat::Midi1 { .. } => 1, ChannelFormat::Midi2 { .. } => 2 } }
            #[doc = fields_doc!(group)]
            pub fn group(&self) -> Option<u8> { match self.format { ChannelFormat::Midi1 { group } => group, ChannelFormat::Midi2 { group } => Some(group) } }
            #[doc = fields_doc!(with_group)]
            pub fn with_group(mut self, group: i64) -> Result<Self, ValueError> {
                let group = bounded(group, "group", 1, 16)? as u8;
                self.format = match self.format { ChannelFormat::Midi1 { .. } => ChannelFormat::Midi1 { group: Some(group) }, ChannelFormat::Midi2 { .. } => ChannelFormat::Midi2 { group } }; Ok(self)
            }
            #[doc = messages_doc!(without_group)]
            pub fn without_group(mut self) -> Result<Self, ValueError> {
                if self.version() != 1 { return Err(ValueError("MIDI 2 requires a group".into())); }
                self.format = ChannelFormat::Midi1 { group: None }; Ok(self)
            }
            #[doc = fields_doc!(channel)]
            pub fn channel(&self) -> Option<u8> { self.channel.map(std::num::NonZeroU8::get) }
            #[doc = fields_doc!(with_channel)]
            pub fn with_channel(mut self, channel: i64) -> Result<Self, ValueError> {
                self.channel = std::num::NonZeroU8::new(bounded(channel, "channel", 1, 16)? as u8); Ok(self)
            }
            #[doc = messages_doc!(without_channel)]
            pub fn without_channel(mut self) -> Self { self.channel = None; self }
            pub(crate) fn resolved_channel(&self) -> Result<u8, ValueError> {
                self.channel().ok_or_else(|| ValueError("message channel is unassigned".into()))
            }
            pub(crate) fn midi1_channel(&self) -> Result<u8, ValueError> {
                if self.version() != 1 { return Err(ValueError("MIDI 2 requires UMP encoding; convert explicitly for MIDI 1".into())); }
                require_ungrouped(self.group())?;
                self.resolved_channel()
            }
            $(#[doc = messages_doc!($field)] pub fn $field(&self) -> $ty { self.$field.clone() }
            #[doc = messages_doc!(with_field)]
            pub fn $setter(mut self, value: argument!($field)) -> Result<Self, ValueError> {
                self.$field = checked_field!($field,$ty,value,if self.version()==1 {$low1} else {$low2},if self.version()==1 {$high1} else {$high2}); Ok(self)
            })*
            $(#[doc = messages_doc!($extra)] pub fn $extra(&self) -> Option<$ety> { (self.version() == 2).then_some(self.$extra) }
            #[doc = messages_doc!(with_attribute)]
            pub fn $esetter(mut self, value: i64) -> Result<Self, ValueError> {
                if self.version() != 2 { return Err(ValueError(concat!(stringify!($extra), " requires MIDI 2").into())); }
                self.$extra = bounded(value, stringify!($extra), 0, $max)? as $ety;
                validate_channel_extra!($name, self)?; Ok(self)
            })*
        }
    )*};
}
macro_rules! validate_channel_extra {
    (NoteOn, $v:expr) => {
        validate_note_attributes($v.attribute_type, $v.attribute_data)
    };
    (NoteOff, $v:expr) => {
        validate_note_attributes($v.attribute_type, $v.attribute_data)
    };
}
fn validate_note_attributes(kind: u8, data: u16) -> Result<(), ValueError> {
    if kind == 0 && data != 0 {
        Err(ValueError(
            "attribute_data must be zero for attribute_type=0".into(),
        ))
    } else {
        Ok(())
    }
}
channel_values! {
    NoteOn(note) {
        note: Note => with_note = (0,127,0,127) => (note,note),
        velocity: u16 => with_velocity = (0,127,0,65535) => (90, crate::translation::scale_up(90,7,16)? as i64)
    } { attribute_type: u8 => with_attribute_type = 3, attribute_data: u16 => with_attribute_data = 65535 };
    NoteOff(note) {
        note: Note => with_note = (0,127,0,127) => (note,note),
        velocity: u16 => with_velocity = (0,127,0,65535) => (0,0)
    } { attribute_type: u8 => with_attribute_type = 3, attribute_data: u16 => with_attribute_data = 65535 };
    PolyPressure(note) {
        note: Note => with_note = (0,127,0,127) => (note,note),
        pressure: u32 => with_pressure = (0,127,0,4294967295) => (0,0)
    } {};
    ChannelPressure() { pressure: u32 => with_pressure = (0,127,0,4294967295) => (0,0) } {};
    PitchBend() { value: i32 => with_value = (-8192,8191,-2147483648,2147483647) => (0,0) } {};
}

#[derive(Clone, Debug)]
#[doc = messages_doc!(ProgramChange)]
pub struct ProgramChange {
    metadata: Option<std::sync::Arc<Metadata>>,
    format: ChannelFormat,
    channel: Option<u8>,
    program: u8,
    bank: Option<(u8, u8)>,
}
value_metadata!(ProgramChange {
    format,
    channel,
    program,
    bank
});
impl ProgramChange {
    #[doc = messages_doc!(ProgramChange.new)]
    pub fn new(program: i64) -> Result<Self, ValueError> {
        Ok(Self {
            metadata: None,
            format: ChannelFormat::Midi1 { group: None },
            channel: None,
            program: bounded(program, "program", 1, 128)? as u8,
            bank: None,
        })
    }
    #[doc = messages_doc!(new_midi2)]
    pub fn new_midi2(program: i64) -> Result<Self, ValueError> {
        let mut value = Self::new(program)?;
        value.format = ChannelFormat::Midi2 { group: 1 };
        Ok(value)
    }
    #[doc = messages_doc!(ProgramChange.program)]
    pub fn program(&self) -> u8 {
        self.program
    }
    #[doc = messages_doc!(ProgramChange.channel)]
    pub fn channel(&self) -> Option<u8> {
        self.channel
    }
    #[doc = messages_doc!(ProgramChange.bank_msb)]
    pub fn bank_msb(&self) -> Option<u8> {
        self.bank.map(|v| v.0)
    }
    #[doc = messages_doc!(ProgramChange.bank_lsb)]
    pub fn bank_lsb(&self) -> Option<u8> {
        self.bank.map(|v| v.1)
    }
    #[doc = messages_doc!(ProgramChange.version)]
    pub fn version(&self) -> u8 {
        match self.format {
            ChannelFormat::Midi1 { .. } => 1,
            ChannelFormat::Midi2 { .. } => 2,
        }
    }
    #[doc = messages_doc!(ProgramChange.group)]
    pub fn group(&self) -> Option<u8> {
        match self.format {
            ChannelFormat::Midi1 { group } => group,
            ChannelFormat::Midi2 { group } => Some(group),
        }
    }
    #[doc = messages_doc!(with_program)]
    pub fn with_program(mut self, program: i64) -> Result<Self, ValueError> {
        self.program = bounded(program, "program", 1, 128)? as u8;
        Ok(self)
    }
    #[doc = messages_doc!(with_bank)]
    pub fn with_bank(mut self, msb: i64, lsb: i64) -> Result<Self, ValueError> {
        self.bank = Some((
            bounded(msb, "bank_msb", 0, 127)? as u8,
            bounded(lsb, "bank_lsb", 0, 127)? as u8,
        ));
        Ok(self)
    }
    #[doc = messages_doc!(without_bank)]
    pub fn without_bank(mut self) -> Self {
        self.bank = None;
        self
    }
    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(mut self, channel: i64) -> Result<Self, ValueError> {
        self.channel = Some(bounded(channel, "channel", 1, 16)? as u8);
        Ok(self)
    }
    #[doc = messages_doc!(without_channel)]
    pub fn without_channel(mut self) -> Self {
        self.channel = None;
        self
    }
    #[doc = fields_doc!(with_group)]
    pub fn with_group(mut self, group: i64) -> Result<Self, ValueError> {
        let group = bounded(group, "group", 1, 16)? as u8;
        self.format = match self.format {
            ChannelFormat::Midi1 { .. } => ChannelFormat::Midi1 { group: Some(group) },
            ChannelFormat::Midi2 { .. } => ChannelFormat::Midi2 { group },
        };
        Ok(self)
    }
    #[doc = messages_doc!(without_group)]
    pub fn without_group(mut self) -> Result<Self, ValueError> {
        if self.version() != 1 {
            return Err(ValueError("MIDI 2 requires a group".into()));
        }
        self.format = ChannelFormat::Midi1 { group: None };
        Ok(self)
    }
    pub(crate) fn resolved_channel(&self) -> Result<u8, ValueError> {
        self.channel
            .ok_or_else(|| ValueError("message channel is unassigned".into()))
    }
    pub(crate) fn midi1_channel(&self) -> Result<u8, ValueError> {
        if self.version() != 1 {
            return Err(ValueError(
                "MIDI 2 requires UMP encoding; convert explicitly for MIDI 1".into(),
            ));
        }
        if self.bank.is_some() {
            return Err(ValueError(
                "banked ProgramChange requires command expansion".into(),
            ));
        }
        require_ungrouped(self.group())?;
        self.resolved_channel()
    }
}

#[derive(Clone, Debug)]
#[doc = messages_doc!(ControlChange)]
pub struct ControlChange {
    metadata: Option<std::sync::Arc<Metadata>>,
    format: ChannelFormat,
    channel: Option<u8>,
    controller: u8,
    value: u32,
    resolution: u8,
}
value_metadata!(ControlChange {
    format,
    channel,
    controller,
    value,
    resolution
});
impl ControlChange {
    #[doc = messages_doc!(ControlChange.new)]
    pub fn new(controller: i64, value: i64) -> Result<Self, ValueError> {
        Self::new_with(controller, value, 7)
    }
    #[doc = messages_doc!(ControlChange.new_with)]
    pub fn new_with(controller: i64, value: i64, resolution: i64) -> Result<Self, ValueError> {
        validate_resolution(value, resolution)?;
        Ok(Self {
            metadata: None,
            format: ChannelFormat::Midi1 { group: None },
            channel: None,
            controller: bounded(
                controller,
                "controller",
                0,
                if resolution == 14 { 31 } else { 127 },
            )? as u8,
            value: value as u32,
            resolution: resolution as u8,
        })
    }
    #[doc = messages_doc!(new_midi2)]
    pub fn new_midi2(controller: i64, value: i64) -> Result<Self, ValueError> {
        Ok(Self {
            metadata: None,
            format: ChannelFormat::Midi2 { group: 1 },
            channel: None,
            controller: bounded(controller, "controller", 0, 127)? as u8,
            value: bounded(value, "value", 0, u32::MAX.into())? as u32,
            resolution: 32,
        })
    }
    #[doc = messages_doc!(ControlChange.channel)]
    pub fn channel(&self) -> Option<u8> {
        self.channel
    }
    #[doc = messages_doc!(ControlChange.controller)]
    pub fn controller(&self) -> u8 {
        self.controller
    }
    #[doc = messages_doc!(ControlChange.value)]
    pub fn value(&self) -> u32 {
        self.value
    }
    #[doc = messages_doc!(ControlChange.resolution)]
    pub fn resolution(&self) -> u8 {
        self.resolution
    }
    #[doc = messages_doc!(ControlChange.version)]
    pub fn version(&self) -> u8 {
        if self.resolution == 32 {
            2
        } else {
            1
        }
    }
    #[doc = messages_doc!(ControlChange.group)]
    pub fn group(&self) -> Option<u8> {
        match self.format {
            ChannelFormat::Midi1 { group } => group,
            ChannelFormat::Midi2 { group } => Some(group),
        }
    }
    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(mut self, channel: i64) -> Result<Self, ValueError> {
        self.channel = Some(bounded(channel, "channel", 1, 16)? as u8);
        Ok(self)
    }
    #[doc = messages_doc!(without_channel)]
    pub fn without_channel(mut self) -> Self {
        self.channel = None;
        self
    }
    #[doc = fields_doc!(with_group)]
    pub fn with_group(mut self, group: i64) -> Result<Self, ValueError> {
        let group = bounded(group, "group", 1, 16)? as u8;
        self.format = match self.format {
            ChannelFormat::Midi1 { .. } => ChannelFormat::Midi1 { group: Some(group) },
            ChannelFormat::Midi2 { .. } => ChannelFormat::Midi2 { group },
        };
        Ok(self)
    }
    #[doc = messages_doc!(without_group)]
    pub fn without_group(mut self) -> Result<Self, ValueError> {
        if self.version() != 1 {
            return Err(ValueError("MIDI 2 requires a group".into()));
        }
        self.format = ChannelFormat::Midi1 { group: None };
        Ok(self)
    }
    #[doc = messages_doc!(with_controller)]
    pub fn with_controller(mut self, controller: i64) -> Result<Self, ValueError> {
        self.controller = bounded(
            controller,
            "controller",
            0,
            if self.resolution == 14 { 31 } else { 127 },
        )? as u8;
        Ok(self)
    }
    #[doc = messages_doc!(with_value)]
    pub fn with_value(mut self, value: i64) -> Result<Self, ValueError> {
        let max = match self.resolution {
            7 => 127,
            14 => 16383,
            _ => u32::MAX.into(),
        };
        self.value = bounded(value, "value", 0, max)? as u32;
        Ok(self)
    }
    #[doc = messages_doc!(with_resolution)]
    pub fn with_resolution(mut self, resolution: i64) -> Result<Self, ValueError> {
        if self.version() == 2 {
            if resolution != 32 {
                return Err(ValueError("MIDI 2 controller resolution must be 32".into()));
            }
        } else {
            validate_resolution(self.value.into(), resolution)?;
            bounded(
                self.controller.into(),
                "controller",
                0,
                if resolution == 14 { 31 } else { 127 },
            )?;
        }
        self.resolution = resolution as u8;
        Ok(self)
    }
    pub(crate) fn resolved_channel(&self) -> Result<u8, ValueError> {
        self.channel
            .ok_or_else(|| ValueError("message channel is unassigned".into()))
    }
    pub(crate) fn midi1_channel(&self) -> Result<u8, ValueError> {
        require_ungrouped(self.group())?;
        if self.version() != 1 {
            return Err(ValueError(
                "MIDI 2 requires UMP encoding; convert explicitly for MIDI 1".into(),
            ));
        }
        if self.resolution == 14 {
            return Err(ValueError(
                "14-bit ControlChange requires expansion into two messages".into(),
            ));
        }
        self.resolved_channel()
    }
}

#[derive(Clone, Debug)]
#[doc = messages_doc!(ParameterStep)]
pub struct ParameterStep {
    metadata: Option<std::sync::Arc<Metadata>>,
    group: Option<u8>,
    channel: Option<u8>,
    parameter: u16,
    family: crate::controls::ParameterFamily,
    direction: crate::controls::StepDirection,
}
value_metadata!(ParameterStep {
    group,
    channel,
    parameter,
    family,
    direction
});
impl ParameterStep {
    group_methods!();
    #[doc = messages_doc!(ParameterStep.new)]
    pub fn new(parameter: i64) -> Result<Self, ValueError> {
        Self {
            metadata: None,
            group: None,
            channel: None,
            parameter: 0,
            family: crate::controls::ParameterFamily::Rpn,
            direction: crate::controls::StepDirection::Increment,
        }
        .with_parameter(parameter)
    }
    #[doc = messages_doc!(ParameterStep.parameter)]
    pub fn parameter(&self) -> u16 {
        self.parameter
    }
    #[doc = messages_doc!(ParameterStep.channel)]
    pub fn channel(&self) -> Option<u8> {
        self.channel
    }
    #[doc = messages_doc!(ParameterStep.family)]
    pub fn family(&self) -> crate::controls::ParameterFamily {
        self.family
    }
    #[doc = messages_doc!(ParameterStep.direction)]
    pub fn direction(&self) -> crate::controls::StepDirection {
        self.direction
    }
    #[doc = messages_doc!(with_parameter)]
    pub fn with_parameter(mut self, parameter: i64) -> Result<Self, ValueError> {
        let maximum = if self.family == crate::controls::ParameterFamily::Rpn {
            16382
        } else {
            16383
        };
        self.parameter = bounded(parameter, "parameter", 0, maximum)? as u16;
        Ok(self)
    }
    #[doc = messages_doc!(with_family)]
    pub fn with_family(
        mut self,
        family: crate::controls::ParameterFamily,
    ) -> Result<Self, ValueError> {
        self.family = family;
        let parameter = self.parameter;
        self.with_parameter(parameter.into())
    }
    #[doc = messages_doc!(with_direction)]
    pub fn with_direction(mut self, direction: crate::controls::StepDirection) -> Self {
        self.direction = direction;
        self
    }
    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(mut self, channel: i64) -> Result<Self, ValueError> {
        self.channel = Some(bounded(channel, "channel", 1, 16)? as u8);
        Ok(self)
    }
    #[doc = messages_doc!(without_channel)]
    pub fn without_channel(mut self) -> Self {
        self.channel = None;
        self
    }
    pub(crate) fn resolved_channel(&self) -> Result<u8, ValueError> {
        self.channel
            .ok_or_else(|| ValueError("message channel is unassigned".into()))
    }
}

macro_rules! system_messages {
    ($($name:ident { $($field:ident: $ty:ty = $low:literal ..= $high:literal),* };)*) => {
        $(#[derive(Clone, Debug)]
        #[doc = messages_doc!($name)]
        pub struct $name { metadata: Option<std::sync::Arc<Metadata>>, group: Option<u8>, $($field: $ty),* }
        value_metadata!($name { group, $($field),* });
        impl $name {
            group_methods!();
            #[doc = messages_doc!(create)]
            pub fn new($($field: i64),*) -> Result<Self, ValueError> {
                Ok(Self { metadata: None, group: None, $($field: bounded($field, stringify!($field), $low, $high)? as $ty),* })
            }
            $(#[doc = messages_doc!($field)] pub fn $field(&self) -> $ty { self.$field })*
        })*
    };
}
system_messages! {
    QuarterFrame { message_type: u8 = 0..=7, value: u8 = 0..=15 };
    SongPosition { position: u16 = 0..=16383 };
    SongSelect { song: u8 = 0..=127 };
    TuneRequest {}; TimingClock {}; Start {}; Continue {}; Stop {}; ActiveSensing {}; SystemReset {};
}

include!("messages_midi2.rs");

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = messages_doc!(AnyMessage)]
pub enum AnyMessage {
    #[doc = messages_doc!(PerNoteController)]
    PerNoteController(PerNoteController),
    #[doc = messages_doc!(PerNoteManagement)]
    PerNoteManagement(PerNoteManagement),
    #[doc = messages_doc!(ParameterController)]
    ParameterController(ParameterController),
    #[doc = messages_doc!(RelativeParameterController)]
    RelativeParameterController(RelativeParameterController),
    #[doc = messages_doc!(PerNotePitchBend)]
    PerNotePitchBend(PerNotePitchBend),
    #[doc = messages_doc!(NoteOn)]
    NoteOn(NoteOn),
    #[doc = messages_doc!(NoteOff)]
    NoteOff(NoteOff),
    #[doc = messages_doc!(PolyPressure)]
    PolyPressure(PolyPressure),
    #[doc = messages_doc!(ControlChange)]
    ControlChange(ControlChange),
    #[doc = messages_doc!(ProgramChange)]
    ProgramChange(ProgramChange),
    #[doc = messages_doc!(ChannelPressure)]
    ChannelPressure(ChannelPressure),
    #[doc = messages_doc!(PitchBend)]
    PitchBend(PitchBend),
    #[doc = messages_doc!(QuarterFrame)]
    QuarterFrame(QuarterFrame),
    #[doc = messages_doc!(SongPosition)]
    SongPosition(SongPosition),
    #[doc = messages_doc!(SongSelect)]
    SongSelect(SongSelect),
    #[doc = messages_doc!(TuneRequest)]
    TuneRequest(TuneRequest),
    #[doc = messages_doc!(TimingClock)]
    TimingClock(TimingClock),
    #[doc = messages_doc!(Start)]
    Start(Start),
    #[doc = messages_doc!(Continue)]
    Continue(Continue),
    #[doc = messages_doc!(Stop)]
    Stop(Stop),
    #[doc = messages_doc!(ActiveSensing)]
    ActiveSensing(ActiveSensing),
    #[doc = messages_doc!(SystemReset)]
    SystemReset(SystemReset),
    #[doc = messages_doc!(SysEx)]
    SysEx(SysEx),
}
enum_metadata!(AnyMessage {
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
});
impl AnyMessage {
    #[doc = fields_doc!(channel)]
    pub fn channel(&self) -> Option<u8> {
        match self {
            Self::PerNoteController(v) => Some(v.channel()),
            Self::PerNoteManagement(v) => Some(v.channel()),
            Self::ParameterController(v) => Some(v.channel()),
            Self::RelativeParameterController(v) => Some(v.channel()),
            Self::PerNotePitchBend(v) => Some(v.channel()),
            Self::NoteOn(v) => v.channel(),
            Self::NoteOff(v) => v.channel(),
            Self::PolyPressure(v) => v.channel(),
            Self::ControlChange(v) => v.channel(),
            Self::ProgramChange(v) => v.channel(),
            Self::ChannelPressure(v) => v.channel(),
            Self::PitchBend(v) => v.channel(),
            _ => None,
        }
    }

    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(self, channel: i64) -> Result<Self, ValueError> {
        bounded(channel, "channel", 1, 16)?;
        macro_rules! remap { ($($name:ident),*) => { match self {
            $(Self::$name(v) => Ok(Self::$name(v.with_channel(channel)?)),)*
            v => Ok(v),
        } }; }
        remap!(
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

    #[doc = fields_doc!(group)]
    pub fn group(&self) -> Option<u8> {
        macro_rules! groups { ($($name:ident),*) => { match self {
            $(Self::$name(v) => v.group(),)*
            Self::PerNoteController(v) => Some(v.group()),
            Self::PerNoteManagement(v) => Some(v.group()),
            Self::ParameterController(v) => Some(v.group()),
            Self::RelativeParameterController(v) => Some(v.group()),
            Self::PerNotePitchBend(v) => Some(v.group()),
        } }; }
        groups!(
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
        )
    }

    #[doc = fields_doc!(with_group)]
    pub fn with_group(self, group: i64) -> Result<Self, ValueError> {
        macro_rules! groups { ($($name:ident),*) => { match self { $(Self::$name(v) => Ok(Self::$name(v.with_group(group)?)),)* } }; }
        groups!(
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
        )
    }

    #[doc = messages_doc!(without_group)]
    pub fn without_group(self) -> Result<Self, ValueError> {
        macro_rules! groups { ($($name:ident),*) => { match self {
            $(Self::$name(v) => Ok(Self::$name(v.without_group()?)),)*
            _ => Err(ValueError("MIDI 2 requires a group".into())),
        } }; }
        groups!(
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
        )
    }

    #[doc = messages_doc!(kind)]
    pub fn kind(&self) -> &'static str {
        macro_rules! kinds { ($($name:ident),*) => { match self { $(Self::$name(_) => stringify!($name),)* } }; }
        kinds!(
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
        )
    }

    #[doc = fields_doc!(version)]
    pub fn version(&self) -> u8 {
        match self {
            Self::PerNoteController(_)
            | Self::PerNoteManagement(_)
            | Self::ParameterController(_)
            | Self::RelativeParameterController(_)
            | Self::PerNotePitchBend(_) => 2,
            Self::NoteOn(v) => v.version(),
            Self::NoteOff(v) => v.version(),
            Self::PolyPressure(v) => v.version(),
            Self::ControlChange(v) => v.version(),
            Self::ProgramChange(v) => v.version(),
            Self::ChannelPressure(v) => v.version(),
            Self::PitchBend(v) => v.version(),
            _ => 1,
        }
    }

    /// Encoded byte count, independent of channel assignment.
    pub fn encoded_len(&self) -> usize {
        if self.version() == 2 {
            return 8;
        }
        if self.group().is_some() {
            return match self {
                Self::SysEx(v) => v.data().len().max(1).div_ceil(6) * 8,
                Self::ControlChange(v) if v.resolution() == 14 => 8,
                Self::ProgramChange(v) if v.bank_msb().is_some() => 12,
                _ => 4,
            };
        }
        self.midi1_len()
    }

    pub(crate) fn midi1_len(&self) -> usize {
        match self {
            Self::SysEx(v) => v.data().len() + 2,
            Self::ControlChange(v) if v.resolution() == 14 => 6,
            Self::NoteOn(_)
            | Self::NoteOff(_)
            | Self::PolyPressure(_)
            | Self::ControlChange(_)
            | Self::PitchBend(_)
            | Self::SongPosition(_) => 3,
            Self::ProgramChange(v) if v.bank_msb().is_some() => 8,
            Self::ProgramChange(_)
            | Self::ChannelPressure(_)
            | Self::QuarterFrame(_)
            | Self::SongSelect(_) => 2,
            _ => 1,
        }
    }
}

#[derive(Clone, Debug)]
#[doc = messages_doc!(SysEx)]
pub struct SysEx {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    group: Option<u8>,
    data: std::sync::Arc<[u8]>,
}
crate::messages::value_metadata!(SysEx { group, data });

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = messages_doc!(AnyCommand)]
pub enum AnyCommand {
    #[doc = messages_doc!(ControlChange)]
    ControlChange(ControlChange),
    #[doc = messages_doc!(ParameterSet)]
    ParameterSet(ParameterSet),
    #[doc = messages_doc!(ParameterStep)]
    ParameterStep(ParameterStep),
    #[doc = messages_doc!(ProgramChange)]
    ProgramChange(ProgramChange),
    #[doc = mpe_doc!(ZoneConfiguration)]
    ZoneConfiguration(crate::mpe::ZoneConfiguration),
}
enum_metadata!(AnyCommand {
    ControlChange,
    ParameterSet,
    ParameterStep,
    ProgramChange,
    ZoneConfiguration
});
impl AnyCommand {
    #[doc = fields_doc!(channel)]
    pub fn channel(&self) -> Option<u8> {
        match self {
            Self::ControlChange(v) => v.channel(),
            Self::ParameterSet(v) => v.channel(),
            Self::ParameterStep(v) => v.channel(),
            Self::ProgramChange(v) => v.channel(),
            Self::ZoneConfiguration(v) => Some(v.manager_channel()),
        }
    }
    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(self, channel: i64) -> Result<Self, ValueError> {
        match self {
            Self::ControlChange(v) => Ok(Self::ControlChange(v.with_channel(channel)?)),
            Self::ParameterSet(v) => Ok(Self::ParameterSet(v.with_channel(channel)?)),
            Self::ParameterStep(v) => Ok(Self::ParameterStep(v.with_channel(channel)?)),
            Self::ProgramChange(v) => Ok(Self::ProgramChange(v.with_channel(channel)?)),
            Self::ZoneConfiguration(v) => Ok(Self::ZoneConfiguration(v.with_channel(channel)?)),
        }
    }
    #[doc = fields_doc!(group)]
    pub fn group(&self) -> Option<u8> {
        match self {
            Self::ControlChange(v) => v.group(),
            Self::ParameterSet(v) => v.group(),
            Self::ParameterStep(v) => v.group(),
            Self::ProgramChange(v) => v.group(),
            Self::ZoneConfiguration(v) => v.group(),
        }
    }
    #[doc = fields_doc!(with_group)]
    pub fn with_group(self, group: i64) -> Result<Self, ValueError> {
        match self {
            Self::ControlChange(v) => Ok(Self::ControlChange(v.with_group(group)?)),
            Self::ParameterSet(v) => Ok(Self::ParameterSet(v.with_group(group)?)),
            Self::ParameterStep(v) => Ok(Self::ParameterStep(v.with_group(group)?)),
            Self::ProgramChange(v) => Ok(Self::ProgramChange(v.with_group(group)?)),
            Self::ZoneConfiguration(v) => Ok(Self::ZoneConfiguration(v.with_group(group)?)),
        }
    }
}

fn validate_resolution(value: i64, resolution: i64) -> Result<(), ValueError> {
    if resolution != 7 && resolution != 14 {
        return Err(ValueError("resolution must be 7 or 14".into()));
    }
    bounded(value, "value", 0, if resolution == 7 { 127 } else { 16383 })?;
    Ok(())
}

impl SysEx {
    group_methods!();
    #[doc = messages_doc!(SysEx.new)]
    pub fn new(data: Vec<u8>) -> Result<Self, ValueError> {
        Self::from_slice(&data)
    }

    #[doc = messages_doc!(SysEx.from_wire)]
    pub fn from_wire(wire: &[u8]) -> Result<Self, ValueError> {
        match wire {
            [0xf0, data @ .., 0xf7] => Self::from_slice(data),
            _ => Err(ValueError("expected a complete SysEx message".into())),
        }
    }

    pub(crate) fn from_slice(data: &[u8]) -> Result<Self, ValueError> {
        if !data.is_ascii() {
            return Err(ValueError("SysEx payload bytes must be in 0..=127".into()));
        }
        Ok(Self {
            metadata: None,
            group: None,
            data: data.into(),
        })
    }

    #[doc = messages_doc!(SysEx.data)]
    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = messages_doc!(ValueError)]
pub struct ValueError(pub(crate) String);

impl fmt::Display for ValueError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for ValueError {}

impl From<ValueError> for std::io::Error {
    fn from(error: ValueError) -> Self {
        Self::new(std::io::ErrorKind::InvalidInput, error)
    }
}

fn bounded(value: i64, field: &str, low: i64, high: i64) -> Result<i64, ValueError> {
    if !(low..=high).contains(&value) {
        return Err(ValueError(format!("{field} must be in {low}..={high}")));
    }
    Ok(value)
}

/// Preserve occurrence information when one value expands into several messages.
pub(crate) fn inherit_metadata<M: Message>(
    source: &(impl Message + ?Sized),
    messages: Vec<M>,
) -> Result<Vec<M>, ValueError> {
    if let Some(metadata) = source.metadata() {
        messages
            .into_iter()
            .map(|m| m.with_metadata(metadata.clone()))
            .collect()
    } else {
        Ok(messages)
    }
}

pub(crate) fn inherit_command(
    source: &(impl Message + ?Sized),
    group: Option<u8>,
    messages: Vec<AnyMessage>,
) -> Result<Vec<AnyMessage>, ValueError> {
    let messages = if let Some(group) = group {
        messages
            .into_iter()
            .map(|m| m.with_group(group.into()))
            .collect::<Result<_, _>>()?
    } else {
        messages
    };
    inherit_metadata(source, messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_on_preserves_boundary_values_and_reports_invalid_fields() {
        let first = NoteOn::new(0)
            .and_then(|m| m.with_velocity(0))
            .and_then(|m| m.with_channel(1))
            .unwrap();
        assert_eq!(
            (first.channel(), first.note().number(), first.velocity()),
            (Some(1), 0, 0)
        );
        let last = NoteOn::new(127)
            .and_then(|m| m.with_velocity(127))
            .and_then(|m| m.with_channel(16))
            .unwrap();
        assert_eq!(
            (last.channel(), last.note().number(), last.velocity()),
            (Some(16), 127, 127)
        );
        for (channel, note, velocity, expected) in [
            (0, 60, 100, "channel must be in 1..=16"),
            (17, 60, 100, "channel must be in 1..=16"),
            (1, -1, 100, "note must be in 0..=127"),
            (1, 128, 100, "note must be in 0..=127"),
            (1, 60, -1, "velocity must be in 0..=127"),
            (1, 60, 128, "velocity must be in 0..=127"),
        ] {
            assert_eq!(
                NoteOn::new(note)
                    .and_then(|m| m.with_velocity(velocity))
                    .and_then(|m| m.with_channel(channel))
                    .unwrap_err()
                    .to_string(),
                expected
            );
        }
    }

    #[test]
    fn sysex_owns_seven_bit_payload_and_rejects_framing_bytes() {
        let message = SysEx::new(vec![0, 127]).unwrap();
        assert_eq!(message.data(), &[0, 127]);
        assert_eq!(message.clone(), message);
        assert!(SysEx::new(Vec::new()).unwrap().data().is_empty());
        for byte in [128, 240, 247, 255] {
            assert_eq!(
                SysEx::new(vec![byte]).unwrap_err().to_string(),
                "SysEx payload bytes must be in 0..=127"
            );
        }
    }
}
