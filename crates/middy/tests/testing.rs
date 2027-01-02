use middy::messages::Message;
use middy::{
    events::Clock,
    events::InputItem as Item,
    events::{Cancellation, PlaybackClock},
    messages::{NoteOn, Rest, TimedNote},
    testing::{Input, ManualClock, Output},
    transport::{Encoding, Error, Packet},
};
use std::io;
use std::time::Duration;

#[test]
fn input_iteration_polls_immediately_and_reports_terminal_failure_once() {
    let clock = Clock::new("source".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
    let mut source = Input::new("source").unwrap();
    assert!(source.next().is_none());
    assert!(source.items().next().is_none());

    for with_diagnostics in [false, true] {
        let mut source = Input::new("source").unwrap();
        source.lose(1).unwrap();
        source
            .inject(Packet::Bytes(vec![0x90, 0x3c, 0x64]), clock.clone(), None)
            .unwrap();
        source.fail("device failure");
        if with_diagnostics {
            let mut items = source.items();
            assert!(
                matches!(items.next().unwrap().unwrap(), Item::Diagnostic(value) if value.lost == 1)
            );
            assert!(matches!(items.next().unwrap().unwrap(), Item::Message(_)));
            assert!(items
                .next()
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("device failure"));
            assert!(items.next().is_none());
        } else {
            assert!(source.next().unwrap().is_ok());
            assert!(source
                .next()
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("device failure"));
            assert!(source.next().is_none());
        }
        source.close();
        assert!(source.next().is_none());
        assert!(source.items().next().is_none());
    }
}

#[test]
fn playback_output_accepts_live_and_simulated_outputs() {
    fn close_output(output: &mut impl middy::PlaybackOutput) {
        assert!(!output.closed());
        output.close().unwrap();
        assert!(output.closed());
        assert!(matches!(output.silence(), Err(middy::midi::Error::Closed)));
        let note = NoteOn::new(60).unwrap();
        let error = output.send(note.clone()).unwrap_err();
        assert!(matches!(
            error.cause,
            middy::events::PlaybackCause::Send(middy::midi::Error::Closed)
        ));
        assert!(matches!(
            middy::drivers::Sender::send(
                output,
                middy::events::Payload::Message(middy::messages::AnyMessage::NoteOn(note))
            ),
            Err(middy::midi::Error::Closed)
        ));
    }

    close_output(&mut middy::Output::new());
    close_output(&mut Output::new());
}

#[test]
fn playback_output_exposes_configuration_for_live_and_simulated_outputs() {
    fn check_configuration(output: &mut impl middy::PlaybackOutput) {
        assert_eq!(output.encoding(), Encoding::Ump);
        assert_eq!(output.channel(), Some(2));
        assert_eq!(output.bpm(), 90.into());
        assert_eq!(output.bpm_override(), Some(90.into()));
        assert_eq!(output.sequence_event_limit(), 4);
        assert_eq!(output.sequence_byte_limit(), 32);
        output.set_bpm(120).unwrap();
        assert_eq!(output.bpm(), 120.into());
        assert_eq!(output.bpm_override(), Some(120.into()));
        output.clear_bpm();
        assert_eq!(output.bpm_override(), None);
        assert_eq!(output.bpm(), 120.into());
    }

    check_configuration(
        &mut middy::Output::new()
            .with_transport(middy::transport::OutputOptions {
                encoding: Encoding::Ump,
                ..Default::default()
            })
            .unwrap()
            .with_channel(2)
            .unwrap()
            .with_bpm(90)
            .unwrap()
            .with_sequence_event_limit(4)
            .unwrap()
            .with_sequence_byte_limit(32)
            .unwrap(),
    );
    check_configuration(
        &mut Output::with_limits(Encoding::Ump, 8, 1024)
            .unwrap()
            .with_channel(2)
            .unwrap()
            .with_bpm(90)
            .unwrap()
            .with_sequence_event_limit(4)
            .unwrap()
            .with_sequence_byte_limit(32)
            .unwrap(),
    );
}

#[test]
fn playback_output_uses_the_configured_tempo_and_channels() {
    fn play(output: &mut impl middy::midi::PlaybackOutput) {
        output.set_bpm(120).unwrap();
        let note = TimedNote::new(middy::Beats::from(1), 60).unwrap();
        output
            .send_with(note, &middy::PlaybackOptions::default())
            .unwrap();
        output.clear_bpm();
        output.silence_with([2], 1).unwrap();
    }

    let mut output = Output::new();
    play(&mut output);
    assert_eq!(output.clock().now_ns(), 500_000_000);
    assert_eq!(
        output.drain_packets().pop(),
        Some(Packet::Bytes(vec![0xb1, 120, 0]))
    );
}

#[test]
fn cancelled_waits_and_overflow_leave_playback_time_unchanged() {
    let mut clock = ManualClock::new(u64::MAX - 2);
    clock.advance(1).unwrap();
    assert_eq!(clock.now_ns(), u64::MAX - 1);
    assert!(matches!(clock.advance(2), Err(Error::Invalid(_))));
    assert_eq!(clock.now_ns(), u64::MAX - 1);
    let cancel = Cancellation::default();
    assert!(cancel.wait_for(Duration::ZERO));
    cancel.cancel();
    assert!(!cancel.wait_for(Duration::ZERO));
    assert!(!clock.wait_until(u64::MAX, &cancel).unwrap());
    assert_eq!(clock.now_ns(), u64::MAX - 1);
    assert!(clock.deadlines_ns().is_empty());
}
fn clock() -> Clock {
    Clock::new("simulation".into(), 1, 1_000_000_000, "manual".into(), None).unwrap()
}
#[test]
fn monitor_rejects_following_input_and_accepts_a_test_stream() {
    use middy::inspection::{run, Monitor, MonitorOptions};
    let mut monitor = Monitor::new("s".into(), clock(), MonitorOptions::default()).unwrap();
    let error = run(
        &mut monitor,
        &mut middy::midi::Input::new(),
        |_| Ok(()),
        Some(Duration::ZERO),
        None,
        false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("single input"));

    let mut source = Input::new("s").unwrap();
    source
        .inject(Packet::Bytes(vec![0x90, 60, 100]), clock(), None)
        .unwrap();
    let cancel = Cancellation::default();
    let report = run(
        &mut monitor,
        &mut source,
        |_| {
            cancel.cancel();
            Ok(())
        },
        Some(Duration::from_secs(1)),
        Some(&cancel),
        false,
    )
    .unwrap();
    assert!(report.interrupted);
    assert_eq!(report.inspection.records(), 1);
    assert!(!source.snapshot().closed);
}

#[test]
fn test_input_checks_timeout_before_consuming_a_packet() {
    let mut input = Input::new("s").unwrap();
    input
        .inject(Packet::Bytes(vec![0xf8]), clock(), None)
        .unwrap();
    assert!(
        matches!(input.receive(Some(Duration::MAX), None), Err(middy::Error::Io(error)) if error.kind() == io::ErrorKind::InvalidInput)
    );
    assert!(matches!(
        input.receive(Some(Duration::ZERO), None).unwrap(),
        Some(Item::Message(_))
    ));
    assert!(input
        .receive(Some(Duration::from_secs(5)), None)
        .unwrap()
        .is_none());
}

#[test]
fn input_batches_end_at_empty_queue_without_waiting() {
    use middy::{events::Payload, AnyMessage};

    let mut source = Input::new("s").unwrap();
    assert!(source.batches(128).unwrap().next().is_none());
    assert!(source
        .inject(Packet::Bytes(vec![0xf8, 0xfa, 0xfc]), clock(), None)
        .unwrap());
    let batch = source.batches(2).unwrap().next().unwrap().unwrap();
    assert!(matches!(
        batch.as_slice(),
        [
            Payload::Message(AnyMessage::TimingClock(_)),
            Payload::Message(AnyMessage::Start(_))
        ]
    ));
    assert!(matches!(
        source.receive(None, None).unwrap(),
        Some(Item::Message(message)) if matches!(*message, Payload::Message(AnyMessage::Stop(_)))
    ));
    assert!(source.batches(128).unwrap().next().is_none());
}

#[test]
fn dropped_new_packets_advance_sequence_and_silence_still_reports_loss() {
    let mut i = Input::with_limits("s".into(), Encoding::Midi1Bytes, 1, 8, 1024, 64).unwrap();
    assert!(i
        .inject(Packet::Bytes(vec![0x90, 60]), clock(), Some(-10))
        .unwrap());
    assert!(!i
        .inject(Packet::Bytes(vec![100]), clock(), Some(0))
        .unwrap());
    let Item::Diagnostic(loss) = i.receive(None, None).unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(loss.lost, 1);
    assert_eq!(i.snapshot().next_sequence, 2);
    assert!(i
        .inject(Packet::Bytes(vec![0x90, 61, 100]), clock(), Some(5))
        .unwrap());
    let Item::Message(event) = i.receive(None, None).unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(event.span().unwrap().first_packet, 2);
    assert!(i.receive(None, None).unwrap().is_none());
}
#[test]
fn framing_and_overflow_are_shared_and_each_retained_stage_is_bounded() {
    let mut i = Input::with_limits("s".into(), Encoding::Midi1Bytes, 8, 1, 128, 64).unwrap();
    i.inject(
        Packet::Bytes(vec![0x90, 60, 100, 61, 101]),
        clock(),
        Some(12),
    )
    .unwrap();
    let Item::Message(event) = i.receive(None, None).unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(event.timestamp().unwrap().ticks, 12);
    assert!(matches!(i.failure(), Some(Error::Resource(_))));
    assert!(matches!(
        i.receive(None, None),
        Err(middy::Error::Transport(Error::Resource(_)))
    ));
    assert!(matches!(
        i.inject(Packet::Bytes(vec![0xf8]), clock(), None),
        Err(Error::Resource(_))
    ));
    assert_eq!(i.snapshot().dropped_events, 1);
    assert!(i.snapshot().queued_bytes <= 128);
}

#[test]
fn polling_preserves_cancelled_input_and_bounds_each_queue_independently() {
    let mut i = Input::with_limits("s".into(), Encoding::Midi1Bytes, 8, 8, 3, 64).unwrap();
    assert!(i
        .inject(Packet::Bytes(vec![0xf8; 3]), clock(), None)
        .unwrap());
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(matches!(
        i.receive(None, Some(&cancel)),
        Err(middy::Error::Cancelled)
    ));
    assert!(matches!(
        i.receive(None, None).unwrap(),
        Some(Item::Message(_))
    ));
    assert!(i
        .inject(Packet::Bytes(vec![0x90, 60, 100]), clock(), None)
        .unwrap());
    assert_eq!(i.snapshot().queued_bytes, 5);
    for _ in 0..3 {
        assert!(matches!(
            i.receive(None, None).unwrap(),
            Some(Item::Message(_))
        ));
    }
    assert!(i.receive(None, None).unwrap().is_none());
    i.lose(2).unwrap();
    let Item::Diagnostic(d) = i.receive(None, None).unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(d.lost, 2);
}
#[test]
fn output_failure_can_occur_after_acceptance_and_close_preserves_evidence() {
    let mut o = Output::with_limits(Encoding::Midi1Bytes, 1, 3).unwrap();
    o.fail_next_send_with(true, "uncertain").unwrap();
    let failure = o.send(Packet::Bytes(vec![0x90, 60, 100])).unwrap_err();
    assert!(matches!(
        failure.cause,
        middy::events::PlaybackCause::Send(middy::midi::Error::Send(Error::Native(_)))
    ));
    assert_eq!(failure.report.sent_events, 0);
    assert_eq!(o.snapshot().attempts, 1);
    assert_eq!(o.snapshot().accepted, 1);
    assert!(o.send(Packet::Bytes(vec![0x80, 60, 0])).is_err());
    assert_eq!(o.snapshot().attempts, 1);
    o.close().unwrap();
    assert_eq!(o.take_packet(), Some(Packet::Bytes(vec![0x90, 60, 100])));
    assert!(o.take_packet().is_none());
}
#[test]
fn failure_close_capacity_and_manual_time_are_explicit() {
    let c = ManualClock::new(u64::MAX - 1);
    c.advance(1).unwrap();
    assert!(c.advance(1).is_err());
    assert_eq!(c.now_ns(), u64::MAX);
    let mut i = Input::with_limits("s".into(), Encoding::Midi1Bytes, 1, 1, 2, 64).unwrap();
    assert!(!i
        .inject(Packet::Bytes(vec![0x90, 60, 100]), clock(), None)
        .unwrap());
    i.fail("disconnected");
    assert!(matches!(
        i.receive(None, None).unwrap(),
        Some(Item::Diagnostic(_))
    ));
    assert!(matches!(
        i.receive(None, None),
        Err(middy::Error::Transport(Error::Worker(_)))
    ));
    i.close();
    assert!(matches!(i.receive(None, None), Err(middy::Error::Closed)));
    let mut o = Output::with_limits(Encoding::Midi1Bytes, 1, 3).unwrap();
    o.send(Packet::Bytes(vec![0x90, 60, 100])).unwrap();
    let failure = o.send(Packet::Bytes(vec![0x80, 60, 0])).unwrap_err();
    assert!(matches!(
        failure.cause,
        middy::events::PlaybackCause::Send(middy::midi::Error::Send(Error::Resource(_)))
    ));
    assert_eq!(o.snapshot().accepted, 1);
    assert_eq!(o.drain_packets(), [Packet::Bytes(vec![0x90, 60, 100])]);
    o.close().unwrap();
    assert_eq!(o.drain_packets(), [Packet::Bytes(vec![0x80, 60, 0])]);
}

#[test]
fn playback_schedules_notes_and_rest_then_cleans_up_held_notes() {
    let time = ManualClock::new(7);
    let mut output = Output::new()
        .with_channel(2)
        .unwrap()
        .with_clock(time.clone());
    let report = output
        .send((
            TimedNote::new(Duration::from_millis(10), 60).unwrap(),
            Rest::new(Duration::from_millis(5)),
        ))
        .unwrap();
    assert_eq!(report.sent_events, 2);
    assert_eq!(time.now_ns(), 15_000_007);
    assert_eq!(time.deadlines_ns(), [7, 10_000_007, 15_000_007]);
    assert_eq!(
        output.drain_packets(),
        [
            Packet::Bytes(vec![0x91, 60, 90]),
            Packet::Bytes(vec![0x81, 60, 0])
        ]
    );
    let report = output.send(NoteOn::new(62).unwrap()).unwrap();
    assert_eq!(report.max_lateness_ns, 0);
    output.close().unwrap();
    assert_eq!(time.deadlines_ns().last(), Some(&15_000_007));
    assert_eq!(
        output.drain_packets(),
        [
            Packet::Bytes(vec![0x91, 62, 90]),
            Packet::Bytes(vec![0x81, 62, 0])
        ]
    );
}

#[test]
fn mpe_packets_keep_output_cleanup_in_sync() {
    let mut output = Output::new();
    let bend = middy::PitchBend::new()
        .unwrap()
        .with_value(100)
        .unwrap()
        .with_channel(2)
        .unwrap();
    output.send((bend, NoteOn::new(60).unwrap())).unwrap();
    let note = TimedNote::new(Duration::from_millis(10), 65)
        .unwrap()
        .bend(Duration::from_millis(5), 2.0)
        .unwrap();
    output.send(note).unwrap();
    output.send(vec![61u8, 90]).unwrap();
    output.drain_packets();
    output.close().unwrap();
    assert_eq!(output.drain_packets(), [Packet::Bytes(vec![0x80, 60, 0])]);
}

#[test]
fn rejected_mpe_attack_does_not_release_a_held_note() {
    let mut output = Output::new();
    output.send([0x91u8, 65, 90].repeat(4096)).unwrap();
    output.drain_packets();
    let note = TimedNote::new(Duration::from_millis(10), 65)
        .unwrap()
        .bend(Duration::from_millis(5), 2.0)
        .unwrap();
    let failure = output.send(note).unwrap_err();
    assert!(failure.to_string().contains("held note limit"));
    assert!(!output
        .drain_packets()
        .contains(&Packet::Bytes(vec![0x81, 65, 0])));
    output.silence_with([2], 1).unwrap();
    output.close().unwrap();
}

#[test]
fn transpose_preserves_full_note_performance() {
    let note = |pitch| {
        TimedNote::new(middy::Beats::from(1), pitch)
            .unwrap()
            .with_velocity(71)
            .unwrap()
            .with_channel(3)
            .unwrap()
            .with_start(Duration::from_millis(20))
            .bend(Duration::from_millis(5), 2.0)
            .unwrap()
    };
    assert_eq!(note(120).transpose(12), None);
    assert_eq!(
        note(120)
            .transpose_with(12, middy::NoteOverflow::Clip)
            .unwrap(),
        Some(note(127))
    );
    assert!(note(120)
        .transpose_with(12, middy::NoteOverflow::Fail)
        .is_err());
}

#[test]
fn chord_transposes_each_voice_in_order() {
    use middy::{Chord, NoteOverflow};
    let chord = |pitches: &[i64]| {
        Chord::new(
            pitches
                .iter()
                .map(|&n| TimedNote::new(Duration::from_secs(1), n).unwrap()),
        )
    };
    let original = chord(&[110, 115, 120]);
    let register = NoteOverflow::Fold.with_range("C4", "B4").unwrap();
    assert_eq!(
        original.clone().transpose_with(0, register).unwrap(),
        Some(chord(&[62, 67, 60]))
    );
    let limited = NoteOverflow::Drop.with_range(0, 115).unwrap();
    assert_eq!(
        original.clone().transpose_with(0, limited).unwrap(),
        Some(chord(&[110, 115]))
    );
    assert_eq!(original.clone().transpose(12), Some(chord(&[122, 127])));
    assert_eq!(original.clone().transpose(18), None);
    assert_eq!(chord(&[]).transpose(0), None);
    assert_eq!(
        original
            .clone()
            .transpose_with(12, NoteOverflow::Fold)
            .unwrap(),
        Some(chord(&[122, 127, 120]))
    );
    assert_eq!(
        original
            .clone()
            .transpose_with(12, NoteOverflow::Clip)
            .unwrap(),
        Some(chord(&[122, 127, 127]))
    );
    assert!(original.transpose_with(12, NoteOverflow::Fail).is_err());
}

#[test]
fn dropped_chord_notes_do_not_delay_the_next_message() {
    let chord = middy::Chord::new([
        TimedNote::new(middy::Beats::from(1), 110)
            .unwrap()
            .with_velocity(71)
            .unwrap()
            .with_channel(3)
            .unwrap()
            .with_start(Duration::from_millis(20)),
        TimedNote::new(Duration::from_secs(2), 120).unwrap(),
    ]);
    let mut output = Output::new();
    output
        .send((
            chord.clone().transpose(12),
            chord.transpose(18),
            middy::TimingClock::new().unwrap(),
        ))
        .unwrap();
    assert_eq!(output.clock().now_ns(), 520_000_000);
    assert_eq!(
        output.drain_packets(),
        [
            Packet::Bytes(vec![0x92, 122, 71]),
            Packet::Bytes(vec![0x82, 122, 0]),
            Packet::Bytes(vec![0xf8])
        ]
    );
}

#[test]
fn send_skips_transposed_attacks_and_releases_outside_the_range() {
    let mut output = Output::new();
    let report = output
        .send((
            NoteOn::new(115).unwrap().transpose(12),
            NoteOn::new(116).unwrap().transpose(12),
            middy::NoteOff::new(116).unwrap().transpose(12),
            middy::NoteOff::new(115).unwrap().transpose(12),
        ))
        .unwrap();
    assert_eq!(report.sent_events, 2);
    assert_eq!(
        output.drain_packets(),
        [
            Packet::Bytes(vec![0x90, 127, 90]),
            Packet::Bytes(vec![0x80, 127, 0])
        ]
    );
}

#[test]
fn send_ignores_none_in_tuples_and_iterables() {
    let tick = || middy::TimingClock::new().unwrap();
    let mut output = Output::new().with_sequence_event_limit(2).unwrap();
    assert_eq!(output.send(None::<NoteOn>).unwrap().sent_events, 0);
    assert!(output.clock().deadlines_ns().is_empty());
    let report = output
        .send((
            tick(),
            None::<NoteOn>,
            Some(tick()),
            [None, None, None, Some(tick()), None],
        ))
        .unwrap();
    assert_eq!(report.sent_events, 3);
    assert_eq!(output.drain_packets(), vec![Packet::Bytes(vec![0xf8]); 3]);
    let mut baseline = Output::new();
    baseline.send((tick(), Some(tick()), [tick()])).unwrap();
    assert_eq!(
        output.clock().deadlines_ns(),
        baseline.clock().deadlines_ns()
    );
}

#[test]
fn optional_and_fallible_scalars_preflight_together() {
    let mut output = Output::new();
    let first = NoteOn::new(60).unwrap();
    let invalid = Rest::new(Duration::MAX);
    let failure = output
        .send((first.clone(), None::<NoteOn>, invalid))
        .unwrap_err();
    assert_eq!(failure.report.sent_events, 0);
    let error = Err::<NoteOn, _>(io::Error::other("missing note"));
    let failure = output.send((Some(first), error)).unwrap_err();
    assert!(failure.to_string().contains("missing note"));
    assert_eq!(failure.report.sent_events, 0);
    let error = Err::<NoteOn, _>(io::Error::other("unreadable note"));
    let failure = output.send(error).unwrap_err();
    assert!(failure.to_string().contains("unreadable note"));
    assert!(output.drain_packets().is_empty());
}

#[test]
fn optional_timestamped_scalar_plays_immediately() {
    let mut output = Output::new();
    let stamp = |ticks| middy::Timestamp {
        ticks,
        clock: clock(),
    };
    let note = NoteOn::new(60).unwrap().with_timestamp(stamp(100)).unwrap();
    output
        .send_with(
            Some(note),
            &middy::PlaybackOptions {
                origin: Some(stamp(0)),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(output.clock().now_ns(), 0);
    assert_eq!(output.drain_packets(), [Packet::Bytes(vec![0x90, 60, 90])]);
}

#[test]
fn send_keeps_timestamps_across_dropped_messages() {
    let source_clock = clock();
    let source = [None, Some(100), None, Some(130), None]
        .into_iter()
        .map(|tick| {
            tick.map(|ticks| {
                middy::TimingClock::new()
                    .unwrap()
                    .with_timestamp(middy::Timestamp {
                        ticks,
                        clock: source_clock.clone(),
                    })
                    .unwrap()
            })
        });
    let mut output = Output::new();
    assert_eq!(output.send(source).unwrap().sent_events, 2);
    assert_eq!(output.clock().deadlines_ns(), [0, 30]);
}

#[test]
fn twelve_playback_arguments_preserve_independent_timing_origins() {
    let source_clock = clock();
    let timed = |start| {
        [start, start + 10].map(|ticks| {
            middy::TimingClock::new()
                .unwrap()
                .with_timestamp(middy::Timestamp {
                    ticks,
                    clock: source_clock.clone(),
                })
                .unwrap()
        })
    };
    let rest = Rest::new(Duration::from_nanos(5));
    let message = middy::TimingClock::new().unwrap();
    let mut output = Output::new();
    let report = output
        .send((
            timed(100),
            rest,
            message.clone(),
            timed(1),
            rest,
            message.clone(),
            timed(1000),
            rest,
            message.clone(),
            timed(0),
            rest,
            message,
        ))
        .unwrap();
    assert_eq!(report.sent_events, 12);
    assert_eq!(
        output.clock().deadlines_ns(),
        [0, 10, 15, 15, 15, 25, 30, 30, 30, 40, 45, 45, 45, 55, 60, 60],
    );
}

#[test]
fn timed_playback_preserves_the_reason_it_stopped() {
    use middy::{archive::Record, events::StreamDiagnostic, events::StreamDiagnosticKind};

    let message: middy::events::Payload = middy::TimingClock::new()
        .unwrap()
        .with_timestamp(middy::Timestamp {
            ticks: 0,
            clock: clock(),
        })
        .unwrap()
        .into();
    for (barrier, reason) in [
        (
            Record::Gap {
                stream: "s".into(),
                lost: 2,
                reason: "overflow".into(),
            },
            "input loss",
        ),
        (
            Record::Discontinuity {
                stream: "s".into(),
                reason: "restart".into(),
            },
            "a discontinuity",
        ),
        (
            Record::Opaque {
                kind: 99,
                data: vec![],
            },
            "an unknown archive record",
        ),
    ] {
        let mut output = Output::new();
        let failure = output
            .send([Record::Event(Box::new(message.clone())), barrier])
            .unwrap_err();
        assert!(failure.to_string().contains(reason));
        assert_eq!(failure.report.sent_events, 1);
        assert_eq!(output.drain_packets(), [Packet::Bytes(vec![0xf8])]);
    }

    let mut output = Output::new();
    let diagnostic = StreamDiagnostic {
        stream: "s".into(),
        packet: 0,
        kind: StreamDiagnosticKind::Loss,
        lost: 2,
        reason: "overflow".into(),
    };
    let failure = output
        .send([
            Ok(Item::Message(Box::new(message))),
            Ok(Item::Diagnostic(diagnostic)),
        ])
        .unwrap_err();
    assert!(failure
        .to_string()
        .contains("s: Loss at packet 0 (lost 2): overflow"));
    assert_eq!(failure.report.sent_events, 1);
    assert_eq!(output.drain_packets(), [Packet::Bytes(vec![0xf8])]);
}

#[test]
fn untimed_batch_checks_absolute_deadline_before_sending() {
    let time = ManualClock::new(u64::MAX - 1);
    let mut output = Output::new().with_clock(time.clone());
    let error = output
        .send((NoteOn::new(60).unwrap(), Rest::new(Duration::from_nanos(2))))
        .unwrap_err();
    assert!(matches!(
        error.cause,
        middy::events::PlaybackCause::Source(_)
    ));
    assert_eq!(error.report.sent_events, 0);
    assert!(time.deadlines_ns().is_empty());
    assert!(output.drain_packets().is_empty());
}

#[test]
fn with_gap_rejects_timestamped_items_before_sending() {
    let mut output = Output::new();
    let note = NoteOn::new(60)
        .unwrap()
        .with_timestamp(middy::events::Timestamp {
            ticks: 0,
            clock: clock(),
        })
        .unwrap();
    let error = output
        .send(middy::events::with_gap([note], Duration::ZERO))
        .unwrap_err();
    assert_eq!(error.report.sent_events, 0);
    assert!(error
        .to_string()
        .contains("with_gap requires untimestamped items"));
    assert!(output.drain_packets().is_empty());
}

#[test]
fn tempo_changes_between_sends() {
    let mut output = Output::new().with_bpm(120).unwrap();
    let note = || middy::TimedNote::new(middy::Beats::from(1), 60).unwrap();
    output.send(note()).unwrap();
    assert_eq!(output.clock().now_ns(), 500_000_000);
    output.set_bpm(60).unwrap();
    assert!(output.set_bpm(0).is_err());
    output.send(note()).unwrap();
    assert_eq!(output.clock().now_ns(), 1_500_000_000);
    output.clear_bpm();
    output.send(note()).unwrap();
    assert_eq!(output.clock().now_ns(), 2_000_000_000);
}

#[test]
fn with_gap_schedules_beats_at_the_output_tempo() {
    let mut output = Output::new().with_bpm(120).unwrap();
    let messages = [
        middy::TimingClock::new().unwrap(),
        middy::TimingClock::new().unwrap(),
    ];
    let report = output
        .send(middy::events::with_gap(
            messages,
            middy::messages::Beats::from(1),
        ))
        .unwrap();
    assert_eq!(report.sent_events, 2);
    assert_eq!(
        output.clock().deadlines_ns(),
        [0, 500_000_000, 1_000_000_000]
    );
}

#[test]
fn cancellation_during_source_pull_preserves_eof_and_errors() {
    for timestamped in [false, true] {
        for fails in [false, true] {
            let cancel = Cancellation::default();
            let options = middy::PlaybackOptions {
                cancel: cancel.clone(),
                ..Default::default()
            };
            let mut note = NoteOn::new(60).unwrap();
            if timestamped {
                note = note
                    .with_timestamp(middy::events::Timestamp {
                        ticks: 0,
                        clock: clock(),
                    })
                    .unwrap();
            }
            let source = std::iter::once(Ok(note)).chain(std::iter::from_fn(|| {
                cancel.cancel();
                fails.then(|| Err(io::Error::other("source stopped with an error")))
            }));
            let mut output = Output::new();
            let report = if fails {
                let error = output.send_with(source, &options).unwrap_err();
                let middy::events::PlaybackCause::Source(cause) = error.cause else {
                    panic!("expected source failure");
                };
                assert_eq!(cause.to_string(), "source stopped with an error");
                error.report
            } else {
                let report = output.send_with(source, &options).unwrap();
                assert!(report.cancelled);
                report
            };
            assert_eq!(report.sent_events, u64::from(timestamped));
            assert_eq!(output.drain_packets().len(), usize::from(timestamped));
        }
    }
}

#[test]
fn playback_offsets_start_at_the_current_clock_time() {
    let stamp = |ticks| middy::Timestamp {
        ticks,
        clock: clock(),
    };
    let plan = middy::events::PlaybackPlan::new(stamp(0), vec![], false).unwrap();
    let mut time = ManualClock::new(2_000_000_000);
    let source = [0, 1_000_000_000].into_iter().map(|tick| {
        Ok(middy::TimingClock::new()
            .unwrap()
            .with_timestamp(stamp(tick))
            .unwrap()
            .into())
    });
    middy::events::play(
        source,
        plan,
        &mut time,
        &Cancellation::default(),
        |_| Ok::<_, io::Error>(()),
        false,
    )
    .unwrap();
    assert_eq!(time.deadlines_ns(), [2_000_000_000, 3_000_000_000]);
}

#[test]
fn low_level_play_reports_cancel_at_eof_and_preserves_a_source_error() {
    for fails in [false, true] {
        let cancel = Cancellation::default();
        let plan = middy::events::PlaybackPlan::new(
            middy::events::Timestamp {
                ticks: 0,
                clock: clock(),
            },
            vec![],
            false,
        )
        .unwrap();
        let source = std::iter::from_fn(|| {
            cancel.cancel();
            fails.then(|| Err(io::Error::other("source stopped with an error")))
        });
        let result = middy::events::play(
            source,
            plan,
            &mut ManualClock::default(),
            &cancel,
            |_| -> io::Result<()> {
                panic!("the source yielded no events");
            },
            false,
        );
        if fails {
            let error = result.unwrap_err();
            assert!(matches!(
                error.cause,
                middy::events::PlaybackCause::Source(_)
            ));
            assert_eq!(error.report.sent_events, 0);
        } else {
            let report = result.unwrap();
            assert!(report.cancelled);
            assert_eq!(report.sent_events, 0);
        }
    }
}

#[test]
fn ump_close_releases_only_notes_still_held_in_their_groups() {
    let mut output = Output::with_limits(Encoding::Ump, 8, 1024).unwrap();
    output
        .send((
            NoteOn::new(60)
                .unwrap()
                .with_channel(2)
                .unwrap()
                .with_group(4)
                .unwrap(),
            NoteOn::new_midi2(60)
                .unwrap()
                .with_channel(2)
                .unwrap()
                .with_group(7)
                .unwrap(),
            middy::messages::PitchBend::new_midi2()
                .unwrap()
                .with_value(100)
                .unwrap()
                .with_channel(2)
                .unwrap()
                .with_group(7)
                .unwrap(),
        ))
        .unwrap();
    output.drain_packets();
    output.silence_with([2], 4).unwrap();
    output.close().unwrap();
    assert_eq!(
        output.drain_packets(),
        [
            Packet::Ump(vec![0x23b1_7800]),
            Packet::Ump(vec![0x4681_3c00, 0]),
            Packet::Ump(vec![0x46e1_0000, 0x8000_0000]),
        ]
    );
}

#[test]
fn silence_defaults_to_all_channels_and_validates_the_selection() {
    let mut output = Output::new().with_channel(2).unwrap();
    output.send(NoteOn::new(60).unwrap()).unwrap();
    output.drain_packets();
    assert!(output
        .silence_with(std::iter::from_fn(|| panic!("channels were read")), 2)
        .is_err());
    assert!(output.silence_with([2, 17], 1).is_err());
    assert!(output.drain_packets().is_empty());
    output.silence().unwrap();
    let expected: Vec<_> = (0xb0..=0xbf)
        .map(|status| Packet::Bytes(vec![status, 120, 0]))
        .collect();
    assert_eq!(output.drain_packets(), expected);
    output.close().unwrap();
    assert!(output.drain_packets().is_empty());
}

#[test]
fn silence_addresses_explicit_ump_group_and_channels() {
    let mut output = Output::with_limits(Encoding::Ump, 8, 1024).unwrap();
    output.silence_with([16, 2, 16], 3).unwrap();
    output.close().unwrap();
    assert_eq!(
        output.drain_packets(),
        [
            Packet::Ump(vec![0x22bf_7800]),
            Packet::Ump(vec![0x22b1_7800])
        ]
    );
}

#[test]
fn loss_diagnostics_precede_later_messages_even_with_a_tiny_byte_limit() {
    let mut i = Input::with_limits("s".into(), Encoding::Midi1Bytes, 4, 8, 4, 64).unwrap();
    i.inject(Packet::Bytes(vec![0xf8]), clock(), None).unwrap();
    i.lose(1).unwrap();
    assert!(matches!(
        i.receive(None, None).unwrap(),
        Some(Item::Message(_))
    ));
    i.inject(Packet::Bytes(vec![0xf8]), clock(), None).unwrap();
    let Some(Item::Diagnostic(loss)) = i.receive(None, None).unwrap() else {
        panic!()
    };
    assert_eq!(loss.lost, 1);
    assert!(matches!(
        i.receive(None, None).unwrap(),
        Some(Item::Message(_))
    ));
    assert!(i.receive(None, None).unwrap().is_none());
    assert_eq!(i.snapshot().dropped_events, 0);
    assert_eq!(i.snapshot().dropped_packets, 1);
}

#[test]
fn running_status_can_exceed_the_decoded_byte_limit() {
    let mut i = Input::with_limits("s".into(), Encoding::Midi1Bytes, 4, 8, 5, 64).unwrap();
    assert!(i
        .inject(Packet::Bytes(vec![0x90, 60, 100, 61, 101]), clock(), None)
        .unwrap());
    assert!(matches!(
        i.receive(None, None).unwrap(),
        Some(Item::Message(_))
    ));
    assert!(matches!(
        i.receive(None, None),
        Err(middy::Error::Transport(Error::Resource(_)))
    ));
    assert_eq!(i.snapshot().dropped_events, 1);
}
