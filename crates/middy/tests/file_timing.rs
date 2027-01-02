use middy::messages::Message;
use middy::{
    events::InputItem as Item,
    events::{Payload, Rational, Timestamp},
    messages::{AnyMessage, NoteOn},
    smf::{self, Event, Header, Record},
    translation,
};
use std::io::{self, Cursor};

#[test]
fn clip_time_preserves_opaque_packets_and_their_spans() {
    use middy::{clip, ump};

    let packets = [0x6000_0000, 0x2090_3c80];
    let mut bytes = vec![];
    let mut writer = clip::Writer::new(&mut bytes).unwrap();
    let delta = |ticks| Payload::from(ump::DeltaClockstamp::new(ticks).unwrap());
    for packet in [
        delta(0),
        ump::DeltaClockstampTicksPerQuarter::new(480)
            .unwrap()
            .into(),
        delta(0),
        ump::start_of_clip().into(),
        delta(480),
    ] {
        writer.write(&packet).unwrap();
    }
    for words in packets {
        let packet = ump::OpaquePacket::new(vec![words]).unwrap();
        writer
            .write(&ump::PacketValue::Opaque(packet).into())
            .unwrap();
    }
    writer.write(&delta(0)).unwrap();
    writer.write(&ump::end_of_clip().into()).unwrap();
    writer.finish().unwrap();

    let mut reader = clip::Reader::new(bytes.as_slice(), true)
        .unwrap()
        .timed("clip".into(), false)
        .unwrap();
    let items = reader.by_ref().collect::<io::Result<Vec<_>>>().unwrap();
    assert_eq!(items.len(), packets.len());
    for (index, (item, word)) in items.iter().zip(packets).enumerate() {
        let Item::Message(message) = item else {
            panic!("expected a timed opaque packet");
        };
        let Payload::Ump(ump::PacketValue::Opaque(packet)) = message.as_ref() else {
            panic!("expected a timed opaque packet");
        };
        assert_eq!(packet.words(), [word]);
        let time = packet.timestamp().unwrap();
        assert_eq!(time.seconds().unwrap(), Rational::new(1, 2).unwrap());
        let span = packet.span().unwrap();
        assert_eq!(
            (span.first_packet, span.last_packet),
            (index as u64 + 5, index as u64 + 5)
        );
    }
    assert!(reader.complete());
}

#[test]
fn tempo_builders_use_exact_bpm() {
    let bpm = Rational::new(1200, 7).unwrap();
    assert_eq!(middy::ump::tempo(1, bpm).unwrap().data()[0], 35_000_000);
    assert!(middy::ump::tempo(1, 121).is_err());
    assert!(middy::ump::tempo(1, 0).is_err());

    let header = Header::new(0, 1, 480, vec![]).unwrap();
    let mut timeline = smf::Timeline::new(header.clone(), "smf".into(), None, 1024).unwrap();
    let mut items = timeline
        .feed(&Event {
            track: 0,
            tick: 336,
            record: Record::Message(AnyMessage::NoteOn(
                NoteOn::new(60).unwrap().with_channel(1).unwrap(),
            )),
        })
        .unwrap();
    let Item::Message(message) = items.pop().unwrap() else {
        panic!("expected a note")
    };
    let report =
        smf::export_event(&message, &header, &timeline.origin(), 0, bpm, None, false).unwrap();
    assert_eq!(report.events[0].tick, 480);
    assert!(smf::export_event(&message, &header, &timeline.origin(), 0, 121, None, false).is_err());
}

