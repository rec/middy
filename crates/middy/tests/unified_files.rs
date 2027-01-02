use middy::{archive, files, smf, AnyMessage, NoteOn, Reader, Writer};
use std::io::{self, Cursor};

#[test]
fn syx_write_selects_messages_from_a_recording() {
    use middy::events::{Clock, Payload, Timestamp};
    use middy::messages::Message;

    let clock = Clock::new("input".into(), 1, 1_000, "test".into(), None).unwrap();
    let message = middy::SysEx::new(vec![125, 1])
        .unwrap()
        .with_stream("input")
        .unwrap()
        .with_timestamp(Timestamp {
            ticks: 42,
            clock: clock.clone(),
        })
        .unwrap();
    let recording = middy::Recording {
        records: vec![
            archive::Record::Clock(clock),
            archive::Record::Stream {
                id: "input".into(),
                label: "Keyboard".into(),
                clock_identity: Some("input".into()),
            },
            archive::Record::Event(Box::new(Payload::Message(AnyMessage::NoteOn(
                NoteOn::new(60).unwrap(),
            )))),
            archive::Record::Event(Box::new(Payload::Message(AnyMessage::SysEx(message)))),
        ],
        report: archive::RecordingReport {
            complete: true,
            records: 4,
            gap_records: 0,
            failure: None,
            pressure: None,
        },
    };
    let path = output_path("syx");
    middy::write(recording, &path, false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), [240, 125, 1, 247]);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn syx_write_rejects_recording_loss() {
    for diagnostic in [
        archive::Record::Gap {
            stream: "input".into(),
            lost: 1,
            reason: "overflow".into(),
        },
        archive::Record::Discontinuity {
            stream: "input".into(),
            reason: "disconnected".into(),
        },
    ] {
        let path = output_path("syx");
        let error = middy::write([Ok(diagnostic)], &path, false).unwrap_err();
        assert!(error.to_string().contains("gap or discontinuity"));
        assert!(!path.exists());
    }
}

