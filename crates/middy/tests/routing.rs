use middy::messages::Message;
use middy::{archive, events, messages, routing, transport::Encoding, ump};

#[test]
fn route_builders_preserve_explicit_system_selection_when_channel_changes() {
    let route = route("out", "s");
    assert_eq!(route.encoding(), Encoding::Midi1Bytes);
    assert!(route.include_system());
    assert!(route.clone().with_group(4).is_err());
    assert!(route.clone().with_channel(17).is_err());
    let filtered = route.clone().with_channel(3).unwrap();
    assert!(!filtered.include_system());
    assert!(filtered
        .clone()
        .with_channel(None)
        .unwrap()
        .include_system());
    let explicit = route.with_include_system(true).with_channel(3).unwrap();
    assert!(explicit.include_system());
    assert!(!explicit.with_include_system(None).include_system());
}

#[test]
fn routing_duration_expires_between_pending_deliveries() {
    use std::{cell::Cell, io, time::Duration};

    struct Clock<'a>(&'a Cell<u64>);

    impl events::PlaybackClock for Clock<'_> {
        fn now_ns(&mut self) -> u64 {
            self.0.get()
        }

        fn wait_until(&mut self, _: u64, _: &events::Cancellation) -> io::Result<bool> {
            panic!("pending delivery needs no wait");
        }
    }

    let mut router = routing::Router::new(vec![route("out", "s")]).unwrap();
    router.feed(&event("s", 60)).unwrap();
    router.feed(&event("s", 61)).unwrap();
    let mut input = middy::testing::Input::new("s").unwrap();
    let time = Cell::new(0);
    let mut clock = Clock(&time);
    let report = routing::run_with(
        &mut router,
        &mut input,
        |delivery| {
            assert_eq!(delivery.id, 0);
            time.set(1);
            Ok(())
        },
        &mut clock,
        Some(Duration::from_nanos(1)),
        &events::Cancellation::default(),
    )
    .unwrap();
    assert_eq!(report.confirmed, 1);
    assert_eq!(report.pending, 1);
    assert_eq!(router.peek().unwrap().id, 1);
}