#[test]
fn incremental_clip_timeline_accepts_constructed_entries() {
    use middy::{clip, ump};
    let delta = |ticks| Payload::from(ump::DeltaClockstamp::new(ticks).unwrap());
    let note = NoteOn::new(60)
        .unwrap()
        .with_channel(1)
        .unwrap()
        .with_group(1)
        .unwrap();
    let entries = [
        (0, false, delta(0)),
        (
            0,
            false,
            ump::DeltaClockstampTicksPerQuarter::new(480)
                .unwrap()
                .into(),
        ),
        (0, false, delta(0)),
        (0, true, ump::start_of_clip().into()),
        (480, true, delta(480)),
        (480, true, note.into()),
        (480, true, delta(0)),
        (480, true, ump::end_of_clip().into()),
    ];
    let mut timeline = clip::Timeline::new("incremental".into(), false).unwrap();
    assert!(timeline.clock().is_none() && timeline.origin().is_none());
    let mut items = Vec::new();
    for (tick, in_sequence, packet) in entries {
        let entry = clip::Entry::new(Some(tick), in_sequence, packet).unwrap();
        items.extend(timeline.feed(&entry).unwrap());
    }
    let [Item::Message(message)] = items.as_slice() else {
        panic!("expected one message")
    };
    assert_eq!(&timeline.origin().unwrap().clock, timeline.clock().unwrap());
    assert_eq!(
        message.timestamp().unwrap().seconds().unwrap(),
        Rational::new(1, 2).unwrap()
    );
    assert!(timeline.finish().is_empty());
    assert!(clip::Entry::new(Some(1), true, delta(2))
        .unwrap_err()
        .to_string()
        .contains("less than the delta"));
}

#[test]
fn rejected_smf_events_leave_ticks_and_tempo_unchanged() {
    let header = Header::new(1, 2, 480, vec![]).unwrap();
    let mut timeline = smf::Timeline::new(header, "song".into(), None, 1024).unwrap();
    for (track, tick, kind, data, error) in [
        (1, 960, 81, vec![1, 2, 3], "tempo must come from track 0"),
        (0, 960, 33, vec![1], "route nonzero SMF port"),
        (0, u64::MAX, 81, vec![1, 2, 3], "signed 64-bit"),
    ] {
        let event = Event {
            track,
            tick,
            record: Record::Meta { kind, data },
        };
        assert!(timeline
            .feed(&event)
            .unwrap_err()
            .to_string()
            .contains(error));
    }
    let event = Event {
        track: 1,
        tick: 480,
        record: Record::Message(AnyMessage::NoteOn(
            NoteOn::new(60).unwrap().with_channel(1).unwrap(),
        )),
    };
    let items = timeline.feed(&event).unwrap();
    let [Item::Message(message)] = items.as_slice() else {
        panic!("expected one message")
    };
    assert_eq!(
        message.timestamp().unwrap().seconds().unwrap(),
        Rational::new(1, 2).unwrap()
    );
    assert_eq!(message.span().unwrap().first_packet, 0);
}

#[test]
fn rejected_clip_entries_leave_ticks_and_packet_index_unchanged() {
    use middy::{clip, ump};
    let mut timeline = clip::Timeline::new("clip".into(), false).unwrap();
    let clock = clip::Entry::new(
        Some(0),
        false,
        ump::DeltaClockstampTicksPerQuarter::new(480).unwrap(),
    )
    .unwrap();
    timeline.feed(&clock).unwrap();
    assert!(timeline
        .feed(&clock)
        .unwrap_err()
        .to_string()
        .contains("duplicate file clock"));
    let note = NoteOn::new(60)
        .unwrap()
        .with_channel(1)
        .unwrap()
        .with_group(1)
        .unwrap();
    let invalid = clip::Entry::new(Some(960), false, note.clone()).unwrap();
    assert!(timeline
        .feed(&invalid)
        .unwrap_err()
        .to_string()
        .contains("clip configuration"));
    let invalid = clip::Entry::new(Some(u64::MAX), true, note.clone()).unwrap();
    assert!(timeline
        .feed(&invalid)
        .unwrap_err()
        .to_string()
        .contains("signed 64-bit"));
    let items = timeline
        .feed(&clip::Entry::new(Some(480), true, note).unwrap())
        .unwrap();
    let [Item::Message(message)] = items.as_slice() else {
        panic!("expected one message")
    };
    assert_eq!(
        message.timestamp().unwrap().seconds().unwrap(),
        Rational::new(1, 2).unwrap()
    );
    assert_eq!(message.span().unwrap().first_packet, 1);
}