#[test]
fn syx_writers_reject_ump_sysex_packets_and_preserve_backups() {
    use middy::events::Payload;
    use middy::ump::{OpaquePacket, SysEx7Packet, SysEx8Packet};

    let path = output_path("syx");
    let original = [0xf0, 0x7d, 1, 0xf7];
    std::fs::write(&path, original).unwrap();
    let message = middy::SysEx::new(vec![0x7d, 2]).unwrap();
    let mut output = Cursor::new(Vec::new());
    let mut writer = Writer::new(&mut output, "syx", 1024).unwrap();
    for format in 0..=3 {
        let status = (format as u32) << 20;
        let packets = [
            Payload::from(SysEx7Packet::new(1, format, vec![0x7d]).unwrap()),
            Payload::from(SysEx8Packet::new(1, format, 0, vec![0x80], false).unwrap()),
            Payload::from(OpaquePacket::new(vec![0x3000_0000 | status, 0]).unwrap()),
            Payload::from(OpaquePacket::new(vec![0x5001_0000 | status, 0, 0, 0]).unwrap()),
        ];
        for packet in packets {
            let error = writer.write(&packet).unwrap_err();
            assert!(error.to_string().contains("Explicitly convert"));
            let error = middy::write([message.clone().into(), packet], &path, true).unwrap_err();
            assert!(error.to_string().contains("Explicitly convert"));
            assert_eq!(std::fs::read(&path).unwrap(), original);
        }
    }
    for status in [8, 9] {
        let data = OpaquePacket::new(vec![0x5000_0000 | status << 20, 0, 0, 0]).unwrap();
        writer.write(&Payload::from(data)).unwrap();
    }
    writer.finish().unwrap();
    assert!(output.into_inner().is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn write_streams_reader_results_and_selects_the_filename_format() {
    let (_, _, bytes) = fixture();
    let path = output_path("mid");
    let reader = Reader::new(bytes.as_slice(), 1024, false).unwrap();
    middy::write(reader, &path, false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    std::fs::remove_file(path).unwrap();

    let path = output_path("syx");
    let message = middy::SysEx::new(vec![125, 1]).unwrap();
    middy::write([message], &path, false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), [240, 125, 1, 247]);
    std::fs::remove_file(path).unwrap();

    let path = output_path("middy");
    middy::write(
        std::iter::empty::<io::Result<files::Record>>(),
        &path,
        false,
    )
    .unwrap();
    let mut reader = Reader::open(&path).unwrap();
    assert!(reader.next().is_none() && reader.complete());
    drop(reader);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn write_preserves_a_file_created_during_serialization() {
    let path = output_path("syx");
    let source = std::iter::once_with(|| {
        std::fs::write(&path, b"another writer").unwrap();
        middy::SysEx::new(vec![125, 1]).unwrap()
    });
    let error = middy::write(source, &path, false).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&path).unwrap(), b"another writer");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn write_propagates_source_failure_without_claiming_completion() {
    let path = output_path("middy");
    let record = archive::Record::Metadata {
        stream: None,
        timestamp: None,
        key: "title".into(),
        data: vec![1],
    };
    let error = middy::write(
        [
            Ok(record.clone()),
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "source failed",
            )),
        ],
        &path,
        false,
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert!(!path.exists());
    middy::write([Ok(record)], &path, false).unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn bad_trailer_prevents_copy_and_salvage_stays_incomplete() {
    let source = output_path("middy");
    let destination = output_path("middy");
    let record = archive::Record::Metadata {
        stream: None,
        timestamp: None,
        key: "title".into(),
        data: vec![1],
    };
    middy::write([Ok(record)], &source, false).unwrap();
    let mut damaged = std::fs::read(&source).unwrap();
    *damaged.last_mut().unwrap() ^= 1;
    std::fs::write(&source, &damaged).unwrap();
    let reader = Reader::open(&source).unwrap();
    assert!(middy::write(reader.inspect(|_| {}), &destination, false).is_err());
    assert!(!destination.exists());

    let mut reader =
        Reader::new(Cursor::new(damaged), files::DEFAULT_PAYLOAD_LIMIT, false).unwrap();
    let mut writer = Writer::create(&destination).unwrap();
    for record in reader.by_ref().map_while(Result::ok) {
        writer.write(&record).unwrap();
    }
    writer
        .finish_with(false, reader.failure().unwrap())
        .unwrap();
    drop(writer);
    let mut copy = Reader::open(&destination).unwrap();
    assert!(copy.next().unwrap().is_ok());
    assert!(copy.next().unwrap().is_err());
    assert!(!copy.complete());
    drop(copy);
    std::fs::remove_file(source).unwrap();
    std::fs::remove_file(destination).unwrap();
}

#[test]
fn write_checks_the_format_before_overwriting() {
    let path = output_path("txt");
    std::fs::write(&path, b"keep").unwrap();
    assert!(middy::write(std::iter::empty::<io::Result<files::Record>>(), &path, true).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"keep");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn writer_can_replace_existing_path_and_accept_smf_values_directly() {
    let path = output_path("mid");
    let original = b"previous capture";
    std::fs::write(&path, original).unwrap();
    let error = Writer::create(&path).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&path).unwrap(), original);

    let (header, events, expected) = fixture();
    let mut writer = Writer::create_with(&path, true).unwrap();
    writer.write(&header).unwrap();
    for event in events {
        writer.write(&event).unwrap();
    }
    writer.finish().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), expected);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn streaming_writer_validates_minimum_payload_before_opening_paths() {
    for (extension, minimum, message) in [
        ("middy", 15, "15-byte trailer"),
        ("mid", 6, "header size"),
        ("midi", 6, "header size"),
    ] {
        let path = output_path(extension);
        let options = files::WriteOptions {
            overwrite: true,
            payload_limit: minimum - 1,
            ..Default::default()
        };
        let Err(error) = Writer::create_with(&path, options) else {
            panic!("accepted a payload limit below the minimum for {extension}");
        };
        assert!(error.to_string().contains(message));
        assert!(!path.exists());
        std::fs::write(&path, b"keep").unwrap();
        assert!(Writer::create_with(&path, options).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"keep");
        std::fs::remove_file(path).unwrap();

        let mut output = Cursor::new(Vec::new());
        assert!(Writer::new(&mut output, extension, minimum - 1).is_err());
        assert!(output.get_ref().is_empty());
        assert!(Writer::new(&mut output, extension, minimum).is_ok());
    }
}

