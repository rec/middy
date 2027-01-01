use crate::{
    events::Payload,
    live::Item,
    midi1,
    routing::Route,
    transport::{Error, Result},
};
use std::borrow::Cow;

impl Route {
    pub(super) fn encode_relay(&self, item: Item) -> Result<Option<Vec<u8>>> {
        let payload = match item {
            Item::Message(payload) => payload,
            Item::Diagnostic(diagnostic) => {
                return Err(Error::Invalid(format!(
                    "Benchmark input diagnostic: {}",
                    diagnostic.reason
                )));
            }
        };
        let Payload::Message(message) = payload.as_ref() else {
            return Err(Error::Invalid("Expected a typed MIDI 1 message".into()));
        };
        if message.group().is_some() {
            return Err(Error::Invalid("Expected a typed MIDI 1 message".into()));
        }
        let channel = message.channel();
        if match channel {
            Some(c) => self.channel().is_some_and(|selected| c != selected),
            None => !self.include_nonchannel(),
        } {
            return Ok(None);
        }
        let prepared = midi1::prepare_output(
            Cow::Owned(*payload),
            midi1::OutputChannel::Resolve(self.remap_channel()),
        )
        .map_err(|e| Error::Invalid(e.to_string()))?;
        let midi1::PreparedOutput::Message(bytes) = prepared else {
            return Err(Error::Invalid("Expected a single MIDI 1 message".into()));
        };
        if !(1..=3).contains(&bytes.len()) || bytes[0] == 0xf0 {
            return Err(Error::Invalid("Expected one short MIDI 1 message".into()));
        }
        Ok(Some(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        live::{Diagnostic, DiagnosticKind},
        messages::{NoteOn, SysEx, TimingClock},
    };

    fn item(message: impl Into<Payload>) -> Item {
        Item::Message(Box::new(message.into()))
    }

    fn note(channel: i64) -> Item {
        item(NoteOn::new(60).unwrap().with_channel(channel).unwrap())
    }

    fn route(channel: Option<u8>, target: Option<u8>, include: bool) -> Route {
        Route::new(
            "relay".into(),
            "in".into(),
            "out".into(),
            crate::transport::Encoding::Midi1Bytes,
            channel,
            None,
            target,
            None,
            Some(include),
        )
        .unwrap()
    }

    #[test]
    fn preserves_notes_and_clocks_when_no_mapping_is_requested() {
        let route = self::route(None, None, true);
        let note = NoteOn::new(60).unwrap().with_channel(3).unwrap();
        let bytes = midi1::encode(&note).unwrap();
        assert_eq!(route.encode_relay(item(note)).unwrap(), Some(bytes));
        assert_eq!(
            route
                .encode_relay(item(TimingClock::new().unwrap()))
                .unwrap(),
            Some(vec![0xf8])
        );
    }

    #[test]
    fn filters_on_the_input_channel_before_remapping() {
        let route = self::route(Some(1), Some(16), false);
        assert_eq!(route.encode_relay(note(16)).unwrap(), None);
        let bytes = route.encode_relay(note(1)).unwrap().unwrap();
        assert_eq!(bytes[0], 0x9f);
        assert_eq!(bytes[1], 60);
        assert_eq!(
            route
                .encode_relay(item(TimingClock::new().unwrap()))
                .unwrap(),
            None
        );

        let route = self::route(Some(1), Some(16), true);
        assert_eq!(
            route
                .encode_relay(item(TimingClock::new().unwrap()))
                .unwrap(),
            Some(vec![0xf8])
        );
    }

    #[test]
    fn reports_diagnostics_and_rejects_sysex() {
        let route = self::route(None, None, true);
        let diagnostic = Item::Diagnostic(Diagnostic {
            stream: "benchmark".into(),
            packet: 1,
            kind: DiagnosticKind::Malformed,
            lost: 0,
            reason: "malformed input".into(),
        });
        assert!(matches!(
            route.encode_relay(diagnostic),
            Err(Error::Invalid(reason)) if reason.contains("malformed input")
        ));
        assert!(matches!(
            route.encode_relay(item(SysEx::new(vec![0x7d]).unwrap())),
            Err(Error::Invalid(_))
        ));
    }
}
