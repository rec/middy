include!("midi2_values.rs");
use crate::ump::UmpValue;
macro_rules! field_number { (note,$v:ident) => {i64::from($v.note.number())}; ($field:ident,$v:ident) => {i64::from($v.$field)}; }

macro_rules! musical_values {
    ($($name:ident [$first:expr,$second:expr] {$($field:ident:$ty:ty = $lo:literal ..= $hi:literal => [$word:literal,$shift:literal,$mask:literal,$bias:literal]),*};)*) => {
        $(#[derive(Clone, Debug)]
        #[doc = messages_doc!($name)]
        pub struct $name { metadata: Option<std::sync::Arc<Metadata>>, $($field: $ty),* }
        value_metadata!($name { $($field),* });
        impl $name {
            #[allow(clippy::too_many_arguments)]
            #[doc = messages_doc!(create)]
            pub fn new($($field:argument!($field)),*) -> Result<Self, ValueError> {
                let value = Self { metadata: None, $($field: checked_field!($field,$ty,$field,$lo,$hi)),* };
                crate::ump::validate_scalar(&value.encode_words()?)?;
                Ok(value)
            }
            $(#[doc = messages_doc!($field)] pub fn $field(&self) -> $ty { self.$field.clone() })*
            #[doc = fields_doc!(version)]
            pub fn version(&self) -> u8 { 2 }
            #[doc = fields_doc!(with_channel)]
            pub fn with_channel(mut self, channel: i64) -> Result<Self, ValueError> {
                self.channel = bounded(channel, "channel", 1, 16)? as u8;
                Ok(self)
            }
            #[doc = fields_doc!(with_group)]
            pub fn with_group(mut self, group: i64) -> Result<Self, ValueError> {
                self.group = checked_group(group)?;
                Ok(self)
            }
        }
        impl PrimitiveMessage for $name {
            fn encode(&self) -> Result<Vec<u8>, ValueError> { Err(ValueError("MIDI 2 requires UMP encoding; convert explicitly for MIDI 1".into())) }
        }
        impl UmpValue for $name {
            fn encode_words(&self) -> Result<Vec<u32>, ValueError> {
                let mut words = vec![$first as u32, $second as u32];
                $(words[$word] |= ((field_number!($field,self) + $bias) as u32) << $shift;)*
                Ok(words)
            }
        })*
        fn decode_plain_musical(words: &[u32]) -> Result<Option<AnyMessage>, ValueError> {
            let key = words[0] & 0xf0f00000;
            $(if key == $first {
                $(let raw = (words[$word] >> $shift) & $mask;
                let $field = if stringify!($ty) == "i32" && ($bias as i64) == 0 { (raw as i32) as i64 } else { i64::from(raw) - $bias };)*
                let value = $name::new($($field),*)?;
                if value.encode_words()? != words { return Err(ValueError("nonzero reserved scalar fields".into())); }
                return Ok(Some(AnyMessage::$name(value)));
            })*
            Ok(None)
        }
    };
}
midi2_values!(musical_values);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = messages_doc!(ControllerFamily)]
pub enum ControllerFamily { #[doc = messages_doc!(Registered)] Registered, #[doc = messages_doc!(Assignable)] Assignable }

macro_rules! family_values {
    ($($name:ident [$first:expr,$second:expr] {$($field:ident:$ty:ty = $lo:literal ..= $hi:literal => [$word:literal,$shift:literal,$mask:literal,$bias:literal]),*};)*) => {
        $(#[derive(Clone, Debug)]
        #[doc = messages_doc!($name)]
        pub struct $name { metadata: Option<std::sync::Arc<Metadata>>, family: ControllerFamily, $($field:$ty),* }
        value_metadata!($name { family, $($field),* });
        impl $name {
            #[doc = messages_doc!(create)]
            pub fn new($($field:argument!($field)),*) -> Result<Self,ValueError> { Self::new_with_family($($field,)* ControllerFamily::Registered) }
            #[doc = messages_doc!(new_with_family)]
            pub fn new_with_family($($field:argument!($field),)* family:ControllerFamily) -> Result<Self,ValueError> {
                let value = Self { metadata:None, family, $($field:checked_field!($field,$ty,$field,$lo,$hi)),* };
                crate::ump::validate_scalar(&value.encode_words()?)?; Ok(value)
            }
            $(#[doc = messages_doc!($field)] pub fn $field(&self)->$ty { self.$field.clone() })*
            #[doc = fields_doc!(version)]
            pub fn version(&self)->u8 { 2 }
            #[doc = messages_doc!(family)]
            pub fn family(&self)->ControllerFamily { self.family }
            #[doc = messages_doc!(with_family)]
            pub fn with_family(mut self, family:ControllerFamily)->Result<Self,ValueError> { self.family=family; crate::ump::validate_scalar(&self.encode_words()?)?; Ok(self) }
            #[doc = fields_doc!(with_channel)]
            pub fn with_channel(mut self, channel:i64)->Result<Self,ValueError> { self.channel=bounded(channel,"channel",1,16)? as u8; Ok(self) }
            #[doc = fields_doc!(with_group)]
            pub fn with_group(mut self, group:i64)->Result<Self,ValueError> { self.group=checked_group(group)?; Ok(self) }
        }
        impl PrimitiveMessage for $name { fn encode(&self)->Result<Vec<u8>,ValueError> { Err(ValueError("MIDI 2 requires UMP encoding; convert explicitly for MIDI 1".into())) } }
        impl UmpValue for $name {
            fn encode_words(&self)->Result<Vec<u32>,ValueError> {
                let mut words=vec![$first | if self.family==ControllerFamily::Assignable {0x00100000} else {0},$second];
                $(words[$word] |= ((field_number!($field,self) + $bias) as u32) << $shift;)* Ok(words)
            }
        })*
        pub(crate) fn decode_musical(words:&[u32])->Result<Option<AnyMessage>,ValueError> {
            let key=words[0] & 0xf0f00000;
            $(if key==$first || key==($first | 0x00100000) {
                $(let raw=(words[$word]>>$shift)&$mask;
                let $field=if stringify!($ty)=="i32" && ($bias as i64)==0 {(raw as i32) as i64} else {i64::from(raw)-$bias};)*
                let family=if key==$first {ControllerFamily::Registered} else {ControllerFamily::Assignable};
                let value=$name::new_with_family($($field,)*family)?;
                if value.encode_words()?!=words {return Err(ValueError("nonzero reserved scalar fields".into()));}
                return Ok(Some(AnyMessage::$name(value)));
            })*
            decode_plain_musical(words)
        }
    };
}
controller_values!(family_values);
