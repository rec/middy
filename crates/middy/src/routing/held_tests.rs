use super::{run, Report, Route, Router};
use crate::drivers::Receiver;
use crate::events::{Cancellation, InputItem, Payload, StreamDiagnostic, StreamDiagnosticKind};
use crate::messages::{Message, Metadata};
use crate::midi;
use crate::midi1::{DecodeItem, Decoder};
use crate::testing::Output;
use crate::transport::{Encoding, Packet};
use crate::ump;
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

#[test]
fn transformed_disconnect_releases_only_confirmed_pitches_owned_by_that_stream() {
    let cancel = Cancellation::default();
    let mut receiver = FollowingInput {
        items: VecDeque::from([
            bytes("input/a", [0x90, 60, 90]),
            bytes("input/b", [0x90, 60, 91]),
            disconnect("input/a"),
            bytes("input/b", [0x80, 60, 39]),
            bytes("input/a", [0x80, 60, 50]),
        ]),
        cancel: cancel.clone(),
    };
    let mut output = Output::new().with_channel(4).unwrap();
    let mut calls = vec![];
    let report = super::forward_to(
        &mut receiver,
        "input".into(),
        Encoding::Midi1Bytes,
        &mut output,
        super::ForwardOptions {
            cancel: Some(&cancel),
            ..Default::default()
        },
        Some(&mut |m| {
            let source = m.stream().unwrap();
            calls.push(source.to_string());
            if calls.len() == 3 {
                return Ok(vec![]);
            }
            let mut messages = vec![m.clone().transpose(7).unwrap().with_stream("foreign")?];
            if source == "input/a" {
                messages.push(crate::messages::NoteOn::new(72)?.into());
            }
            Ok(messages)
        }),
    )
    .unwrap();
    assert_eq!(calls, ["input/a", "input/b", "input/a"]);
    assert_eq!(report.recovery_sent, 2);
    assert_eq!(report.confirmed, 4);
    assert_eq!(
        output.drain_packets(),
        [
            [0x93, 67, 90],
            [0x93, 72, 90],
            [0x93, 67, 91],
            [0x83, 72, 0],
            [0x83, 67, 39],
            [0x83, 67, 0],
        ]
        .map(|bytes| Packet::Bytes(bytes.into()))
    );
}

#[test]
fn disconnect_defers_repeated_notes_until_the_last_owner_releases() {
    let packets = [
        bytes("input/a", [0x90, 60, 90]),
        bytes("input/a", [0x91, 60, 91]),
        bytes("input/b", [0x92, 60, 92]),
        disconnect("input/a"),
        bytes("input/b", [0xb2, 1, 50]),
        bytes("input/b", [0x92, 60, 0]),
        disconnect("input/b"),
    ];
    let (report, sent) = route(packets, Encoding::Midi1Bytes, Some(8));
    assert_eq!(report.disconnections, 2);
    assert_eq!(report.confirmed, 5);
    assert_eq!(report.recovery_sent, 2);
    assert_eq!(
        sent,
        [
            [0x97, 60, 90],
            [0x97, 60, 91],
            [0x97, 60, 92],
            [0xb7, 1, 50],
            [0x97, 60, 0],
            [0x87, 60, 0],
            [0x87, 60, 0],
        ]
        .map(|b| Packet::Bytes(b.to_vec()))
    );
}

#[test]
fn disconnect_lifts_exclusive_pedals_and_preserves_shared_pedals() {
    let packets = [
        bytes("input/a", [0xb0, 64, 127]),
        bytes("input/b", [0xb0, 64, 65]),
        bytes("input/a", [0xb0, 66, 127]),
        disconnect("input/a"),
        bytes("input/b", [0xb0, 1, 50]),
        disconnect("input/b"),
    ];
    let (report, sent) = route(packets, Encoding::Midi1Bytes, None);
    assert_eq!(report.recovery_sent, 2);
    assert_eq!(
        sent,
        [
            [0xb0, 64, 127],
            [0xb0, 64, 65],
            [0xb0, 66, 127],
            [0xb0, 66, 0],
            [0xb0, 1, 50],
            [0xb0, 64, 0],
        ]
        .map(|b| Packet::Bytes(b.to_vec()))
    );
}

