use middy::messages::Message;
use middy::{
    archive::{self, Record},
    events::{Clock, Payload, Rational, Timestamp},
    messages::{AnyMessage, NoteOn},
};
use std::io::{self, Cursor};

#[test]
fn memory_recorder_rejects_invalid_descriptors_at_construction() {
    let mut descriptors = records();
    descriptors.truncate(2);
    descriptors.push(descriptors[1].clone());
    let Err(error) = archive::Recorder::memory(descriptors, false) else {
        panic!("accepted a duplicate stream");
    };
    assert!(error.to_string().contains("duplicate stream"));
}

#[test]
fn memory_recorder_rejects_undeclared_streams_and_clocks_and_keeps_a_writable_prefix() {
    use std::time::Duration;

    let data = records();
    let Record::Event(event) = &data[2] else {
        panic!("fixture must contain an event");
    };
    let timestamp = event.timestamp().cloned().unwrap();
    let other_clock = Clock::new("other".into(), 1, 1000, "monotonic".into(), None).unwrap();
    let other_stream = Record::Stream {
        id: "other".into(),
        label: "second source".into(),
        clock_identity: Some(timestamp.clock.identity().into()),
    };
    let with_metadata = |stream: &str, timestamp| {
        Record::Event(Box::new(
            (**event)
                .clone()
                .with_metadata(middy::messages::Metadata {
                    stream: Some(stream.into()),
                    timestamp: Some(timestamp),
                    ..Default::default()
                })
                .unwrap(),
        ))
    };
    let second_event = with_metadata("other", timestamp.clone());
    for (record, error) in [
        (
            with_metadata("source/undeclared", timestamp.clone()),
            "event stream is undeclared",
        ),
        (
            with_metadata(
                "source",
                Timestamp {
                    ticks: 0,
                    clock: other_clock,
                },
            ),
            "timestamp clock is undeclared",
        ),
    ] {
        let recorder = archive::Recorder::memory(data[..2].to_vec(), false).unwrap();
        assert!(recorder.record(data[2].clone()));
        assert!(recorder.record(other_stream.clone()));
        assert!(recorder.record(second_event.clone()));
        assert!(!recorder.record(record));
        let report = recorder.stop(Duration::ZERO).unwrap();
        assert!(!report.complete);
        assert!(report.failure.unwrap().contains(error));
        let prefix = recorder.records().unwrap();
        assert_eq!(&prefix[..3], &data[..3]);
        assert_eq!(prefix[3..5], [other_stream.clone(), second_event.clone()]);
        let mut writer = archive::Writer::new(io::sink(), 4096).unwrap();
        for record in &prefix {
            writer.write(record).unwrap();
        }
        writer.finish(false, error).unwrap();
    }
}

#[test]
fn memory_recording_payload_limit_can_be_smaller_than_a_file_trailer() {
    let stream = Record::Stream {
        id: "s".into(),
        label: String::new(),
        clock_identity: None,
    };
    let recorder =
        archive::Recorder::memory_with_limits(vec![stream.clone()], 12, 1, 12, false).unwrap();
    assert!(recorder.stop(std::time::Duration::ZERO).unwrap().complete);
    assert_eq!(recorder.records().unwrap(), [stream]);
}

#[test]
fn archive_writer_checks_minimum_and_closes_after_oversized_trailer() {
    let mut bytes = vec![];
    let Err(error) = archive::Writer::new(&mut bytes, 14) else {
        panic!("accepted a limit smaller than the fixed trailer");
    };
    assert!(error.to_string().contains("15-byte trailer"));
    assert!(bytes.is_empty());

    let mut writer = archive::Writer::new(&mut bytes, 16).unwrap();
    let error = writer.finish(false, "é").unwrap_err();
    assert!(error.to_string().contains("trailer exceeds"));
    let error = writer.finish(true, "").unwrap_err();
    assert!(error.to_string().contains("writer closed or failed"));
    assert_eq!(bytes, archive::MAGIC);

    let mut bytes = vec![];
    archive::Writer::new(&mut bytes, 15)
        .unwrap()
        .finish(true, "")
        .unwrap();
    let mut reader = archive::Reader::new(bytes.as_slice(), 15, false).unwrap();
    assert!(reader.next().is_none() && reader.complete);
}