#[test]
fn forward_to_filters_before_remapping_and_keeps_mixed_messages_in_order() {
    use middy::transport::Packet;
    for (channel, include_system, pass) in [
        (None, None, true),
        (Some(1), None, false),
        (Some(1), Some(true), true),
        (None, Some(false), false),
    ] {
        let mut source = middy::testing::Input::new("s").unwrap();
        let mut output = middy::testing::Output::new();
        let clock = events::Clock::new("c".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
        source
            .inject(
                Packet::Bytes(vec![
                    0x90, 60, 90, 0xf8, 0xf0, 0x7d, 1, 2, 0xf7, 0x80, 60, 0,
                ]),
                clock,
                None,
            )
            .unwrap();
        let report = source
            .forward_to(
                &mut output,
                routing::ForwardOptions {
                    channel,
                    include_system,
                    to_channel: Some(2),
                    duration: Some(std::time::Duration::from_millis(50)),
                    ..Default::default()
                },
            )
            .unwrap();
        let mut expected = vec![Packet::Bytes(vec![0x91, 60, 90])];
        if pass {
            expected.push(Packet::Bytes(vec![0xf8]));
            expected.push(Packet::Bytes(vec![0xf0, 0x7d, 1, 2, 0xf7]));
        }
        expected.push(Packet::Bytes(vec![0x81, 60, 0]));
        assert_eq!(report.confirmed, expected.len() as u64);
        assert_eq!(output.drain_packets(), expected);
    }
}

#[test]
fn transformed_forwarding_pairs_repeated_keys_and_filtered_presses_in_order() {
    use middy::transport::Packet;
    let mut keys = middy::testing::Input::new("keys").unwrap();
    let mut synth = middy::testing::Output::new().with_channel(5).unwrap();
    keys.inject(
        Packet::Bytes(vec![
            0x91, 60, 101, 0x90, 60, 100, 60, 90, 60, 80, 60, 0, 0x80, 60, 11, 60, 12, 60, 13,
        ]),
        events::Clock::new("c".into(), 1, 1_000_000_000, "test".into(), None).unwrap(),
        None,
    )
    .unwrap();
    let mut calls = 0;
    let report = keys
        .forward_to_with(
            &mut synth,
            routing::ForwardOptions {
                channel: Some(1),
                to_channel: Some(3),
                duration: Some(std::time::Duration::from_millis(50)),
                ..Default::default()
            },
            |m| {
                calls += 1;
                Ok(match calls {
                    1 => vec![m.clone(), m.transpose(7).unwrap()],
                    2 => vec![],
                    3 => vec![m.transpose(12).unwrap()],
                    _ => vec![m],
                })
            },
        )
        .unwrap();
    assert_eq!(calls, 4);
    assert_eq!(
        (
            report.received,
            report.filtered,
            report.admitted,
            report.confirmed
        ),
        (8, 3, 7, 7)
    );
    assert_eq!(
        synth.drain_packets(),
        [
            [0x94, 60, 100],
            [0x94, 67, 100],
            [0x94, 72, 80],
            [0x84, 60, 0],
            [0x84, 67, 0],
            [0x84, 72, 12],
            [0x84, 60, 13],
        ]
        .map(|v| Packet::Bytes(v.into()))
    );
}

#[test]
fn transformed_midi2_preserves_release_velocity_and_zero_velocity_attack() {
    use middy::transport::Packet;
    let mut keys =
        middy::testing::Input::with_limits("keys".into(), Encoding::Ump, 32, 32, 1024, 1024)
            .unwrap();
    let mut synth = middy::testing::Output::with_limits(Encoding::Ump, 32, 1024).unwrap();
    let clock = events::Clock::new("c".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
    for words in [[0x42903c00, 0], [0x42803c00, 0xabcd0000]] {
        keys.inject(Packet::Ump(words.into()), clock.clone(), None)
            .unwrap();
    }
    let mut calls = 0;
    let report = keys
        .forward_to_with(
            &mut synth,
            routing::ForwardOptions {
                group: Some(3),
                to_group: Some(6),
                to_channel: Some(9),
                duration: Some(std::time::Duration::from_millis(50)),
                ..Default::default()
            },
            |m| {
                calls += 1;
                Ok(m.transpose(12))
            },
        )
        .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(report.confirmed, 2);
    assert_eq!(
        synth.drain_packets(),
        [
            Packet::Ump(vec![0x45984800, 0]),
            Packet::Ump(vec![0x45884800, 0xabcd0000])
        ]
    );
}

#[test]
fn invalid_transform_releases_confirmed_notes_and_pedals_without_sending_a_prefix() {
    use middy::transport::Packet;
    let mut keys = middy::testing::Input::new("keys").unwrap();
    let mut synth = middy::testing::Output::new();
    keys.inject(
        Packet::Bytes(vec![0x90, 60, 100, 0xb0, 64, 127, 0xf8]),
        events::Clock::new("c".into(), 1, 1_000_000_000, "test".into(), None).unwrap(),
        None,
    )
    .unwrap();
    let error = keys
        .forward_to_with(
            &mut synth,
            routing::ForwardOptions {
                duration: Some(std::time::Duration::from_secs(1)),
                ..Default::default()
            },
            |m| {
                if matches!(
                    m,
                    events::Payload::Message(messages::AnyMessage::TimingClock(_))
                ) {
                    return Ok(vec![m, messages::NoteOn::new_midi2(67)?.into()]);
                }
                Ok(vec![m])
            },
        )
        .unwrap_err();
    assert_eq!((error.report.confirmed, error.report.recovery_sent), (2, 2));
    assert_eq!(
        synth.drain_packets(),
        [
            [0x90, 60, 100],
            [0xb0, 64, 127],
            [0x80, 60, 0],
            [0xb0, 64, 0],
        ]
        .map(|v| Packet::Bytes(v.into()))
    );
}

#[test]
fn forwarding_checks_options_before_opening_live_input() {
    use middy::transport::{Backend, InputOptions};
    use middy::{midi, testing, Input};
    use std::{io::ErrorKind, time::Duration};

    let mut source = Input::new()
        .with_transport(InputOptions {
            backend: Some(Backend::CoreMidiUmp),
            encoding: Encoding::Midi1Bytes,
            ..Default::default()
        })
        .unwrap();
    let mut output = testing::Output::new();
    let report = source
        .forward_to(
            &mut output,
            routing::ForwardOptions {
                duration: Some(Duration::ZERO),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(report.received, 0);

    let cancel = events::Cancellation::default();
    cancel.cancel();
    let report = source
        .forward_to(
            &mut output,
            routing::ForwardOptions {
                cancel: Some(&cancel),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(report.reason.as_deref(), Some("cancelled by caller"));

    let error = source
        .forward_to(
            &mut output,
            routing::ForwardOptions {
                to_channel: Some(17),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(matches!(&error.cause, midi::Error::Io(e) if e.kind() == ErrorKind::InvalidInput));
    assert!(error.to_string().contains("valid encoding/channel/group"));
    assert!(!source.closed());

    let mut ump = testing::Output::with_limits(Encoding::Ump, 128, 1024).unwrap();
    let mismatch = source.forward_to(&mut ump, Default::default()).unwrap_err();
    assert!(mismatch.to_string().contains("matching input and output"));
    assert_eq!(mismatch.report.received, 0);
    assert_eq!(
        mismatch.report.routes.keys().collect::<Vec<_>>(),
        ["forward"]
    );
}

#[test]
fn forwarding_leaves_diagnostics_queued_when_the_preceding_send_fails() {
    use middy::transport::Packet;
    use middy::{testing, PrimitiveMessage};
    use std::time::Duration;

    let mut source = testing::Input::new("s").unwrap();
    let clock = events::Clock::new("c".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
    source
        .inject(
            Packet::Bytes(vec![0x90, 60, 90, 0xf4, 0x90, 61, 90]),
            clock,
            None,
        )
        .unwrap();
    let mut output = testing::Output::new();
    output.fail_next_send().unwrap();
    let error = source
        .forward_to(
            &mut output,
            routing::ForwardOptions {
                duration: Some(Duration::from_secs(1)),
                ..Default::default()
            },
        )
        .unwrap_err();

    assert_eq!(error.report.confirmed, 0);
    assert!(matches!(source.receive(None, None).unwrap(),
        Some(events::InputItem::Diagnostic(d)) if d.kind == events::StreamDiagnosticKind::Malformed));
    let Some(events::InputItem::Message(message)) = source.receive(None, None).unwrap() else {
        panic!("expected a note after the diagnostic");
    };
    let events::Payload::Message(message) = *message else {
        panic!("expected a MIDI 1 message after the diagnostic");
    };
    assert_eq!(message.encode().unwrap(), [0x90, 61, 90]);
}

#[test]
fn live_routing_requires_all_outputs_before_receiving_or_sending() {
    use middy::transport::Packet;
    use std::{collections::BTreeMap, io::ErrorKind, time::Duration};

    let mut source = middy::testing::Input::new("s").unwrap();
    let clock = events::Clock::new("c".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
    source
        .inject(Packet::Bytes(vec![0x90, 61, 100]), clock, None)
        .unwrap();
    let mut outputs = BTreeMap::from([("out".into(), middy::testing::Output::new())]);
    let mut router =
        routing::Router::with_limits(vec![route("out", "s"), route("missing", "other")], 1, 1024)
            .unwrap();
    router.feed(&event("s", 60)).unwrap();

    let error = routing::run(&mut router, &mut source, &mut outputs, None, None).unwrap_err();

    assert!(
        matches!(&error.cause, middy::midi::Error::Io(e) if e.kind() == ErrorKind::InvalidInput)
    );
    assert!(error.to_string().contains("missing"));
    let report = router.snapshot();
    assert!(!report.stopped);
    assert_eq!(report.pending, 1);
    assert_eq!(report.uncertain_delivery, None);
    assert_eq!(outputs["out"].snapshot().attempts, 0);

    outputs.insert("missing".into(), middy::testing::Output::new());
    let report = routing::run(
        &mut router,
        &mut source,
        &mut outputs,
        Some(Duration::from_millis(100)),
        None,
    )
    .unwrap();
    assert_eq!(report.confirmed, 2);
}

#[test]
fn live_routing_drains_pending_deliveries_before_receiving() {
    use middy::transport::Packet;
    use std::{collections::BTreeMap, time::Duration};

    let mut source = middy::testing::Input::new("s").unwrap();
    let clock = events::Clock::new("c".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
    source
        .inject(Packet::Bytes(vec![0x90, 61, 100]), clock, None)
        .unwrap();
    let mut outputs = BTreeMap::from([("out".into(), middy::testing::Output::new())]);
    let mut router = routing::Router::with_limits(vec![route("out", "s")], 1, 1024).unwrap();
    router.feed(&event("s", 60)).unwrap();

    let report = routing::run(
        &mut router,
        &mut source,
        &mut outputs,
        Some(Duration::from_millis(100)),
        None,
    )
    .unwrap();
    assert!(!report.stopped);
    assert_eq!(report.confirmed, 2);
    let output = outputs.get_mut("out").unwrap();
    assert_eq!(
        output.take_packet(),
        Some(Packet::Bytes(vec![0x90, 60, 100]))
    );
    assert_eq!(
        output.take_packet(),
        Some(Packet::Bytes(vec![0x90, 61, 100]))
    );
}

#[test]
fn routed_batch_failure_confirms_only_the_accepted_prefix() {
    let mut source = middy::testing::Input::new("s").unwrap();
    let output = middy::testing::Output::with_limits(Encoding::Midi1Bytes, 1, 64).unwrap();
    let mut outputs = std::collections::BTreeMap::from([("out".into(), output)]);
    let mut router = routing::Router::with_limits(vec![route("out", "s")], 3, 9).unwrap();
    let clock = events::Clock::new("c".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
    for status in [0x90, 0xb0, 0x80, 0xe0] {
        source
            .inject(
                middy::transport::Packet::Bytes(vec![status, 60, 90]),
                clock.clone(),
                None,
            )
            .unwrap();
    }
    routing::run(&mut router, &mut source, &mut outputs, None, None).unwrap_err();
    let report = router.snapshot();
    assert_eq!(report.received, 3);
    assert!(source.receive(None, None).unwrap().is_some());
    assert_eq!(report.confirmed, 1);
    assert_eq!(report.uncertain_delivery, Some(1));
    assert_eq!((report.pending, report.queued_bytes), (2, 6));
    assert_eq!(report.routes["out"].confirmed, 1);
    assert_eq!(outputs["out"].snapshot().attempts, 2);
}

#[test]
fn live_routing_stops_without_uncertainty_when_output_is_closed() {
    let mut source = middy::testing::Input::new("s").unwrap();
    let mut output = middy::testing::Output::new();
    output.close().unwrap();
    let mut outputs = std::collections::BTreeMap::from([("out".into(), output)]);
    let mut router = routing::Router::with_limits(vec![route("out", "s")], 8, 1024).unwrap();
    router.feed(&event("s", 60)).unwrap();

    let result = routing::run(&mut router, &mut source, &mut outputs, None, None);

    let failure = result.unwrap_err();
    assert!(matches!(failure.cause, middy::midi::Error::Closed));
    assert_eq!(failure.report.pending, 1);
    let report = router.snapshot();
    assert!(report.stopped);
    assert_eq!(report.pending, 1);
    assert_eq!(report.uncertain_delivery, None);
    assert_eq!(outputs["out"].snapshot().attempts, 0);
}

#[test]
fn routing_stops_on_known_loss_before_sending() {
    let mut source = middy::testing::Input::new("s").unwrap();
    source.lose(1).unwrap();
    let mut outputs =
        std::collections::BTreeMap::from([("out".into(), middy::testing::Output::new())]);
    let mut router = routing::Router::with_limits(vec![route("out", "s")], 8, 1024).unwrap();
    let report = routing::run(&mut router, &mut source, &mut outputs, None, None).unwrap();
    assert!(report.stopped);
    assert_eq!(report.confirmed, 0);
    assert_eq!(outputs["out"].snapshot().attempts, 0);
}

#[test]
fn live_routing_resumes_after_followed_input_disconnect() {
    use middy::{drivers::Receiver, midi};
    use std::{collections::VecDeque, time::Duration};

    struct FollowingInput(VecDeque<events::InputItem>);
    impl Receiver for FollowingInput {
        fn receive(&mut self, _: Duration) -> midi::Result<Option<events::InputItem>> {
            Ok(Some(self.0.pop_front().expect("route should have stopped")))
        }

        fn check_monitor(&self) -> midi::Result<()> {
            Ok(())
        }

        fn follows_ports(&self) -> bool {
            true
        }
    }

    let diagnostic = |kind, reason: &str| {
        events::InputItem::Diagnostic(events::StreamDiagnostic {
            stream: "s/keys".into(),
            packet: 0,
            kind,
            lost: 0,
            reason: reason.into(),
        })
    };
    let disconnected = diagnostic(
        events::StreamDiagnosticKind::ClockChange,
        "MIDI input port disconnected",
    );
    let mut input = FollowingInput(VecDeque::from([
        events::InputItem::Message(Box::new(event("s/keys", 60))),
        diagnostic(
            events::StreamDiagnosticKind::Truncated,
            "MIDI input port disconnected: TruncatedSysEx",
        ),
        disconnected.clone(),
        events::InputItem::Message(Box::new(event("s/keys", 61))),
        diagnostic(
            events::StreamDiagnosticKind::ClockChange,
            "clock descriptor/generation changed",
        ),
    ]));
    let mut outputs =
        std::collections::BTreeMap::from([("out".into(), middy::testing::Output::new())]);
    let mut router = routing::Router::with_limits(vec![route("out", "s")], 8, 1024).unwrap();
    let report = routing::run(&mut router, &mut input, &mut outputs, None, None).unwrap();
    assert_eq!(report.confirmed, 2);
    assert_eq!(report.recovery_sent, 1);
    assert_eq!(
        outputs.get_mut("out").unwrap().drain_packets(),
        [
            middy::transport::Packet::Bytes(vec![0x90, 60, 100]),
            middy::transport::Packet::Bytes(vec![0x80, 60, 0]),
            middy::transport::Packet::Bytes(vec![0x90, 61, 100]),
        ]
    );
    assert!(report.stopped);
    assert_eq!(report.disconnections, 1);
    assert_eq!(
        report.reason.as_deref(),
        Some("input diagnostic: clock descriptor/generation changed")
    );

    let mut router = routing::Router::with_limits(vec![route("out", "s")], 8, 1024).unwrap();
    let mut input = FollowingInput(VecDeque::from([disconnected]));
    let report = routing::run_with(
        &mut router,
        &mut input,
        |_| panic!("the receiver has no messages"),
        &mut events::MonotonicClock::default(),
        None,
        &events::Cancellation::default(),
    )
    .unwrap();
    assert!(report.stopped);
    assert_eq!(
        report.reason.as_deref(),
        Some("input diagnostic: MIDI input port disconnected")
    );
}

fn event(source: &str, note: i64) -> events::Payload {
    (events::Payload::Message(messages::AnyMessage::NoteOn(
        messages::NoteOn::new(note)
            .and_then(|m| m.with_velocity(100))
            .and_then(|m| m.with_channel(1))
            .unwrap(),
    )))
    .with_metadata(middy::messages::Metadata {
        port: None,
        stream: Some(source.into()),
        timestamp: None,
        span: None,
    })
    .unwrap()
}
fn route(name: &str, source: &str) -> routing::Route {
    routing::Route::new(name, source, name).unwrap()
}

#[test]
fn input_group_routes_its_ports_without_merging_their_provenance() {
    let mut router = routing::Router::with_limits(vec![route("all", "input")], 8, 1024).unwrap();
    router.feed(&event("unrelated/port", 59)).unwrap();
    assert!(router.peek().is_none());
    for stream in ["input/one", "input/two"] {
        router.feed(&event(stream, 60)).unwrap();
        let delivery = router.peek().unwrap();
        assert_eq!(delivery.message.stream(), Some(stream));
        let id = delivery.id;
        router.confirm(id).unwrap();
    }
    router
        .feed(&middy::events::InputItem::Diagnostic(
            middy::events::StreamDiagnostic {
                stream: "input/one".into(),
                packet: 1,
                lost: 1,
                kind: middy::events::StreamDiagnosticKind::Loss,
                reason: "disconnected".into(),
            },
        ))
        .unwrap();
    assert!(router.snapshot().stopped);
}

#[test]
fn merging_is_arrival_order_then_route_order_with_explicit_confirmation() {
    let mut router = routing::Router::with_limits(
        vec![route("a", "s"), route("b", "s"), route("c", "t")],
        4,
        12,
    )
    .unwrap();
    router.feed(&event("t", 61)).unwrap();
    router.feed(&event("s", 60)).unwrap();
    for name in ["c", "a", "b"] {
        let delivery = router.peek().unwrap();
        assert_eq!(delivery.destination, name);
        let id = delivery.id;
        router.confirm(id).unwrap();
    }
    let report = router.snapshot();
    assert_eq!(report.confirmed, 3);
    assert_eq!(report.queued_bytes, 0);
    assert_eq!(report.routes["a"].confirmed, 1);
}

#[test]
fn capacity_failure_never_admits_a_partial_fanout_or_discards_progress() {
    let mut router =
        routing::Router::with_limits(vec![route("a", "s"), route("b", "s")], 3, 9).unwrap();
    router.feed(&event("s", 60)).unwrap();
    assert!(router.feed(&event("s", 61)).is_err());
    let report = router.snapshot();
    assert!(report.stopped);
    assert_eq!(report.admitted, 2);
    assert_eq!(report.pending, 2);
    assert_eq!(report.capacity_rejections, 2);
    assert_eq!(report.routes["a"].capacity_rejections, 1);
    assert_eq!(report.queued_bytes, 6);
    assert!(router.peek().is_none());
    assert!(router.confirm(0).is_err());
    let mut bytes =
        routing::Router::with_limits(vec![route("a", "s"), route("b", "s")], 128, 5).unwrap();
    assert!(bytes.feed(&event("s", 60)).is_err());
    assert_eq!(bytes.snapshot().admitted, 0);
}

#[test]
fn routing_retains_encoding_errors_for_selected_midi1_messages() {
    use messages::AnyMessage;

    let note = messages::NoteOn::new(60).unwrap();
    let program = messages::ProgramChange::new(1)
        .and_then(|v| v.with_bank(0, 0))
        .and_then(|v| v.with_channel(1))
        .unwrap();
    let control = messages::ControlChange::new(0, 0)
        .and_then(|v| v.with_resolution(14))
        .and_then(|v| v.with_channel(1))
        .unwrap();
    let cases = [
        (AnyMessage::NoteOn(note), "message channel is unassigned"),
        (
            AnyMessage::ProgramChange(program),
            "banked ProgramChange requires command expansion",
        ),
        (
            AnyMessage::ControlChange(control),
            "14-bit ControlChange requires expansion into two messages",
        ),
    ];
    for (message, expected) in cases {
        let payload = events::Payload::Message(message);
        let mut router = routing::Router::with_limits(vec![route("a", "s")], 1, 3).unwrap();
        router.feed(&event("s", 60)).unwrap();
        router
            .feed(&payload.clone().with_stream("other").unwrap())
            .unwrap();
        let error = router.feed(&payload.with_stream("s").unwrap()).unwrap_err();
        assert_eq!(error.to_string(), expected);
        let report = router.snapshot();
        assert_eq!(report.filtered, 1);
        assert_eq!(report.pending, 1);
        assert_eq!(report.queued_bytes, 3);
        assert_eq!(report.capacity_rejections, 0);
    }
}

#[test]
fn routing_counts_bytes_for_segmented_sysex_and_flex_data() {
    let route = routing::Route::new("r", "s", "out")
        .and_then(|route| route.with_encoding(Encoding::Ump))
        .and_then(|route| route.with_channel(Some(3)))
        .and_then(|route| route.with_group(Some(4)))
        .and_then(|route| route.with_to_channel(Some(5)))
        .and_then(|route| route.with_to_group(Some(6)))
        .map(|route| route.with_include_system(Some(true)))
        .unwrap();
    let sysex = messages::SysEx::new(vec![1; 7])
        .and_then(|v| v.with_group(4))
        .unwrap();
    let flex = ump::FlexData::new(4, 0, Some(3), 1, 0, vec![0; 3]).unwrap();
    let mut router = routing::Router::with_limits(vec![route], 2, 32).unwrap();
    for payload in [events::Payload::from(sysex), flex.into()] {
        let event = payload.with_stream("s/port").unwrap();
        router.feed(&event).unwrap();
        let delivery = router.peek().unwrap();
        assert_eq!(delivery.wire_bytes, 16);
        assert_eq!(delivery.message.group(), Some(6));
        assert_eq!(delivery.message.metadata(), event.metadata());
        router.confirm(delivery.id).unwrap();
    }
    assert_eq!(router.snapshot().queued_bytes, 0);
    assert_eq!(router.snapshot().confirmed, 2);
}

#[test]
fn ump_remapping_preserves_native_value_and_source_provenance() {
    let route = routing::Route::new("r", "s", "out")
        .and_then(|route| route.with_encoding(Encoding::Ump))
        .and_then(|route| route.with_channel(Some(16)))
        .and_then(|route| route.with_group(Some(16)))
        .and_then(|route| route.with_to_channel(Some(1)))
        .and_then(|route| route.with_to_group(Some(1)))
        .unwrap();
    let mut router = routing::Router::with_limits(vec![route], 128, 1024).unwrap();
    let clock = events::Clock::new("c".into(), 1, 30000, "test".into(), None).unwrap();
    let mut e = event("s", 60);
    e = e
        .with_timestamp(events::Timestamp { ticks: -5, clock })
        .unwrap();
    e = events::Payload::Message(middy::messages::AnyMessage::ControlChange(
        middy::messages::ControlChange::new_midi2(74, 0xfedcba98)
            .and_then(|m| m.with_group(16))
            .and_then(|m| m.with_channel(16))
            .unwrap(),
    ))
    .with_metadata(e.metadata().unwrap().clone())
    .unwrap();
    router.feed(&e).unwrap();
    let d = router.peek().unwrap();
    assert_eq!(d.message.stream().unwrap(), "s");
    assert_eq!(d.message.timestamp(), e.timestamp());
    let events::Payload::Message(v) = &d.message else {
        panic!("expected UMP")
    };
    assert_eq!(ump::encode(v).unwrap(), [0x40b04a00, 0xfedcba98]);
    let events::Payload::Message(v) = &e else {
        panic!("expected UMP")
    };
    assert_eq!(ump::encode(v).unwrap(), [0x4fbf4a00, 0xfedcba98]);
}

#[test]
fn preview_verifies_completion_after_routing_stops_at_loss() {
    let mut data = Vec::new();
    let mut writer = archive::Writer::new(&mut data, 1024).unwrap();
    writer
        .write(&archive::Record::Stream {
            id: "s".into(),
            label: String::new(),
            clock_identity: None,
        })
        .unwrap();
    writer
        .write(&archive::Record::Event(Box::new(event("s", 60))))
        .unwrap();
    writer
        .write(&archive::Record::Gap {
            stream: "s".into(),
            lost: 1,
            reason: "loss".into(),
        })
        .unwrap();
    writer
        .write(&archive::Record::Event(Box::new(event("s", 61))))
        .unwrap();
    writer.finish(true, "").unwrap();
    let preview =
        routing::preview(data.as_slice(), vec![route("out", "s")], 128, 1024, 1024, 1).unwrap();
    assert!(preview.complete);
    assert!(preview.routing.stopped);
    assert_eq!(preview.records, 4);
    assert_eq!(preview.routing.confirmed, 1);
    assert_eq!(preview.examples.len(), 1);
    let prefix = routing::preview(
        &data[..data.len() - 1],
        vec![route("out", "s")],
        128,
        1024,
        1024,
        1,
    )
    .unwrap();
    assert!(!prefix.complete);
    assert!(prefix.failure.is_some());
}

#[test]
fn preview_matches_slash_delimited_source_descendants() {
    let mut data = Vec::new();
    let mut writer = archive::Writer::new(&mut data, 1024).unwrap();
    writer
        .write(&archive::Record::Stream {
            id: "s/keys".into(),
            label: String::new(),
            clock_identity: None,
        })
        .unwrap();
    writer
        .write(&archive::Record::Event(Box::new(event("s/keys", 60))))
        .unwrap();
    writer.finish(true, "").unwrap();

    let report =
        routing::preview(data.as_slice(), vec![route("out", "s")], 128, 1024, 1024, 1).unwrap();
    assert!(report.complete);
    assert_eq!(report.routing.confirmed, 1);
    assert_eq!(report.examples[0].message.stream(), Some("s/keys"));

    let error = routing::preview(
        data.as_slice(),
        vec![route("out", "s/key")],
        128,
        1024,
        1024,
        1,
    )
    .unwrap_err();
    assert!(error.to_string().contains("configured source is absent"));
}

#[test]
fn live_forwarding_retains_success_before_an_uncertain_fanout_send() {
    use middy::{drivers::Receiver, midi};
    use std::{io, time::Duration};
    struct Input(Option<events::InputItem>);
    impl Receiver for Input {
        fn receive(&mut self, _: Duration) -> midi::Result<Option<events::InputItem>> {
            Ok(self.0.take())
        }
        fn check_monitor(&self) -> midi::Result<()> {
            Ok(())
        }
    }
    let mut input = Input(Some(events::InputItem::Message(Box::new(event("s", 60)))));
    let mut router =
        routing::Router::with_limits(vec![route("a", "s"), route("b", "s")], 8, 64).unwrap();
    let mut destinations = Vec::new();
    let result = routing::run_with(
        &mut router,
        &mut input,
        |delivery| {
            destinations.push(delivery.destination.clone());
            if delivery.destination == "b" {
                Err(io::Error::other("uncertain send").into())
            } else {
                Ok(())
            }
        },
        &mut events::MonotonicClock::default(),
        Some(Duration::from_secs(1)),
        &events::Cancellation::default(),
    );
    assert!(result.is_err());
    assert_eq!(destinations, ["a", "b"]);
    let report = router.snapshot();
    assert!(report.stopped);
    assert_eq!(report.confirmed, 1);
    assert_eq!(report.pending, 1);
    assert_eq!(report.uncertain_delivery, Some(1));
}