#[test]
fn ordinary_smf_reads_reject_duplicate_headers() {
    let (_, _, mut bytes) = fixture();
    let header_size = 8 + u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
    bytes.extend_from_within(..header_size);

    let mut reader = smf::Reader::new(bytes.as_slice(), 1024).unwrap();
    let error = reader.by_ref().collect::<io::Result<Vec<_>>>().unwrap_err();
    assert!(error.to_string().contains("duplicate header"));
    assert!(reader.next().is_none());

    let mut reader = Reader::new(bytes.as_slice(), 1024, false).unwrap();
    let error = reader.by_ref().collect::<io::Result<Vec<_>>>().unwrap_err();
    assert!(error.to_string().contains("duplicate header"));
    assert!(!reader.complete());
    assert_eq!(reader.failure(), Some(error.to_string().as_str()));
}

#[test]
fn sysex_backup_overwrite_keeps_the_old_dump_until_success() {
    let path = output_path("syx");
    let old = [0xf0, 0x7d, 1, 0xf7];
    std::fs::write(&path, old).unwrap();
    let message = middy::SysEx::new(vec![0x7d, 2]).unwrap();
    let interrupted = middy::write(
        [Ok(message.clone()), Err(io::Error::other("capture failed"))],
        &path,
        true,
    )
    .unwrap_err();
    assert_eq!(interrupted.to_string(), "capture failed");
    let empty = middy::write([Ok(NoteOn::new(60).unwrap())], &path, true).unwrap_err();
    assert!(empty.to_string().contains("no SysEx messages"));
    assert_eq!(std::fs::read(&path).unwrap(), old);

    middy::write([Ok(message)], &path, true).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), [0xf0, 0x7d, 2, 0xf7]);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn smf_payload_limit_includes_fixed_header() {
    let path = output_path("mid");
    let original = b"previous capture";
    let end = smf::Event {
        track: 0,
        tick: 0,
        record: smf::Record::Meta {
            kind: 47,
            data: vec![],
        },
    };
    for extra in [vec![], vec![1, 2]] {
        let limit = 6 + extra.len();
        let header = smf::Header::new(0, 1, 480, extra).unwrap();
        let mut output = Cursor::new(Vec::new());
        let Err(error) = smf::Writer::new(&mut output, header.clone(), limit - 1) else {
            panic!("accepted an SMF header exceeding the payload limit");
        };
        assert!(error.to_string().contains("header size"));
        assert!(output.into_inner().is_empty());

        std::fs::write(&path, original).unwrap();
        let records = [
            files::Record::Header(header.clone()),
            files::Record::Event(end.clone()),
        ];
        let mut options = files::WriteOptions {
            overwrite: true,
            payload_limit: limit - 1,
            ..Default::default()
        };
        let error = files::write(records.clone(), &path, options).unwrap_err();
        assert!(error.to_string().contains("header size"));
        assert_eq!(std::fs::read(&path).unwrap(), original);

        options.payload_limit = limit;
        files::write(records, &path, options).unwrap();
        let reader = smf::Reader::new(std::fs::File::open(&path).unwrap(), limit).unwrap();
        assert_eq!(reader.header, header);
        assert_eq!(
            reader.collect::<io::Result<Vec<_>>>().unwrap(),
            [end.clone()]
        );
    }
    std::fs::remove_file(path).unwrap();
}

fn output_path(extension: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "middy-write-{}-{}.{extension}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn fixture() -> (smf::Header, Vec<smf::Event>, Vec<u8>) {
    let header = smf::Header::new(1, 2, 480, vec![1, 2]).unwrap();
    let records = vec![
        smf::Event {
            track: 0,
            tick: 0,
            record: smf::Record::Chunk {
                id: *b"JUNK",
                data: vec![1, 2],
            },
        },
        smf::Event {
            track: 0,
            tick: 0,
            record: smf::Record::Meta {
                kind: 81,
                data: vec![7, 161, 32],
            },
        },
        smf::Event {
            track: 0,
            tick: 0,
            record: smf::Record::Message(AnyMessage::NoteOn(
                NoteOn::new(120).unwrap().with_channel(1).unwrap(),
            )),
        },
        smf::Event {
            track: 0,
            tick: 480,
            record: smf::Record::Meta {
                kind: 47,
                data: vec![],
            },
        },
        smf::Event {
            track: 1,
            tick: 0,
            record: smf::Record::Message(AnyMessage::NoteOn(
                NoteOn::new(60).unwrap().with_channel(10).unwrap(),
            )),
        },
        smf::Event {
            track: 1,
            tick: 1,
            record: smf::Record::SysEx {
                status: 240,
                data: vec![125, 1],
            },
        },
        smf::Event {
            track: 1,
            tick: 2,
            record: smf::Record::SysEx {
                status: 247,
                data: vec![2, 247],
            },
        },
        smf::Event {
            track: 1,
            tick: 480,
            record: smf::Record::Meta {
                kind: 47,
                data: vec![],
            },
        },
    ];
    let mut bytes = Cursor::new(Vec::new());
    let mut writer = smf::Writer::new(&mut bytes, header.clone(), 1024).unwrap();
    for event in &records {
        writer.write(event).unwrap();
    }
    writer.finish().unwrap();
    (header, records, bytes.into_inner())
}