#[test]
fn recorder_report_preserves_finalization_failure_after_an_earlier_failure() {
    struct RejectFlush;
    impl io::Write for RejectFlush {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("could not flush archive"))
        }
    }

    let recorder =
        archive::Recorder::new(RejectFlush, vec![], 4096, 8, 4096, false, false).unwrap();
    recorder.fail("input transport failed".into());
    let report = recorder.stop(std::time::Duration::from_secs(1)).unwrap();
    assert!(!report.complete);
    let failure = report.failure.unwrap();
    assert!(failure.contains("input transport failed"));
    assert!(failure.contains("could not flush archive"));
}

fn records() -> Vec<Record> {
    let c = Clock::new(
        "clock".into(),
        1,
        1_000_000_000,
        "monotonic".into(),
        Some(1),
    )
    .unwrap();
    vec![
        Record::Clock(c.clone()),
        Record::Stream {
            id: "source".into(),
            label: "keys".into(),
            clock_identity: None,
        },
        Record::Event(Box::new(
            (Payload::Message(AnyMessage::NoteOn(
                NoteOn::new(127)
                    .and_then(|m| m.with_velocity(127))
                    .and_then(|m| m.with_channel(16))
                    .unwrap(),
            )))
            .with_metadata(middy::messages::Metadata {
                port: None,
                stream: Some("source".into()),
                timestamp: Some(Timestamp {
                    ticks: i64::MIN,
                    clock: c,
                }),
                span: None,
            })
            .unwrap(),
        )),
        Record::Opaque {
            kind: 100,
            data: vec![0, 255],
        },
        Record::Gap {
            stream: "source".into(),
            lost: 2,
            reason: "overflow".into(),
        },
    ]
}
fn saved() -> Vec<u8> {
    let mut bytes = vec![];
    {
        let mut w = archive::Writer::new(&mut bytes, 1024).unwrap();
        for r in records() {
            assert_eq!(
                archive::payload_size(&r).unwrap(),
                archive::encode(&r).unwrap().len()
            );
            w.write(&r).unwrap();
        }
        w.finish(true, "").unwrap();
    }
    bytes
}

#[test]
fn fourteen_bit_controller_retains_the_existing_command_encoding_and_budget() {
    use middy::messages::{AnyCommand, ControlChange, Metadata};
    let value = ControlChange::new_with_resolution(7, 10000, 14)
        .unwrap()
        .with_channel(2)
        .unwrap();
    let metadata = Metadata {
        port: None,
        stream: Some("source".into()),
        ..Metadata::default()
    };
    let message = Record::Event(Box::new(
        Payload::from(AnyMessage::ControlChange(value.clone()))
            .with_metadata(metadata.clone())
            .unwrap(),
    ));
    let command = Record::Event(Box::new(
        Payload::Command(AnyCommand::ControlChange(value))
            .with_metadata(metadata)
            .unwrap(),
    ));
    let bytes = archive::encode(&message).unwrap();
    assert_eq!(bytes, archive::encode(&command).unwrap());
    assert_eq!(archive::payload_size(&message).unwrap(), bytes.len());
}
#[test]
fn decoded_messages_share_declared_source_and_clock_descriptions() {
    let records = records();
    let mut bytes = Vec::new();
    let mut writer = archive::Writer::new(&mut bytes, 1024).unwrap();
    for record in [&records[0], &records[1], &records[2], &records[2]] {
        writer.write(record).unwrap();
    }
    writer.finish(true, "").unwrap();
    let decoded = archive::Reader::new(bytes.as_slice(), 1024, false)
        .unwrap()
        .collect::<io::Result<Vec<_>>>()
        .unwrap();
    let (Record::Event(first), Record::Event(second)) = (&decoded[2], &decoded[3]) else {
        panic!("expected two message records");
    };
    assert!(std::sync::Arc::ptr_eq(
        first.metadata().unwrap().stream.as_ref().unwrap(),
        second.metadata().unwrap().stream.as_ref().unwrap(),
    ));
    assert!(std::ptr::eq(
        first.timestamp().unwrap().clock.identity(),
        second.timestamp().unwrap().clock.identity(),
    ));
    assert_eq!(decoded[2], records[2]);
    assert_eq!(decoded[3], records[2]);
}