#[test]
fn clip_timed_reader_accepts_read_only_sources() {
    use middy::{clip, ump};
    let mut bytes = vec![];
    let mut writer = clip::Writer::new(&mut bytes).unwrap();
    let note = NoteOn::new(60)
        .unwrap()
        .with_channel(1)
        .unwrap()
        .with_group(1)
        .unwrap();
    for packet in [
        Payload::from(ump::DeltaClockstamp::new(0).unwrap()),
        ump::DeltaClockstampTicksPerQuarter::new(480)
            .unwrap()
            .into(),
        ump::DeltaClockstamp::new(0).unwrap().into(),
        ump::start_of_clip().into(),
        ump::DeltaClockstamp::new(480).unwrap().into(),
        note.into(),
        ump::DeltaClockstamp::new(0).unwrap().into(),
        ump::end_of_clip().into(),
    ] {
        writer.write(&packet).unwrap();
    }
    writer.finish().unwrap();

    let mut reader = clip::Reader::new(bytes.as_slice(), false)
        .unwrap()
        .timed("clip".into(), false)
        .unwrap();
    assert_eq!(reader.origin().ticks, 0);
    assert_eq!(&reader.origin().clock, reader.clock());
    assert!(!reader.complete() && reader.failure().is_none());
    let items = reader.by_ref().collect::<io::Result<Vec<_>>>().unwrap();
    let [Item::Message(message)] = items.as_slice() else {
        panic!("expected one message")
    };
    assert_eq!(
        message.timestamp().unwrap().seconds().unwrap(),
        Rational::new(1, 2).unwrap()
    );
    assert!(reader.complete() && reader.failure().is_none());

    let mut reader = clip::Reader::new(&bytes[..bytes.len() - 16], false)
        .unwrap()
        .timed("clip".into(), false)
        .unwrap();
    assert!(reader.next().unwrap().is_ok());
    let error = reader.next().unwrap().unwrap_err().to_string();
    assert!(reader.next().is_none());
    assert!(!reader.complete() && reader.failure() == Some(error.as_str()));
}

