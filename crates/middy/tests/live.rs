use middy::messages::Message;
use middy::{
    archive as recording,
    archive::{self, Record},
    events::{self as playback, Cancellation},
    events::{Clock, Payload, Rational, Timestamp},
    events::{InputItem as Item, PacketDecoder as Decoder, StreamDiagnosticKind as DiagnosticKind},
    messages::{AnyMessage, NoteOn},
    testing::ManualClock,
    transport::{Encoding, Packet},
};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn reading_the_stream_leaves_input_configurable() {
    let mut input = middy::Input::new();
    let id = input.stream().unwrap().to_owned();
    let mut input = input.with_subprocess(true).unwrap();
    assert_eq!(input.stream().unwrap(), id);
}

fn clock() -> Clock {
    Clock::new(
        "c".into(),
        1,
        1_000_000_000,
        "backend_absolute".into(),
        None,
    )
    .unwrap()
    .with_transport(middy::Backend::CoreMidi, middy::TimestampMode::Absolute)
}
fn event(ticks: i64) -> Payload {
    (Payload::Message(AnyMessage::NoteOn(
        NoteOn::new(60)
            .and_then(|m| m.with_velocity(100))
            .and_then(|m| m.with_channel(1))
            .unwrap(),
    )))
    .with_metadata(middy::messages::Metadata {
        port: None,
        stream: Some("s".into()),
        timestamp: Some(Timestamp {
            ticks,
            clock: clock(),
        }),
        span: None,
    })
    .unwrap()
}
#[test]
fn rejected_packet_clocks_do_not_advance_the_decoder() {
    let mut decoder = Decoder::new("s".into(), Encoding::Midi1Bytes, 1024).unwrap();
    let mut packet = middy::ReceivedPacket {
        packet: Packet::Bytes(vec![0xf8]),
        clock: Clock::new("wrong".into(), 1, 1000, "source".into(), Some(1))
            .unwrap()
            .with_transport(middy::Backend::CoreMidi, middy::TimestampMode::Absolute),
        timestamp_ns: Some(1_000_000),
        sequence: Some(0),
    };
    assert_eq!(packet.clock.resolution_ns(), Some(1_000_000));
    assert!(decoder.feed(&packet).is_err());
    packet.clock = clock().with_transport(middy::Backend::CoreMidi, middy::TimestampMode::Off);
    assert!(decoder.feed(&packet).is_err());
    packet.clock = clock();
    let items = decoder.feed(&packet).unwrap();
    let [Item::Message(event)] = items.as_slice() else {
        panic!()
    };
    assert_eq!(
        event.timestamp().unwrap().seconds().unwrap(),
        Rational::new(1, 1000).unwrap()
    );
}

