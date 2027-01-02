use crate::controls::Controller;
use crate::events::Payload;
use crate::messages::{AnyMessage, ControlChange, NoteOff};
use crate::transport::Encoding;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum NoteFormat {
    Midi1,
    UmpMidi1(u8),
    Midi2(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ChannelKey {
    pub(crate) format: NoteFormat,
    pub(crate) channel: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct NoteKey {
    pub(crate) channel: ChannelKey,
    pub(crate) note: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Pedal {
    Sustain,
    Sostenuto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChannelMode {
    AllSoundOff,
    ResetAllControllers,
    AllNotesOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoteAction {
    On(NoteKey),
    Off(NoteKey),
    Pedal(ChannelKey, Pedal, bool),
    ChannelMode(ChannelKey, ChannelMode),
    SystemReset(Option<u8>),
}

impl NoteFormat {
    pub(crate) fn group(self) -> Option<u8> {
        match self {
            Self::Midi1 => None,
            Self::UmpMidi1(group) | Self::Midi2(group) => Some(group),
        }
    }

    fn for_message(message: &AnyMessage, encoding: Encoding) -> Self {
        let group = message.group().unwrap_or(1);
        match encoding {
            Encoding::Midi1Bytes => Self::Midi1,
            Encoding::Ump if message.version() == 2 => Self::Midi2(group),
            Encoding::Ump => Self::UmpMidi1(group),
        }
    }
}

impl NoteKey {
    pub(super) fn release(self) -> Payload {
        let note = i64::from(self.note);
        let format = self.channel.format;
        let mut release = match format {
            NoteFormat::Midi2(_) => NoteOff::new_midi2(note),
            _ => NoteOff::new(note),
        }
        .and_then(|v| v.with_channel(self.channel.channel.into()))
        .expect("validated note and channel");
        if let Some(group) = format.group() {
            release = release.with_group(group.into()).expect("validated group");
        }
        release.into()
    }
}

impl ChannelKey {
    pub(super) fn pedal_off(self, pedal: Pedal) -> Payload {
        let controller = i64::from(pedal.controller());
        let mut release = match self.format {
            NoteFormat::Midi2(_) => ControlChange::new_midi2(controller, 0),
            _ => ControlChange::new(controller, 0),
        }
        .and_then(|v| v.with_channel(self.channel.into()))
        .expect("validated controller and channel");
        if let Some(group) = self.format.group() {
            release = release.with_group(group.into()).expect("validated group");
        }
        release.into()
    }
}

impl Pedal {
    pub(crate) fn controller(self) -> u8 {
        match self {
            Self::Sustain => Controller::Hold1 as u8,
            Self::Sostenuto => Controller::Sostenuto as u8,
        }
    }
}

pub(crate) fn classify(
    payload: &Payload,
    output_channel: Option<u8>,
    encoding: Encoding,
) -> Option<NoteAction> {
    match payload {
        Payload::Message(message) => classify_message(message, output_channel, encoding),
        _ => None,
    }
}

pub(crate) fn classify_message(
    message: &AnyMessage,
    output_channel: Option<u8>,
    encoding: Encoding,
) -> Option<NoteAction> {
    let channel = ChannelKey {
        format: NoteFormat::for_message(message, encoding),
        channel: output_channel.or_else(|| message.channel()).unwrap_or(1),
    };
    match message {
        AnyMessage::NoteOn(v) => {
            let key = NoteKey {
                channel,
                note: v.note().number(),
            };
            if v.version() == 1 && v.velocity() == 0 {
                Some(NoteAction::Off(key))
            } else {
                Some(NoteAction::On(key))
            }
        }
        AnyMessage::NoteOff(v) => Some(NoteAction::Off(NoteKey {
            channel,
            note: v.note().number(),
        })),
        AnyMessage::ControlChange(v) => classify_control(channel, v),
        AnyMessage::SystemReset(_) => Some(NoteAction::SystemReset(channel.format.group())),
        _ => None,
    }
}

fn classify_control(channel: ChannelKey, message: &ControlChange) -> Option<NoteAction> {
    let pedal = match message.controller() {
        64 => Pedal::Sustain,
        66 => Pedal::Sostenuto,
        120 => return Some(NoteAction::ChannelMode(channel, ChannelMode::AllSoundOff)),
        121 => {
            return Some(NoteAction::ChannelMode(
                channel,
                ChannelMode::ResetAllControllers,
            ));
        }
        123..=127 => return Some(NoteAction::ChannelMode(channel, ChannelMode::AllNotesOff)),
        _ => return None,
    };
    let on = message.value() >= (1 << (message.resolution() - 1));
    Some(NoteAction::Pedal(channel, pedal, on))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{NoteOn, PrimitiveMessage};
    use crate::ump::{self, UmpValue};

    #[test]
    fn releases_use_the_effective_output_channel_and_wire_format() {
        let midi1 = NoteOn::new(60).unwrap().with_channel(4).unwrap();
        let grouped = midi1.clone().with_group(7).unwrap();
        let midi2 = NoteOn::new_midi2(60)
            .unwrap()
            .with_channel(4)
            .unwrap()
            .with_group(7)
            .unwrap();
        for (payload, encoding, format) in [
            (
                midi1.clone().into(),
                Encoding::Midi1Bytes,
                NoteFormat::Midi1,
            ),
            (midi1.into(), Encoding::Ump, NoteFormat::UmpMidi1(1)),
            (grouped.into(), Encoding::Ump, NoteFormat::UmpMidi1(7)),
            (midi2.into(), Encoding::Ump, NoteFormat::Midi2(7)),
        ] {
            let key = NoteKey {
                channel: ChannelKey { format, channel: 9 },
                note: 60,
            };
            assert_eq!(
                classify(&payload, Some(9), encoding),
                Some(NoteAction::On(key))
            );
            let release = key.release();
            assert_eq!(
                classify(&release, None, encoding),
                Some(NoteAction::Off(key))
            );
            let Payload::Message(AnyMessage::NoteOff(release)) = release else {
                panic!("expected Note Off");
            };
            match format {
                NoteFormat::Midi1 => assert_eq!(release.encode().unwrap(), [0x88, 60, 0]),
                NoteFormat::UmpMidi1(group) => {
                    assert_eq!(
                        release.encode_words().unwrap(),
                        [0x2088_3c00 | (u32::from(group - 1) << 24)],
                    );
                }
                NoteFormat::Midi2(_) => {
                    assert_eq!(release.encode_words().unwrap(), [0x4688_3c00, 0]);
                }
            }
        }
    }

    #[test]
    fn zero_velocity_releases_only_midi1_notes() {
        for (message, encoding, format) in [
            (NoteOn::new(60), Encoding::Midi1Bytes, NoteFormat::Midi1),
            (NoteOn::new(60), Encoding::Ump, NoteFormat::UmpMidi1(1)),
            (NoteOn::new_midi2(60), Encoding::Ump, NoteFormat::Midi2(1)),
        ] {
            let key = NoteKey {
                channel: ChannelKey { format, channel: 1 },
                note: 60,
            };
            let expected = match format {
                NoteFormat::Midi2(_) => NoteAction::On(key),
                _ => NoteAction::Off(key),
            };
            let payload = message.unwrap().with_velocity(0).unwrap().into();
            assert_eq!(classify(&payload, None, encoding), Some(expected));
        }
    }

    #[test]
    fn decoded_ump_channel_voice_uses_its_group_and_effective_channel() {
        for (words, format) in [
            (&[0x2394_3c7f][..], NoteFormat::UmpMidi1(4)),
            (&[0x4394_3c00, 0x7fff_0000][..], NoteFormat::Midi2(4)),
        ] {
            let payload = ump::decode(words, false).unwrap();
            assert_eq!(
                classify(&payload, Some(9), Encoding::Ump),
                Some(NoteAction::On(NoteKey {
                    channel: ChannelKey { format, channel: 9 },
                    note: 60,
                })),
            );
        }
    }

    #[test]
    fn pedal_switch_thresholds_follow_controller_resolution() {
        for (encoding, channel, threshold) in [
            (
                Encoding::Midi1Bytes,
                ChannelKey {
                    format: NoteFormat::Midi1,
                    channel: 8,
                },
                64,
            ),
            (
                Encoding::Ump,
                ChannelKey {
                    format: NoteFormat::Midi2(1),
                    channel: 8,
                },
                1 << 31,
            ),
        ] {
            for (controller, pedal) in [(64, Pedal::Sustain), (66, Pedal::Sostenuto)] {
                for (value, engaged) in [(threshold - 1, false), (threshold, true)] {
                    let payload = match encoding {
                        Encoding::Midi1Bytes => ControlChange::new(controller, value),
                        Encoding::Ump => ControlChange::new_midi2(controller, value),
                    }
                    .unwrap()
                    .into();
                    assert_eq!(
                        classify(&payload, Some(8), encoding),
                        Some(NoteAction::Pedal(channel, pedal, engaged)),
                    );
                }
                assert_eq!(
                    classify(&channel.pedal_off(pedal), None, encoding),
                    Some(NoteAction::Pedal(channel, pedal, false)),
                );
            }
        }
    }

    #[test]
    fn channel_modes_and_system_reset_keep_their_scope() {
        let channel = ChannelKey {
            format: NoteFormat::UmpMidi1(4),
            channel: 5,
        };
        for (controller, mode) in [
            (120, ChannelMode::AllSoundOff),
            (121, ChannelMode::ResetAllControllers),
            (123, ChannelMode::AllNotesOff),
            (126, ChannelMode::AllNotesOff),
        ] {
            let payload = ControlChange::new(controller, 0)
                .unwrap()
                .with_group(4)
                .unwrap()
                .with_channel(5)
                .unwrap()
                .into();
            assert_eq!(
                classify(&payload, None, Encoding::Ump),
                Some(NoteAction::ChannelMode(channel, mode)),
            );
        }
        let reset = ump::decode(&[0x13ff_0000], false).unwrap();
        assert_eq!(
            classify(&reset, None, Encoding::Ump),
            Some(NoteAction::SystemReset(Some(4)))
        );
    }
}