#[test]
fn archive_integrity_order_exact_time_and_verified_recovery() {
    assert_eq!(archive::crc32(b"123456789"), 0xcbf43926);
    let b = saved();
    let mut r = archive::Reader::new(Cursor::new(&b), 1024, true).unwrap();
    assert_eq!(
        r.by_ref().collect::<io::Result<Vec<_>>>().unwrap(),
        records()
    );
    assert!(r.complete);
    assert!(r.failure.is_none());
    for cut in 12..b.len() {
        let mut r = archive::Reader::new(Cursor::new(&b[..cut]), 1024, true).unwrap();
        let prefix: Vec<_> = r.by_ref().map_while(Result::ok).collect();
        assert!(prefix.len() <= records().len());
        assert!(!r.complete && r.failure.is_some());
        assert!(archive::Reader::new(Cursor::new(&b[..cut]), 1024, true)
            .unwrap()
            .collect::<io::Result<Vec<_>>>()
            .is_err());
    }
    let mut corrupt = b.clone();
    corrupt[20] ^= 1;
    let mut r = archive::Reader::new(Cursor::new(corrupt), 1024, true).unwrap();
    assert!(r.next().unwrap().is_err());
    assert!(r.next().is_none());
    assert!(r.failure.as_ref().unwrap().contains("CRC"));
    assert!(archive::Reader::new(Cursor::new(&b), 2, true)
        .unwrap()
        .next()
        .unwrap()
        .is_err());
    let mut oversized = archive::MAGIC.to_vec();
    oversized.extend(u32::MAX.to_be_bytes());
    assert!(archive::Reader::new(Cursor::new(oversized), 1024, true)
        .unwrap()
        .next()
        .unwrap()
        .is_err());
}
#[test]
fn archive_declared_identity_completion_and_future_records_are_explicit() {
    let mut b = vec![];
    {
        let mut w = archive::Writer::new(&mut b, 1024).unwrap();
        for r in records().into_iter().take(3) {
            w.write(&r).unwrap();
        }
        w.finish(false, "lost input").unwrap();
    }
    let mut r = archive::Reader::new(Cursor::new(&b), 1024, false).unwrap();
    assert_eq!(r.by_ref().map_while(Result::ok).count(), 3);
    assert!(!r.complete);
    assert!(r.failure.as_ref().unwrap().contains("lost input"));
    let mut w = archive::Writer::new(vec![], 1024).unwrap();
    assert!(w.write(&records().remove(2)).is_err());
    assert!(w.finish(true, "").is_err());
    let b = saved();
    assert!(archive::Reader::new(Cursor::new(b), 1024, false)
        .unwrap()
        .collect::<io::Result<Vec<_>>>()
        .is_err());
}
#[test]
fn rational_arithmetic_and_rounding_never_use_floating_seconds() {
    let r = Rational::new(3, 2).unwrap();
    assert!(r.round(false).is_err());
    assert_eq!(r.round(true).unwrap(), (2, Rational::new(1, 2).unwrap()));
    assert_eq!(Rational::new(-3, 2).unwrap().round(true).unwrap().0, -2);
    assert_eq!(Rational::new(5, 2).unwrap().round(true).unwrap().0, 2);
    let c = Clock::new("c".into(), 1001, 30000, "SMPTE".into(), None).unwrap();
    assert_eq!(
        (Timestamp {
            ticks: 30000,
            clock: c
        })
        .seconds()
        .unwrap(),
        Rational::new(1001, 1).unwrap()
    );
    let fractional = Timestamp {
        ticks: -1,
        clock: Clock::new("fractional".into(), 1001, 30000, "SMPTE".into(), None).unwrap(),
    };
    assert_eq!(
        fractional.seconds().unwrap(),
        Rational::new(-1001, 30000).unwrap()
    );
    let disabled = Timestamp {
        ticks: 1,
        clock: fractional
            .clock
            .with_transport(middy::Backend::CoreMidi, middy::TimestampMode::Off),
    };
    assert_eq!(
        disabled.seconds().unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
    assert!(Rational::new(i128::MAX, 1).unwrap().multiply(2, 1).is_err());
}

#[test]
fn opaque_records_cannot_replace_known_descriptors() {
    let mut bytes = vec![];
    let mut writer = archive::Writer::new(&mut bytes, 4096).unwrap();
    let record = Record::Opaque {
        kind: 1,
        data: vec![],
    };
    assert!(writer
        .write(&record)
        .unwrap_err()
        .to_string()
        .contains("reserved"));
    assert!(writer.finish(true, "").is_err());
    writer.finish(false, "rejected reserved record").unwrap();
    let mut reader = archive::Reader::new(bytes.as_slice(), 4096, true).unwrap();
    assert!(reader
        .next()
        .unwrap()
        .unwrap_err()
        .to_string()
        .contains("incomplete capture"));
}

#[test]
fn independent_v2_vectors_validate_future_headers_and_preserve_exact_bytes() {
    for line in include_str!("fixtures/archive-v2.txt").lines() {
        if line.starts_with('#') {
            continue;
        }
        let fields: Vec<_> = line.split('|').collect();
        let (name, expected, encoded) = (fields[0], fields[1], fields[2]);
        let bytes: Vec<_> = (0..encoded.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).unwrap())
            .collect();
        let mut reader = archive::Reader::new(Cursor::new(&bytes), 4096, true).unwrap();
        let result = reader.by_ref().collect::<io::Result<Vec<_>>>();
        if expected != "valid" {
            assert!(result.unwrap_err().to_string().contains(expected), "{name}");
            assert!(!reader.complete);
            assert!(reader.failure.unwrap().contains(expected), "{name}");
            continue;
        }
        let records = result.unwrap();
        assert!(reader.complete && reader.failure.is_none(), "{name}");
        let mut rewritten = vec![];
        let mut writer = archive::Writer::new(&mut rewritten, 4096).unwrap();
        for record in &records {
            writer.write(record).unwrap();
        }
        writer.finish(true, "").unwrap();
        assert_eq!(rewritten, bytes, "{name}");
        if name.starts_with("future-") {
            let mut writer = archive::Writer::new(Vec::new(), 4096).unwrap();
            assert!(writer.write(records.last().unwrap()).is_err(), "{name}");
        }
        if name == "unknown-backend" {
            let strict = archive::Reader::new(Cursor::new(&bytes), 4096, false)
                .unwrap()
                .collect::<io::Result<Vec<_>>>()
                .unwrap();
            let [Record::Clock(clock), _, Record::Event(note)] = strict.as_slice() else {
                panic!("expected clock, stream and event")
            };
            assert_eq!(&note.timestamp().unwrap().clock, clock);
            assert_eq!(clock.mode(), Some(middy::TimestampMode::Absolute));
            assert_eq!(
                clock.backend().unwrap_err().to_string(),
                "unknown saved native backend 12345"
            );
        }
        if name.starts_with("future-") {
            assert!(matches!(
                records.last(),
                Some(Record::Opaque { kind: 3, .. })
            ));
            assert!(archive::Reader::new(Cursor::new(&bytes), 4096, false)
                .unwrap()
                .collect::<io::Result<Vec<_>>>()
                .is_err());
        }
    }
}