#[test]
fn structured_sysex_keeps_timing_in_playback_and_writes_its_wire_bytes() {
    use middy::{events::Clock, files, gm, messages::PrimitiveMessage, testing, transport::Packet};
    let clock = Clock::new("effect".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
    let first = gm::reverb_parameter(127, 0, 1)
        .unwrap()
        .with_timestamp(Timestamp {
            ticks: 100,
            clock: clock.clone(),
        })
        .unwrap();
    let last = first
        .clone()
        .with_timestamp(Timestamp { ticks: 140, clock })
        .unwrap();
    let mut output = testing::Output::new();
    let wire = first.encode().unwrap();
    assert_eq!(output.send([first.clone(), last]).unwrap().sent_events, 2);
    assert_eq!(output.clock().deadlines_ns(), [0, 40]);
    assert_eq!(
        output.drain_packets(),
        [Packet::Bytes(wire.clone()), Packet::Bytes(wire.clone())]
    );
    let mut destination = Cursor::new(Vec::new());
    let mut writer = files::Writer::new(&mut destination, "syx", 1024).unwrap();
    writer.write(&first).unwrap();
    writer.finish().unwrap();
    assert_eq!(destination.into_inner(), wire);
}
fn file() -> Vec<u8> {
    let mut b = Cursor::new(vec![]);
    {
        let mut w =
            smf::Writer::new(&mut b, Header::new(1, 2, 480, vec![]).unwrap(), 1024).unwrap();
        for e in [
            Event {
                track: 0,
                tick: 0,
                record: Record::Meta {
                    kind: 81,
                    data: vec![7, 161, 32],
                },
            },
            Event {
                track: 0,
                tick: 240,
                record: Record::Meta {
                    kind: 81,
                    data: vec![3, 208, 144],
                },
            },
            Event {
                track: 0,
                tick: 480,
                record: Record::Meta {
                    kind: 47,
                    data: vec![],
                },
            },
            Event {
                track: 1,
                tick: 240,
                record: Record::Message(AnyMessage::NoteOn(
                    NoteOn::new(60)
                        .and_then(|m| m.with_velocity(100))
                        .and_then(|m| m.with_channel(1))
                        .unwrap(),
                )),
            },
            Event {
                track: 1,
                tick: 480,
                record: Record::Message(AnyMessage::NoteOn(
                    NoteOn::new(61)
                        .and_then(|m| m.with_velocity(100))
                        .and_then(|m| m.with_channel(1))
                        .unwrap(),
                )),
            },
            Event {
                track: 1,
                tick: 480,
                record: Record::Meta {
                    kind: 47,
                    data: vec![],
                },
            },
        ] {
            w.write(&e).unwrap();
        }
        w.finish().unwrap();
    }
    b.into_inner()
}
#[test]
fn merged_tracks_apply_tempo_in_stable_order_and_preserve_leading_silence() {
    let bytes = file();
    let mut merge = middy::Reader::new(Cursor::new(&bytes), 1024, false)
        .unwrap()
        .merged(None, 128, 8192)
        .unwrap();
    assert!(!merge.complete() && merge.failure().is_none());
    let merged = merge.by_ref().collect::<io::Result<Vec<_>>>().unwrap();
    assert!(merge.complete() && merge.failure().is_none());
    assert_eq!(
        merged.iter().map(|e| (e.tick, e.track)).collect::<Vec<_>>(),
        [(0, 0), (240, 0), (240, 1), (480, 0), (480, 1), (480, 1)]
    );
    let mut timed = middy::Reader::new(Cursor::new(&bytes), 1024, false)
        .unwrap()
        .timed("song".into(), None, 128, 8192, false)
        .unwrap();
    let origin = timed.origin();
    assert_eq!(origin.ticks, 0);
    let result = timed.by_ref().collect::<io::Result<Vec<_>>>().unwrap();
    let events = result
        .into_iter()
        .map(|v| {
            if let Item::Message(v) = v {
                *v
            } else {
                panic!()
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].timestamp().unwrap().ticks, 120_000_000);
    assert_eq!(
        events[0].timestamp().unwrap().clock.tick_denominator(),
        480_000_000
    );
    assert_eq!(
        events[0].timestamp().unwrap().seconds().unwrap(),
        Rational::new(1, 4).unwrap()
    );
    assert_eq!(
        events[1].timestamp().unwrap().seconds().unwrap(),
        Rational::new(3, 8).unwrap()
    );
    let mut plan = middy::events::PlaybackPlan::new(origin, vec![], false).unwrap();
    assert_eq!(plan.deadline(&events[0]).unwrap().delay_ns, 250_000_000);
    assert!(middy::Reader::new(Cursor::new(&bytes), 1024, false)
        .unwrap()
        .merged(None, 1, 8192)
        .is_err());
}
#[test]
fn independent_sequences_smpte_and_export_rounding_are_explicit() {
    let header = Header::new(2, 2, 0xe328, vec![]).unwrap();
    let mut timeline = smf::Timeline::new(header.clone(), "frames".into(), Some(1), 1024).unwrap();
    assert!(smf::Timeline::new(header, "bad".into(), None, 1024).is_err());
    let result = timeline
        .feed(&Event {
            track: 1,
            tick: 1200,
            record: Record::Message(AnyMessage::NoteOn(
                NoteOn::new(60)
                    .and_then(|m| m.with_velocity(100))
                    .and_then(|m| m.with_channel(1))
                    .unwrap(),
            )),
        })
        .unwrap();
    let Item::Message(e) = &result[0] else {
        panic!()
    };
    assert_eq!(
        e.timestamp().unwrap().seconds().unwrap(),
        Rational::new(1001, 1000).unwrap()
    );
    let target = Header::new(0, 1, 480, vec![]).unwrap();
    let report = smf::export_event(e, &target, &timeline.origin(), 0, 120, None, false).unwrap();
    assert_eq!(report.status, translation::TranslationStatus::Quantized);
    assert!(report.events.is_empty());
    let report = smf::export_event(e, &target, &timeline.origin(), 0, 120, None, true).unwrap();
    assert_eq!(report.events[0].tick, 961);
    assert_eq!(report.rounding_error_ticks, Rational::new(1, 25).unwrap());
    let mut missing = (**e).clone();
    let mut metadata = missing.metadata().unwrap().clone();
    metadata.timestamp = None;
    missing = missing.with_metadata(metadata).unwrap();
    assert_eq!(
        smf::export_event(&missing, &target, &timeline.origin(), 0, 120, None, false)
            .unwrap()
            .status,
        translation::TranslationStatus::ContextRequired
    );
}

#[test]
fn performance_selection_rejects_consumed_or_unsupported_sources() {
    let bytes = file();
    let mut reader = middy::Reader::new(Cursor::new(&bytes), 1024, false).unwrap();
    reader.next().unwrap().unwrap();
    assert!(reader.merged(None, 128, 8192).is_err());
    let mut reader = middy::Reader::new(Cursor::new(&bytes), 1024, false).unwrap();
    reader.next().unwrap().unwrap();
    assert!(reader.timed("s".into(), None, 128, 8192, false).is_err());
    assert!(
        middy::Reader::new(Cursor::new(b"\xf0\x7d\xf7"), 1024, false)
            .unwrap()
            .merged(None, 128, 8192)
            .is_err()
    );
    let mut offset = Cursor::new([b"prefix".as_slice(), bytes.as_slice()].concat());
    std::io::Seek::seek(&mut offset, std::io::SeekFrom::Start(6)).unwrap();
    let merged = middy::Reader::new(offset, 1024, false)
        .unwrap()
        .merged(None, 128, 8192)
        .unwrap();
    assert_eq!(merged.collect::<io::Result<Vec<_>>>().unwrap().len(), 6);
}
#[test]
fn large_escape_records_stream_and_group_routing_is_not_silently_discarded() {
    let mut b = Cursor::new(vec![]);
    {
        let mut w =
            smf::Writer::new(&mut b, Header::new(0, 1, 480, vec![]).unwrap(), 1_048_576).unwrap();
        w.write(&Event {
            track: 0,
            tick: 0,
            record: Record::SysEx {
                status: 247,
                data: vec![248; 4096],
            },
        })
        .unwrap();
        w.write(&Event {
            track: 0,
            tick: 0,
            record: Record::Meta {
                kind: 47,
                data: vec![],
            },
        })
        .unwrap();
        w.finish().unwrap();
    }
    let mut reader = middy::Reader::new(Cursor::new(b.into_inner()), 1_048_576, false)
        .unwrap()
        .timed("s".into(), None, 128, 8192, false)
        .unwrap();
    assert_eq!(reader.by_ref().count(), 4096);
    let clock = reader.clock().clone();
    let origin = Timestamp {
        ticks: 0,
        clock: clock.clone(),
    };
    let event = (Payload::Message(middy::messages::AnyMessage::NoteOn(
        middy::messages::NoteOn::new_midi2(60)
            .and_then(|m| m.with_group(2))
            .and_then(|m| m.with_channel(1))
            .and_then(|m| m.with_velocity(65535))
            .and_then(|m| m.with_attribute_type(0))
            .and_then(|m| m.with_attribute_data(0))
            .unwrap(),
    )))
    .with_metadata(middy::messages::Metadata {
        port: None,
        stream: Some("s".into()),
        timestamp: Some(origin.clone()),
        span: None,
    })
    .unwrap();
    let report = smf::export_event(
        &event,
        &Header::new(0, 1, 480, vec![]).unwrap(),
        &origin,
        0,
        120,
        None,
        true,
    )
    .unwrap();
    assert_eq!(
        report.status,
        translation::TranslationStatus::ContextRequired
    );
    assert!(report.reason.contains("group"));
}