#[test]
fn unified_loop_preserves_file_structure_and_transposes_only_selected_channels() {
    let (header, mut expected, bytes) = fixture();
    let mut source = Reader::new(bytes.as_slice(), 1024, false).unwrap();
    let mut output = Cursor::new(Vec::new());
    {
        let mut writer = Writer::new(&mut output, "mid", 1024).unwrap();
        for record in &mut source {
            let mut record = record.unwrap();
            if record.channel().unwrap_or(10) != 10 {
                record = record.transpose(7).unwrap();
            }
            writer.write(&record).unwrap();
        }
        writer.finish().unwrap();
    }
    assert!(source.complete());
    assert_eq!(source.failure(), None);
    expected[2] = expected[2].clone().transpose(7).unwrap();
    let reader = smf::Reader::new(Cursor::new(output.into_inner()), 1024).unwrap();
    assert_eq!(reader.header, header);
    assert_eq!(reader.collect::<io::Result<Vec<_>>>().unwrap(), expected);
    assert!(
        matches!(&expected[2].record, smf::Record::Message(AnyMessage::NoteOn(v)) if v.note() == 127)
    );
}

#[test]
fn file_record_transposition_handles_out_of_range_notes() {
    let note = AnyMessage::NoteOn(NoteOn::new(120).unwrap().with_channel(1).unwrap());
    let smf_event = smf::Event {
        track: 0,
        tick: 0,
        record: smf::Record::Message(note.clone()),
    };
    let archive_event = archive::Record::Event(Box::new(note.into()));
    assert!(smf_event.clone().transpose(12).is_none());
    for record in [
        files::Record::Event(smf_event),
        files::Record::Archive(archive_event),
    ] {
        assert!(record.clone().transpose(12).is_none());
        let limited = middy::NoteOverflow::Drop.with_range(0, 119).unwrap();
        assert!(record.clone().transpose_with(0, limited).unwrap().is_none());
        assert!(record
            .clone()
            .transpose_with(12, middy::NoteOverflow::Fail)
            .is_err());
        assert_eq!(
            record
                .clone()
                .transpose_with(12, middy::NoteOverflow::Fold)
                .unwrap(),
            Some(record)
        );
    }
}

#[test]
fn unified_archive_records_keep_completion_and_support_output_sequences() {
    let mut bytes = Cursor::new(Vec::new());
    let records = [files::Record::Archive(archive::Record::Metadata {
        key: "title".into(),
        data: vec![1],
        stream: None,
        timestamp: None,
    })];
    let mut writer = Writer::new(&mut bytes, "middy", 1024).unwrap();
    writer.write(&records[0]).unwrap();
    writer.finish().unwrap();
    let mut reader = Reader::new(bytes.get_ref().as_slice(), 1024, false).unwrap();
    assert_eq!(
        reader.by_ref().collect::<io::Result<Vec<_>>>().unwrap(),
        records
    );
    assert!(reader.complete());
    let reader = Reader::new(bytes.get_ref().as_slice(), 1024, false).unwrap();
    let mut output = middy::Output::new();
    assert_eq!(output.send(reader).unwrap().sent_events, 0);
}

#[test]
fn unified_writer_requires_header_order_and_complete_tracks() {
    let (header, records, _) = fixture();
    let mut writer = Writer::new(Cursor::new(Vec::new()), "mid", 1024).unwrap();
    assert!(writer
        .write(&files::Record::Event(records[1].clone()))
        .is_err());
    writer.write(&files::Record::Header(header)).unwrap();
    assert!(writer.finish().is_err());
    assert!(Writer::new(Cursor::new(Vec::new()), "txt", 1024).is_err());
    let (_, _, bytes) = fixture();
    let mut reader = Reader::new(&bytes[..bytes.len() - 1], 1024, false).unwrap();
    assert!(reader.by_ref().collect::<io::Result<Vec<_>>>().is_err());
    assert!(!reader.complete());
    assert!(reader.failure().is_some());
}