#[test]
fn parameter_steps_keep_the_existing_archive_ids_and_fields() {
    use middy::{
        controls::{ParameterFamily, StepDirection},
        messages::{AnyCommand, ParameterStep},
    };
    for (id, family, direction) in [
        (4u16, ParameterFamily::Rpn, StepDirection::Increment),
        (5, ParameterFamily::Rpn, StepDirection::Decrement),
        (6, ParameterFamily::Nrpn, StepDirection::Increment),
        (7, ParameterFamily::Nrpn, StepDirection::Decrement),
    ] {
        let step = ParameterStep::new(7)
            .unwrap()
            .with_family(family)
            .unwrap()
            .with_direction(direction)
            .with_channel(2)
            .unwrap();
        let event = Payload::Command(AnyCommand::ParameterStep(step))
            .with_stream("s")
            .unwrap();
        let mut expected = vec![0, 3, 0, 0, 0, 1, b's', 0, 0, 3, 0];
        expected.extend(id.to_be_bytes());
        expected.extend(2i64.to_be_bytes());
        expected.extend(7i64.to_be_bytes());
        let record = Record::Event(Box::new(event));
        assert_eq!(archive::encode(&record).unwrap(), expected);
        assert_eq!(archive::payload_size(&record).unwrap(), expected.len());

        let mut writer = archive::Writer::new(io::sink(), expected.len()).unwrap();
        writer
            .write(&Record::Stream {
                id: "s".into(),
                label: String::new(),
                clock_identity: None,
            })
            .unwrap();
        writer.write(&record).unwrap();
        writer.finish(true, "").unwrap();
    }
}
#[test]
fn archive_descriptor_limit_can_be_raised_on_both_sides() {
    let descriptor_limit = archive::DEFAULT_DESCRIPTOR_LIMIT + 1;
    let limits = archive::Limits {
        descriptor_limit,
        ..Default::default()
    };
    let mut bytes = Cursor::new(Vec::new());
    let mut writer = middy::Writer::new(&mut bytes, "middy", limits).unwrap();
    for index in 0..descriptor_limit {
        writer
            .write(&Record::Stream {
                id: index.to_string(),
                label: String::new(),
                clock_identity: None,
            })
            .unwrap();
    }
    writer.finish().unwrap();
    let bytes = bytes.into_inner();
    let mut reader = middy::Reader::new(&bytes[..], limits, false).unwrap();
    assert_eq!(
        reader
            .by_ref()
            .collect::<io::Result<Vec<_>>>()
            .unwrap()
            .len(),
        descriptor_limit
    );
    assert!(reader.complete());
    let error = archive::Reader::new(&bytes[..], archive::Limits::default(), false)
        .unwrap()
        .collect::<io::Result<Vec<_>>>()
        .unwrap_err();
    assert!(error.to_string().contains("descriptor count limit (4096)"));
}

#[test]
fn grouped_dump_and_short_events_round_trip_through_one_writer() {
    let dump = middy::SysEx::new(vec![0x7d; 65536])
        .unwrap()
        .with_group(16)
        .unwrap()
        .with_stream("source")
        .unwrap();
    let mut expected = records();
    expected.insert(2, Record::Event(Box::new(dump.into())));
    let mut bytes = Vec::new();
    let mut writer = archive::Writer::new(&mut bytes, 131072).unwrap();
    for record in &expected {
        writer.write(record).unwrap();
    }
    writer.finish(true, "").unwrap();
    let decoded = archive::Reader::new(&bytes[..], 131072, true)
        .unwrap()
        .collect::<io::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(decoded, expected);
}