#[test]
fn channel_modes_clear_only_the_confirmed_channel_and_control_kind() {
    let packets = [
        bytes("input/a", [0x90, 60, 90]),
        bytes("input/a", [0x91, 61, 90]),
        bytes("input/a", [0xb0, 64, 127]),
        bytes("input/a", [0xb1, 66, 127]),
        bytes("input/a", [0xb0, 123, 0]),
        bytes("input/a", [0xb1, 121, 0]),
        disconnect("input/a"),
    ];
    let (report, sent) = route(packets, Encoding::Midi1Bytes, None);
    assert_eq!(report.recovery_sent, 2);
    assert_eq!(
        sent,
        [
            [0x90, 60, 90],
            [0x91, 61, 90],
            [0xb0, 64, 127],
            [0xb1, 66, 127],
            [0xb0, 123, 0],
            [0xb1, 121, 0],
            [0xb0, 64, 0],
            [0x81, 61, 0],
        ]
        .map(|b| Packet::Bytes(b.to_vec()))
    );
}

#[test]
fn ump_disconnect_preserves_release_version_and_respects_group_reset() {
    let packets = [
        words("input/a", &[0x2390_3c5a]),
        words("input/b", &[0x4390_3c00, 0x7fff_0000]),
        words("input/a", &[0x4490_3c00, 0x7fff_0000]),
        words("input/a", &[0x2590_3d5a]),
        words("input/b", &[0x15ff_0000]),
        disconnect("input/a"),
        words("input/b", &[0x4380_3c00, 0]),
    ];
    let (report, sent) = route(packets, Encoding::Ump, None);
    assert_eq!(report.recovery_sent, 2);
    assert_eq!(
        sent,
        [
            Packet::Ump(vec![0x2390_3c5a]),
            Packet::Ump(vec![0x4390_3c00, 0x7fff_0000]),
            Packet::Ump(vec![0x4490_3c00, 0x7fff_0000]),
            Packet::Ump(vec![0x2590_3d5a]),
            Packet::Ump(vec![0x15ff_0000]),
            Packet::Ump(vec![0x4480_3c00, 0]),
            Packet::Ump(vec![0x4380_3c00, 0]),
            Packet::Ump(vec![0x2380_3c00]),
        ]
    );
}

struct FollowingInput {
    items: VecDeque<InputItem>,
    cancel: Cancellation,
}

impl Receiver for FollowingInput {
    fn receive(&mut self, _: Duration) -> midi::Result<Option<InputItem>> {
        let item = self.items.pop_front();
        if item.is_none() {
            self.cancel.cancel();
        }
        Ok(item)
    }

    fn check_monitor(&self) -> midi::Result<()> {
        Ok(())
    }

    fn follows_ports(&self) -> bool {
        true
    }
}

fn route<const N: usize>(
    items: [InputItem; N],
    encoding: Encoding,
    output_channel: Option<i64>,
) -> (Report, Vec<Packet>) {
    let route = Route::new("all", "input", "output")
        .and_then(|route| route.with_encoding(encoding))
        .unwrap();
    let mut router = Router::with_limits(vec![route], 8, 1024).unwrap();
    let output = Output::with_limits(encoding, 32, 1024).unwrap();
    let output = if let Some(channel) = output_channel {
        output.with_channel(channel).unwrap()
    } else {
        output
    };
    let mut outputs = BTreeMap::from([("output".into(), output)]);
    let cancel = Cancellation::default();
    let mut receiver = FollowingInput {
        items: VecDeque::from(items),
        cancel: cancel.clone(),
    };
    let report = run(
        &mut router,
        &mut receiver,
        &mut outputs,
        None,
        Some(&cancel),
    )
    .unwrap();
    (report, outputs.get_mut("output").unwrap().drain_packets())
}

fn bytes(stream: &str, packet: [u8; 3]) -> InputItem {
    let mut decoder = Decoder::new(1).unwrap();
    let items = decoder.feed(&packet);
    let [DecodeItem::Message(message)] = items.as_slice() else {
        panic!("expected exactly one MIDI 1 message, got {items:?}");
    };
    event(stream, message.clone().into())
}

fn words(stream: &str, packet: &[u32]) -> InputItem {
    event(stream, ump::decode(packet, false).unwrap())
}

fn event(stream: &str, payload: Payload) -> InputItem {
    InputItem::Message(Box::new(
        payload
            .with_metadata(Metadata {
                stream: Some(stream.into()),
                ..Metadata::default()
            })
            .unwrap(),
    ))
}

fn disconnect(stream: &str) -> InputItem {
    InputItem::Diagnostic(StreamDiagnostic {
        stream: stream.into(),
        packet: 0,
        kind: StreamDiagnosticKind::ClockChange,
        lost: 0,
        reason: "MIDI input port disconnected".into(),
    })
}