#[test]
fn completion_timestamps_and_spans_survive_realtime_and_running_status() {
    let port =
        middy::events::PortInfo::new("Keyboard".into(), middy::Backend::CoreMidi, 1).unwrap();
    let mut d = Decoder::new("s".into(), Encoding::Midi1Bytes, 1024)
        .unwrap()
        .with_port(port);
    assert!(d
        .feed(&middy::ReceivedPacket {
            packet: Packet::Bytes(vec![0x90, 60]),
            clock: clock(),
            timestamp_ns: Some(10),
            sequence: Some(0)
        })
        .unwrap()
        .is_empty());
    let out = d
        .feed(&middy::ReceivedPacket {
            packet: Packet::Bytes(vec![0xf8, 100, 61, 101]),
            clock: clock(),
            timestamp_ns: Some(20),
            sequence: Some(1),
        })
        .unwrap();
    assert_eq!(out.len(), 3);
    let Item::Message(e) = &out[1] else { panic!() };
    assert_eq!(e.timestamp().unwrap().ticks, 20);
    let span = e.span().unwrap();
    assert_eq!((span.first_packet, span.last_packet), (0, 1));
    assert_eq!(span.first_timestamp.as_ref().unwrap().ticks, 10);
    let Item::Message(rt) = &out[0] else { panic!() };
    assert_eq!(rt.span().unwrap().first_packet, 1);
    let Item::Message(running) = &out[2] else {
        panic!()
    };
    assert_eq!(running.span().unwrap().first_packet, 1);
    assert!(Arc::ptr_eq(
        e.metadata().unwrap().stream.as_ref().unwrap(),
        running.metadata().unwrap().stream.as_ref().unwrap(),
    ));
    assert!(Arc::ptr_eq(
        e.metadata().unwrap().port.as_ref().unwrap(),
        running.metadata().unwrap().port.as_ref().unwrap(),
    ));
    assert!(d.finish().is_empty());
}
#[test]
fn gaps_protocol_errors_and_clock_changes_cannot_join_old_fragments() {
    let mut d = Decoder::new("s".into(), Encoding::Midi1Bytes, 1024).unwrap();
    d.feed(&middy::ReceivedPacket {
        packet: Packet::Bytes(vec![0x90, 60]),
        clock: clock(),
        timestamp_ns: Some(1),
        sequence: Some(0),
    })
    .unwrap();
    let out = d
        .feed(&middy::ReceivedPacket {
            packet: Packet::Bytes(vec![100]),
            clock: clock(),
            timestamp_ns: Some(2),
            sequence: Some(2),
        })
        .unwrap();
    assert!(matches!(&out[0],Item::Diagnostic(v)if v.kind==DiagnosticKind::Loss&&v.lost==1));
    assert!(out.iter().all(|v| !matches!(v, Item::Message(_))));
    let c = Clock::new(
        "new".into(),
        1,
        1_000_000_000,
        "backend_absolute".into(),
        None,
    )
    .unwrap()
    .with_transport(middy::Backend::CoreMidi, middy::TimestampMode::Absolute);
    let out = d
        .feed(&middy::ReceivedPacket {
            packet: Packet::Bytes(vec![0x90, 60, 100]),
            clock: c,
            timestamp_ns: None,
            sequence: Some(3),
        })
        .unwrap();
    assert!(matches!(&out[0],Item::Diagnostic(v)if v.kind==DiagnosticKind::ClockChange));
    let Item::Message(e) = &out[1] else { panic!() };
    assert!(e.timestamp().is_none());
    let mut d = Decoder::new("u".into(), Encoding::Ump, 1024).unwrap();
    assert!(d
        .feed(&middy::ReceivedPacket {
            packet: Packet::Ump(vec![0x40903c00]),
            clock: clock(),
            timestamp_ns: Some(4),
            sequence: Some(0)
        })
        .unwrap()
        .is_empty());
    let out = d
        .feed(&middy::ReceivedPacket {
            packet: Packet::Ump(vec![0xffff0000]),
            clock: clock(),
            timestamp_ns: Some(5),
            sequence: Some(1),
        })
        .unwrap();
    let Item::Message(e) = &out[0] else { panic!() };
    assert_eq!(e.span().unwrap().first_packet, 0);
}
#[test]
fn scheduler_keeps_absolute_order_reports_lateness_and_stops_at_failure() {
    let mut clock = ManualClock::new(7);
    let sending = clock.clone();
    let mut sent = Vec::new();
    let report = playback::play(
        vec![Ok(event(100)), Ok(event(100)), Ok(event(120))].into_iter(),
        playback::PlaybackPlan::new(
            Timestamp {
                ticks: 100,
                clock: self::clock(),
            },
            vec![],
            false,
        )
        .unwrap(),
        &mut clock,
        &Cancellation::default(),
        |item| {
            sent.push(item.timestamp().unwrap().ticks);
            sending.advance(7).unwrap();
            Ok::<_, io::Error>(())
        },
        true,
    )
    .unwrap();
    assert_eq!(clock.deadlines_ns(), &[7, 7, 27]);
    assert_eq!(report.sent_events, 3);
    assert_eq!(report.max_lateness_ns, 7);
    assert_eq!(sent, [100, 100, 120]);
    let lateness = report.lateness.as_ref().unwrap();
    assert_eq!(lateness.count(), 3);
    assert_eq!(lateness.sum_ns(), 7);
    assert_eq!(lateness.buckets()[0], 2);
    let mut sent = 0;
    let failure = playback::play(
        vec![Ok(event(0)), Ok(event(1)), Ok(event(2))].into_iter(),
        playback::PlaybackPlan::new(
            Timestamp {
                ticks: 0,
                clock: self::clock(),
            },
            vec![],
            false,
        )
        .unwrap(),
        &mut ManualClock::default(),
        &Cancellation::default(),
        |_| {
            sent += 1;
            if sent == 2 {
                Err(io::Error::other("device failed"))
            } else {
                Ok(())
            }
        },
        true,
    )
    .unwrap_err();
    assert!(matches!(failure.cause, playback::PlaybackCause::Send(_)));
    assert_eq!(failure.report.sent_events, 1);
    assert_eq!(failure.report.lateness.as_ref().unwrap().count(), 1);
    assert_eq!(sent, 2);
    let cancel = Cancellation::default();
    let mut clock = ManualClock::default();
    let report = playback::play(
        [Ok(event(0)), Ok(event(20))].into_iter(),
        playback::PlaybackPlan::new(
            Timestamp {
                ticks: 0,
                clock: self::clock(),
            },
            vec![],
            false,
        )
        .unwrap(),
        &mut clock,
        &cancel,
        |_| {
            cancel.cancel();
            Ok::<_, io::Error>(())
        },
        false,
    )
    .unwrap();
    assert!(report.cancelled);
    assert_eq!(report.sent_events, 1);
    assert_eq!(clock.deadlines_ns(), &[0]);
}
#[test]
fn explicit_mappings_and_quantization_preserve_clock_boundaries() {
    let c = Clock::new("fraction".into(), 1, 3, "test".into(), None).unwrap();
    let mapping = playback::ClockMapping::new(
        c.clone(),
        clock(),
        Rational::new(1, 1).unwrap(),
        Rational::new(0, 1).unwrap(),
        None,
    )
    .unwrap();
    let mut p = playback::PlaybackPlan::new(
        Timestamp {
            ticks: 0,
            clock: clock(),
        },
        vec![mapping],
        false,
    )
    .unwrap();
    let mut a = event(0);
    a = a
        .with_timestamp(Timestamp {
            ticks: 0,
            clock: c.clone(),
        })
        .unwrap();
    assert_eq!(p.deadline(&a).unwrap().delay_ns, 0);
    a = a
        .clone()
        .with_timestamp(Timestamp {
            ticks: 1,
            ..a.timestamp().unwrap().clone()
        })
        .unwrap();
    assert!(p.deadline(&a).is_err());
    let mut p = playback::PlaybackPlan::new(
        Timestamp {
            ticks: 0,
            clock: c.clone(),
        },
        vec![],
        true,
    )
    .unwrap();
    a = a
        .clone()
        .with_timestamp(Timestamp {
            ticks: 0,
            ..a.timestamp().unwrap().clone()
        })
        .unwrap();
    p.deadline(&a).unwrap();
    a = a
        .clone()
        .with_timestamp(Timestamp {
            ticks: 1,
            ..a.timestamp().unwrap().clone()
        })
        .unwrap();
    let planned = p.deadline(&a).unwrap();
    assert_eq!(planned.delay_ns, 333_333_333);
    assert_eq!(planned.rounding_error_ns, Rational::new(-1, 3).unwrap());
    assert!(playback::PlaybackPlan::new(
        Timestamp {
            ticks: 0,
            clock: clock()
        },
        vec![],
        false
    )
    .unwrap()
    .deadline(&a)
    .is_err());
}
#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);
impl Write for Buffer {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[test]
fn memory_recording_retains_diagnostics_and_stops_admission() {
    let r = recording::Recorder::memory(
        vec![
            Record::Clock(clock()),
            Record::Stream {
                id: "s".into(),
                label: String::new(),
                clock_identity: None,
            },
        ],
        false,
    )
    .unwrap();
    assert!(r.records().is_none());
    assert!(r.record(Record::Event(Box::new(event(1)))));
    assert!(r.record(Record::Gap {
        stream: "s".into(),
        lost: 1,
        reason: "lost input".into()
    }));
    assert!(r.record(Record::Discontinuity {
        stream: "s".into(),
        reason: "clock changed".into()
    }));
    assert!(r.record(Record::Event(Box::new(event(2)))));
    let report = r.stop(Duration::from_secs(1)).unwrap();
    assert!(!report.complete);
    assert_eq!(report.failure.as_deref(), Some("lost input"));
    assert_eq!((report.records, report.gap_records), (6, 1));
    let records = r.records().unwrap();
    assert_eq!(
        records
            .iter()
            .filter(|r| matches!(r, Record::Event(_)))
            .count(),
        2
    );
    assert!(!r.record(Record::Event(Box::new(event(3)))));
    assert_eq!(r.stop(Duration::from_secs(1)).unwrap(), report);
    assert_eq!(r.records().unwrap(), records);
}

#[test]
fn file_recording_counts_automatic_port_metadata_for_written_and_rejected_events() {
    let port =
        middy::events::PortInfo::new("Keyboard".into(), middy::Backend::CoreMidi, 1).unwrap();
    let message = event(1).with_port(port.clone()).unwrap();
    for valid_clock in [false, true] {
        let saved = Arc::new(Mutex::new(vec![]));
        let mut descriptors = vec![Record::Stream {
            id: "s".into(),
            label: String::new(),
            clock_identity: None,
        }];
        if valid_clock {
            descriptors.push(Record::Clock(clock()));
        }
        let recorder = recording::Recorder::new(
            Buffer(Arc::clone(&saved)),
            descriptors,
            1024,
            8,
            8192,
            false,
            false,
        )
        .unwrap();
        assert!(recorder.record(Record::Event(Box::new(message.clone()))));
        let report = recorder.stop(Duration::from_secs(2)).unwrap();
        assert_eq!(report.complete, valid_clock);
        let bytes = saved.lock().unwrap();
        let mut reader = archive::Reader::new(bytes.as_slice(), 1024, false).unwrap();
        let prefix: Vec<_> = reader.by_ref().map_while(Result::ok).collect();
        assert_eq!(reader.complete, valid_clock);
        assert_eq!(report.records, prefix.len() as u64);
        assert!(matches!(
            &prefix[1 + usize::from(valid_clock)],
            Record::Metadata { stream: Some(stream), key, .. }
                if stream == "s" && key == "middy.port"
        ));
        if valid_clock {
            assert_eq!(
                prefix.last().unwrap(),
                &Record::Event(Box::new(message.clone()))
            );
        } else {
            assert!(reader
                .failure
                .unwrap()
                .contains("timestamp clock is undeclared"));
        }
    }
}

#[test]
fn file_recording_keeps_the_full_failure_and_fits_the_trailer() {
    let saved = Arc::new(Mutex::new(vec![]));
    let start = |limit: usize| {
        recording::Recorder::new(
            Buffer(Arc::clone(&saved)),
            vec![],
            limit,
            8,
            1024,
            false,
            false,
        )
    };
    assert!(start(14).is_err());
    assert!(saved.lock().unwrap().is_empty());
    for (limit, expected) in [(15, ""), (17, "A"), (18, "Aé"), (19, "AéB")] {
        saved.lock().unwrap().clear();
        let recorder = start(limit).unwrap();
        recorder.fail("AéB".into());
        let report = recorder.stop(Duration::from_secs(2)).unwrap();
        assert!(!report.complete);
        assert_eq!(report.failure.as_deref(), Some("AéB"));
        assert_eq!(report.records, 0);
        let data = saved.lock().unwrap();
        let mut reader = archive::Reader::new(data.as_slice(), limit, false).unwrap();
        let error = reader.next().unwrap().unwrap_err();
        assert!(error
            .to_string()
            .ends_with(&format!("incomplete capture: {expected}")));
    }

    let mut writer = archive::Writer::new(Vec::new(), 17).unwrap();
    assert!(writer.finish(false, "AéB").is_err());
}

#[test]
fn recording_reports_descriptor_exhaustion_in_its_incomplete_trailer() {
    let saved = Arc::new(Mutex::new(vec![]));
    let recorder = recording::Recorder::new(
        Buffer(Arc::clone(&saved)),
        vec![
            Record::Clock(clock()),
            Record::Stream {
                id: "s".into(),
                label: "keys".into(),
                clock_identity: None,
            },
        ],
        archive::Limits {
            payload_limit: 1024,
            descriptor_limit: 128,
        },
        256,
        8192,
        false,
        false,
    )
    .unwrap();
    let played = Record::Event(Box::new(event(1)));
    assert!(recorder.record(played.clone()));
    for generation in 0..127 {
        assert!(recorder.record(Record::Stream {
            id: format!("stream-{generation}"),
            label: "keys".into(),
            clock_identity: None,
        }));
    }
    let report = recorder.stop(Duration::from_secs(2)).unwrap();
    assert!(!report.complete);
    assert_eq!(report.records, 129);
    let data = saved.lock().unwrap();
    let mut reader = archive::Reader::new(data.as_slice(), 1024, false).unwrap();
    let prefix: Vec<_> = reader.by_ref().map_while(Result::ok).collect();
    assert_eq!(prefix.len(), 129);
    assert_eq!(prefix[2], played);
    let trailer = reader.failure.unwrap();
    assert!(trailer.contains("incomplete capture"));
    let failure = report.failure.as_deref().unwrap();
    assert!(failure.contains("descriptor count limit (128)"));
    assert!(trailer.contains(failure));
}

#[test]
fn recording_finishes_verified_data_and_marks_loss_without_blocking_admission() {
    let saved = Arc::new(Mutex::new(vec![]));
    let r = recording::Recorder::new(
        Buffer(Arc::clone(&saved)),
        vec![
            Record::Clock(clock()),
            Record::Stream {
                id: "s".into(),
                label: "keys".into(),
                clock_identity: None,
            },
        ],
        1024,
        128,
        8192,
        false,
        false,
    )
    .unwrap();
    assert!(r.record(Record::Event(Box::new(event(1)))));
    let report = r.stop(Duration::from_secs(2)).unwrap();
    assert!(report.complete);
    assert!(r.records().is_none());
    assert!(report.pressure.is_none());
    let data = saved.lock().unwrap().clone();
    let mut reader = archive::Reader::new(&data[..], 1024, false).unwrap();
    assert_eq!(reader.by_ref().count(), 3);
    assert!(reader.complete);
    let saved = Arc::new(Mutex::new(vec![]));
    let r = recording::Recorder::new(
        Buffer(Arc::clone(&saved)),
        vec![
            Record::Clock(clock()),
            Record::Stream {
                id: "s".into(),
                label: "".into(),
                clock_identity: None,
            },
        ],
        1024,
        128,
        8192,
        false,
        false,
    )
    .unwrap();
    assert!(!r.record(Record::Gap {
        stream: "s".into(),
        lost: 1,
        reason: "input loss".into()
    }));
    assert!(!r.stop(Duration::from_secs(2)).unwrap().complete);
    assert!(
        archive::Reader::new(&saved.lock().unwrap()[..], 1024, false)
            .unwrap()
            .collect::<io::Result<Vec<_>>>()
            .is_err()
    );
}

#[test]
fn memory_recording_retains_the_accepted_prefix_on_exhaustion() {
    let stream = Record::Stream {
        id: "s".into(),
        label: String::new(),
        clock_identity: None,
    };
    let message = Record::Event(Box::new(
        event(1)
            .with_metadata(middy::messages::Metadata {
                stream: Some("s".into()),
                ..Default::default()
            })
            .unwrap(),
    ));
    let size = archive::encode(&stream).unwrap().len() + archive::encode(&message).unwrap().len();
    for (records, bytes) in [(2, usize::MAX), (8, size)] {
        let recorder =
            recording::Recorder::memory_with(vec![stream.clone()], 1024, records, bytes, true)
                .unwrap();
        assert!(recorder.record(message.clone()));
        assert!(!recorder.record(message.clone()));
        assert!(!recorder.record(message.clone()));
        let report = recorder.stop(Duration::ZERO).unwrap();
        assert!(!report.complete);
        assert_eq!(report.pressure.unwrap().capacity_rejections(), 1);
        let prefix = recorder.take_records().unwrap();
        assert_eq!(report.records, 2);
        assert_eq!(prefix, [stream.clone(), message.clone()]);
        assert!(recorder.take_records().is_none());
    }
}

#[test]
fn memory_recording_retains_failure_marker_only_when_its_full_payload_fits() {
    let stream = Record::Stream {
        id: "s".into(),
        label: String::new(),
        clock_identity: None,
    };
    let reason = "detailed failure reason".repeat(4);
    let marker = Record::Discontinuity {
        stream: "s".into(),
        reason: reason.clone(),
    };
    let marker_size = archive::encode(&marker).unwrap().len();
    let total_size = archive::encode(&stream).unwrap().len() + marker_size;
    for (payload_limit, byte_limit, retained) in [
        (marker_size, total_size, true),
        (marker_size - 1, total_size, false),
        (marker_size, total_size - 1, false),
    ] {
        let recorder = recording::Recorder::memory_with(
            vec![stream.clone()],
            payload_limit,
            2,
            byte_limit,
            false,
        )
        .unwrap();
        recorder.fail(reason.clone());
        let report = recorder.stop(Duration::ZERO).unwrap();
        assert!(!report.complete);
        assert_eq!(report.failure.as_deref(), Some(reason.as_str()));
        let mut expected = vec![stream.clone()];
        if retained {
            expected.push(marker.clone());
        }
        assert_eq!(report.records, expected.len() as u64);
        assert_eq!(recorder.records().unwrap(), expected);
    }
}

#[test]
fn memory_recording_retains_failure_marker_after_validation_rejects_an_event() {
    let stream = Record::Stream {
        id: "s".into(),
        label: String::new(),
        clock_identity: None,
    };
    let recorder = recording::Recorder::memory(vec![stream.clone()], false).unwrap();
    assert!(!recorder.record(Record::Event(Box::new(event(1)))));
    let report = recorder.stop(Duration::ZERO).unwrap();
    let failure = report.failure.unwrap();
    assert!(failure.contains("timestamp clock is undeclared"));
    assert_eq!(report.records, 2);
    assert_eq!(
        recorder.records().unwrap(),
        [
            stream,
            Record::Discontinuity {
                stream: "s".into(),
                reason: failure
            }
        ],
    );
}
#[test]
fn panicking_writer_publishes_a_terminal_report() {
    struct Panics {
        at_flush: bool,
    }
    impl Write for Panics {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            assert!(self.at_flush || std::thread::current().name() != Some("middy recording"));
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            panic!("fixture flush failure")
        }
    }
    for at_flush in [false, true] {
        let recorder =
            recording::Recorder::new(Panics { at_flush }, vec![], 1024, 8, 8192, false, false)
                .unwrap();
        assert!(recorder.record(Record::Clock(clock())));
        let report = recorder.stop(Duration::from_secs(2)).unwrap();
        assert!(!report.complete);
        assert_eq!(report.failure.as_deref(), Some("recording writer panicked"));
        assert_eq!(report.records, u64::from(at_flush));
        assert_eq!(recorder.stop(Duration::ZERO).unwrap(), report);
    }
}

struct GatedWriter {
    buffer: Buffer,
    gate: Arc<(Mutex<(bool, bool)>, std::sync::Condvar)>,
}
impl Write for GatedWriter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let (mut state, changed) = (self.gate.0.lock().unwrap(), &self.gate.1);
        if state.0 {
            state.1 = true;
            changed.notify_all();
            while state.0 {
                state = changed.wait(state).unwrap();
            }
        }
        drop(state);
        self.buffer.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[test]
fn a_blocked_file_cannot_block_record_admission_or_exceed_stop_deadline() {
    let gate = Arc::new((Mutex::new((false, false)), std::sync::Condvar::new()));
    let bytes = Arc::new(Mutex::new(vec![]));
    let r = recording::Recorder::new(
        GatedWriter {
            buffer: Buffer(Arc::clone(&bytes)),
            gate: Arc::clone(&gate),
        },
        vec![
            Record::Clock(clock()),
            Record::Stream {
                id: "s".into(),
                label: "".into(),
                clock_identity: None,
            },
        ],
        1024,
        2,
        8192,
        false,
        true,
    )
    .unwrap();
    gate.0.lock().unwrap().0 = true;
    assert!(r.record(Record::Event(Box::new(event(0)))));
    let (s, wait) = gate
        .1
        .wait_timeout_while(gate.0.lock().unwrap(), Duration::from_secs(2), |s| !s.1)
        .unwrap();
    assert!(!wait.timed_out());
    drop(s);
    assert!(r.record(Record::Event(Box::new(event(1)))));
    assert!(!r.record(Record::Event(Box::new(event(2)))));
    let pressure = r.pressure().unwrap();
    assert_eq!(pressure.accepted_records(), 2);
    assert_eq!(pressure.capacity_rejections(), 1);
    assert_eq!(pressure.peak_reserved_records(), 2);
    assert_eq!(
        pressure.peak_reserved_bytes(),
        2 * archive::encode(&Record::Event(Box::new(event(0))))
            .unwrap()
            .len()
    );
    assert_eq!(
        r.stop(Duration::from_millis(10)).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    gate.0.lock().unwrap().0 = false;
    gate.1.notify_all();
    let report = r.stop(Duration::from_secs(2)).unwrap();
    assert!(!report.complete && report.failure.is_some());
    assert_eq!(report.pressure, Some(pressure));
    assert_eq!(report.records, 4);
    let bytes = bytes.lock().unwrap();
    let mut reader = archive::Reader::new(&bytes[..], 1024, false).unwrap();
    let saved: Vec<_> = reader.by_ref().map_while(Result::ok).collect();
    assert_eq!(saved[3], Record::Event(Box::new(event(1))));
    assert!(!reader.complete);
}

#[test]
fn recording_allocates_only_for_admitted_records() {
    let recorder =
        recording::Recorder::new(io::sink(), vec![], 1024, usize::MAX, 1024, false, false).unwrap();
    assert!(recorder.record(Record::Clock(clock())));
    let report = recorder.stop(Duration::from_secs(2)).unwrap();
    assert!(report.complete);
    assert_eq!(report.records, 1);
}

#[test]
fn playback_timing_does_not_require_a_source_identity() {
    let message = event(0)
        .without_metadata()
        .with_timestamp(Timestamp {
            ticks: 123,
            clock: clock(),
        })
        .unwrap();
    let mut planner =
        playback::PlaybackPlan::new(message.timestamp().unwrap().clone(), vec![], false).unwrap();
    assert_eq!(planner.deadline(&message).unwrap().delay_ns, 0);
    assert_eq!(message.stream(), None);
}
