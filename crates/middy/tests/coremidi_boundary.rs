#![cfg(target_os = "macos")]

use middy::transport::{
    Encoding, Error, Input, InputOptions, Output, OutputOptions, Packet, TimestampMode,
};
use middy_coremidi_fixture::{
    emit, enable, endpoint_exists, fail_disposal, fail_query, fail_send_after,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex, MutexGuard,
};
use std::time::Duration;

fn enable_fixture() -> MutexGuard<'static, ()> {
    // Tests share the fake endpoint registry and native client capacity.
    static FIXTURE: Mutex<()> = Mutex::new(());
    let guard = FIXTURE.lock().unwrap_or_else(|error| error.into_inner());
    enable();
    guard
}

#[test]
fn unopened_diagnostics_survive_close_without_opening_native_clients() {
    use middy::midi;
    let mut input = midi::Input::new();
    let mut output = midi::Output::new();
    assert!(!input.closed() && !output.closed());
    assert_eq!(input.dropped_packets(), 0);
    assert!(input.failure().is_none());
    input.close().unwrap();
    output.close().unwrap();
    assert!(input.closed() && output.closed());
    assert!(input.stream().is_ok() && input.clock().is_err());
    assert!(input.failure().is_none());
    assert!(input.check_health().is_err());
    assert_eq!(input.dropped_packets(), 0);
}

#[test]
fn high_level_raw_input_preserves_fragments_and_reports_queue_loss() {
    use middy::{events::InputItem, midi};
    let _fixture = enable_fixture();
    for encoding in [Encoding::Midi1Bytes, Encoding::Ump] {
        let name = format!("raw-input-{encoding:?}");
        let mut input = midi::Input::new()
            .raw()
            .unwrap()
            .with_transport(InputOptions {
                encoding,
                ..InputOptions::default()
            })
            .unwrap()
            .with_receive_limits(1, 128, 16, 1024)
            .unwrap()
            .create_virtual(&name)
            .unwrap();
        assert!(input.last_packet_time().is_none());
        let output = Output::new(OutputOptions {
            encoding,
            ..OutputOptions::default()
        })
        .unwrap();
        let port = output
            .ports()
            .unwrap()
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap();
        let endpoint = middy::topology::Endpoint::from_port(&port).unwrap();
        assert_eq!(endpoint.direction(), "output");
        let info = middy::events::PortInfo::from_port(&port).unwrap();
        assert_eq!(endpoint.name(), info.name);
        assert_eq!(endpoint.encoding(), encoding);
        let output = output.connect(&port).unwrap();
        let packet = if encoding == Encoding::Midi1Bytes {
            Packet::Bytes(vec![0x90, 60])
        } else {
            Packet::Ump(vec![0x40903c00, 0xc0000000])
        };
        output.send(&packet).unwrap();
        let before_drop = std::time::Instant::now();
        output.send(&packet).unwrap();
        let InputItem::Message(first) = input
            .receive(Some(Duration::from_secs(1)), None)
            .unwrap()
            .unwrap()
        else {
            panic!("packet expected")
        };
        assert_eq!(first.packet, packet);
        assert_eq!(first.sequence, Some(0));
        assert!(first.timestamp_ns.is_some());
        let InputItem::Diagnostic(loss) = input
            .receive(Some(Duration::from_secs(1)), None)
            .unwrap()
            .unwrap()
        else {
            panic!("loss expected")
        };
        assert_eq!(loss.lost, 1);
        assert!(input.last_packet_time().unwrap() >= before_drop);
        output.send(&packet).unwrap();
        let InputItem::Message(next) = input
            .receive(Some(Duration::from_secs(1)), None)
            .unwrap()
            .unwrap()
        else {
            panic!("packet expected")
        };
        assert_eq!(next.sequence, Some(2));
        assert_eq!(next.clock, first.clock);
        let activity = input.last_packet_time().unwrap();
        input.close().unwrap();
        assert_eq!(input.last_packet_time(), Some(activity));
        assert!(matches!(
            input.receive(Some(Duration::ZERO), None),
            Err(midi::Error::Closed)
        ));
        assert_eq!(input.dropped_packets(), 1);
        drop(output.close().unwrap());
    }
    assert!(midi::Input::new().with_channel(1).unwrap().raw().is_err());
}

#[test]
fn high_level_callbacks_are_serial_guard_blocking_io_and_drain_on_close() {
    use middy::{events::InputItem, midi};
    let _fixture = enable_fixture();
    let (sender, receiver) = mpsc::channel();
    let mut count = 0;
    let mut input = midi::Input::new()
        .with_callback(move |item| {
            let InputItem::Message(_) = item else {
                return;
            };
            count += 1;
            let error = midi::Output::new()
                .send(middy::messages::NoteOn::new(60).unwrap())
                .unwrap_err();
            assert!(matches!(
                error.cause,
                middy::events::PlaybackCause::Send(midi::Error::Transport(Error::CallbackThread))
            ));
            sender.send((count, std::thread::current().id())).unwrap();
        })
        .unwrap()
        .create_virtual("high-level-callback")
        .unwrap();
    assert!(input.receive(Some(Duration::ZERO), None).is_err());
    assert!(input.items().next().unwrap().is_err());
    let output = Output::new(OutputOptions::default()).unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|p| p.name() == "high-level-callback")
        .unwrap();
    let output = output.connect(&port).unwrap();
    output.send(&Packet::Bytes(vec![0x90, 60, 90])).unwrap();
    output.send(&Packet::Bytes(vec![0x90, 61, 90])).unwrap();
    input.close().unwrap();
    let first = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
    let second = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!((first.0, second.0), (1, 2));
    assert_eq!(first.1, second.1);
    assert_ne!(first.1, std::thread::current().id());
    input.close().unwrap();
    drop(output.close().unwrap());
}

#[test]
fn attached_recording_with_callbacks_retains_activity_and_marks_panics_incomplete() {
    use middy::{archive, events::InputItem, midi};
    let _fixture = enable_fixture();
    for panic in [false, true] {
        let name = format!("callback-recording-{panic}");
        let path = std::env::temp_dir().join(format!(
            "middy-callback-recording-{}-{panic}-{}.middy",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let (sent, received) = mpsc::channel();
        let mut input = midi::Input::new()
            .with_callback(move |item| {
                let message = matches!(item, InputItem::Message(_));
                sent.send(item).unwrap();
                assert!(!(panic && message), "intentional recording callback panic");
            })
            .unwrap()
            .create_virtual(&name)
            .unwrap();
        input
            .start_recording(Some(&path), &midi::RecordingOptions::default())
            .unwrap();
        let output = Output::new(OutputOptions::default()).unwrap();
        let port = output
            .ports()
            .unwrap()
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap();
        let output = output.connect(&port).unwrap();
        let start = std::time::Instant::now();
        output.send(&Packet::Bytes(vec![0x90, 60, 90])).unwrap();
        received.recv_timeout(Duration::from_secs(2)).unwrap();
        if panic {
            let deadline = start + Duration::from_secs(2);
            while !input.closed() {
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert!(input.close().is_err());
        } else {
            input.close().unwrap();
        }
        assert_eq!(input.recording_report().unwrap().complete, !panic);
        let activity = input.last_packet_time().unwrap();
        assert!(activity >= start);
        assert_eq!(input.last_packet_time(), Some(activity));
        let mut reader =
            archive::Reader::new(std::fs::File::open(&path).unwrap(), 1_048_576, false).unwrap();
        let records: Vec<_> = reader.by_ref().map_while(Result::ok).collect();
        assert_eq!(reader.complete, !panic);
        assert_eq!(
            records
                .iter()
                .filter(|r| matches!(r, archive::Record::Event(_)))
                .count(),
            1
        );
        input.close().unwrap();
        drop(output.close().unwrap());
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn high_level_raw_callback_panics_stop_delivery_and_remain_observable() {
    use middy::{events::InputItem, midi};
    let _fixture = enable_fixture();
    let (sender, receiver) = mpsc::channel();
    let mut input = midi::Input::new()
        .raw()
        .unwrap()
        .with_callback(move |item| {
            let InputItem::Message(packet) = item else {
                panic!("packet expected")
            };
            sender.send(packet.packet).unwrap();
            panic!("intentional callback panic");
        })
        .unwrap()
        .create_virtual("high-level-callback-panic")
        .unwrap();
    let output = Output::new(OutputOptions::default()).unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|p| p.name() == "high-level-callback-panic")
        .unwrap();
    let output = output.connect(&port).unwrap();
    let packet = Packet::Bytes(vec![0x90, 60]);
    output.send(&packet).unwrap();
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(1)).unwrap(),
        packet
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !input.closed() && std::time::Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(input.closed());
    let failure = input.failure().unwrap();
    input.close().unwrap();
    assert!(Arc::ptr_eq(&failure, &input.failure().unwrap()));
    assert!(input
        .check_health()
        .unwrap_err()
        .to_string()
        .contains("callback panicked"));
    assert!(receiver.try_recv().is_err());
    drop(output.close().unwrap());
}

#[test]
fn high_level_callbacks_report_native_loss_during_silence_and_close_failure() {
    use middy::{events::InputItem, midi};
    let _fixture = enable_fixture();
    let (sender, receiver) = mpsc::channel();
    let mut input = midi::Input::new()
        .raw()
        .unwrap()
        .with_transport(InputOptions {
            receive_byte_limit: 1,
            ..InputOptions::default()
        })
        .unwrap()
        .with_callback(move |item| {
            sender.send(item).unwrap();
        })
        .unwrap()
        .create_virtual("callback-native-loss")
        .unwrap();
    let output = Output::new(OutputOptions::default()).unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|p| p.name() == "callback-native-loss")
        .unwrap();
    let endpoint = u32::try_from(port.backend_id()).unwrap();
    let output = output.connect(&port).unwrap();
    output.send(&Packet::Bytes(vec![0x90, 60, 90])).unwrap();
    let InputItem::Diagnostic(loss) = receiver.recv_timeout(Duration::from_secs(2)).unwrap() else {
        panic!("loss expected")
    };
    assert_eq!(loss.lost, 1);
    fail_disposal(endpoint);
    let close_error = input.close().unwrap_err();
    assert!(input.closed());
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    let failure = input.failure().unwrap();
    assert!(matches!(
        failure.as_ref(),
        midi::Error::Transport(Error::Native(_))
    ));
    let midi::Error::Shared(closed) = close_error else {
        panic!("shared error expected")
    };
    assert!(Arc::ptr_eq(&failure, &closed));
    assert!(input.check_health().is_err());
    assert_eq!(input.dropped_packets(), 1);
    input.close().unwrap();
    drop(output);
}

#[test]
fn high_level_virtual_ports_preserve_messages_and_terminal_close() {
    use middy::{events::InputItem, messages::Message, midi};
    let _fixture = enable_fixture();
    for encoding in [Encoding::Midi1Bytes, Encoding::Ump] {
        for virtual_input in [true, false] {
            let name = format!("Clavier é 🎹-{encoding:?}-{virtual_input}");
            let mut input = midi::Input::new()
                .with_transport(InputOptions {
                    encoding,
                    ..InputOptions::default()
                })
                .unwrap();
            let mut output = midi::Output::new()
                .with_transport(OutputOptions {
                    encoding,
                    ..OutputOptions::default()
                })
                .unwrap();
            if virtual_input {
                input = input.create_virtual(&name).unwrap();
                let port = output
                    .ports()
                    .unwrap()
                    .into_iter()
                    .find(|p| p.name() == name)
                    .unwrap();
                output = output.connect(&port).unwrap();
            } else {
                output = output.create_virtual(&name).unwrap();
                let port = input
                    .ports()
                    .unwrap()
                    .into_iter()
                    .find(|p| p.name() == name)
                    .unwrap();
                input = input.connect(&port).unwrap();
            }
            assert!(!input.closed() && !output.closed());
            let stream = input.stream().unwrap().to_owned();
            let clock = input.clock().unwrap().clone();
            let packet = match encoding {
                Encoding::Midi1Bytes => Packet::Bytes(vec![0x90, 60, 100]),
                Encoding::Ump => Packet::Ump(vec![0x40903c00, 0xc0000000]),
            };
            output.send(packet.clone()).unwrap();
            let received = input
                .receive(Some(Duration::from_secs(2)), None)
                .unwrap()
                .unwrap();
            let InputItem::Message(message) = received else {
                panic!("expected decoded message")
            };
            assert!(message.timestamp().is_some());
            assert_eq!(message.stream(), Some(input.stream().unwrap()));
            match message.as_ref() {
                middy::events::Payload::Message(middy::messages::AnyMessage::NoteOn(v))
                    if v.version() == 1 =>
                {
                    assert_eq!(v.velocity(), 100)
                }
                middy::events::Payload::Message(middy::messages::AnyMessage::NoteOn(v)) => {
                    assert_eq!(v.velocity(), 0xc000)
                }
                _ => panic!("unexpected decoded message"),
            }
            output.close().unwrap();
            output.close().unwrap();
            input.close().unwrap();
            input.close().unwrap();
            assert!(input.closed() && output.closed());
            assert_eq!(input.stream().unwrap(), stream);
            assert_eq!(input.clock().unwrap(), &clock);
            assert!(input.failure().is_none());
            assert!(input.check_health().is_err());
            assert!(input.create_virtual(&name).is_err());
            assert!(output.send(packet).is_err());
            assert!(output.create_virtual(&name).is_err());
        }
    }
}

#[test]
fn failed_discovery_returns_no_snapshot_and_allows_explicit_rediscovery() {
    let _fixture = enable_fixture();
    for encoding in [Encoding::Midi1Bytes, Encoding::Ump] {
        let name = format!("discovery-recovery-{encoding:?}");
        let input = Input::new(InputOptions {
            encoding,
            ..InputOptions::default()
        })
        .unwrap()
        .create_virtual(&name, |_| {})
        .unwrap();
        let output = Output::new(OutputOptions {
            encoding,
            ..OutputOptions::default()
        })
        .unwrap();
        let port = output
            .ports()
            .unwrap()
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap();
        fail_query(port.backend_id() as u32);
        assert!(matches!(output.ports(), Err(Error::Native(_))));
        let port = output
            .ports()
            .unwrap()
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap();
        let connection = output.connect(&port).unwrap();
        drop(connection.close().unwrap());
        drop(input.close().unwrap());
    }
}

#[test]
fn compound_send_stops_at_each_failed_boundary_and_reports_known_progress() {
    let _fixture = enable_fixture();
    for command in [
        middy::messages::AnyCommand::ParameterSet(
            middy::messages::ParameterSet::new(1234, 10000)
                .and_then(|m| m.with_family(middy::controls::ParameterFamily::Nrpn))
                .and_then(|m| m.with_resolution(14))
                .and_then(|m| m.with_channel(1))
                .unwrap(),
        ),
        middy::messages::AnyCommand::ProgramChange(
            middy::messages::ProgramChange::new(128)
                .and_then(|m| m.with_bank(0, 0))
                .and_then(|m| m.with_bank(121, 3))
                .and_then(|m| m.with_channel(1))
                .unwrap(),
        ),
    ] {
        let expected = middy::midi1::expand(&command).unwrap();
        let total = expected.len();
        for accepted in 0..expected.len() {
            let name = format!("compound-failure-{accepted}");
            let (sender, receiver) = mpsc::channel();
            let input = Input::new(InputOptions::default())
                .unwrap()
                .create_virtual(&name, move |packet| {
                    sender.send(packet.packet).unwrap();
                })
                .unwrap();
            let output = Output::new(OutputOptions::default()).unwrap();
            let port = output
                .ports()
                .unwrap()
                .into_iter()
                .find(|p| p.name() == name)
                .unwrap();
            fail_send_after(u32::try_from(port.backend_id()).unwrap(), accepted as i32);
            let output = output.connect(&port).unwrap();
            assert!(
                matches!(output.send_command(&command), Err(Error::CompoundSend { completed_messages: Some(n), total_messages, .. }) if n == accepted && total_messages == total)
            );
            let actual: Vec<_> = receiver.try_iter().collect();
            let expected: Vec<_> = expected[..accepted]
                .iter()
                .map(|m| Packet::Bytes(middy::midi1::encode(m).unwrap()))
                .collect();
            assert_eq!(actual, expected);
            drop(output);
            drop(input.close().unwrap());
        }
    }
}

#[test]
fn followed_batch_confirms_only_the_sent_prefix_and_releases_it_on_return() {
    let _fixture = enable_fixture();
    let name = "followed-batch-progress";
    let (send, received) = mpsc::channel();
    let input = Input::new(Default::default())
        .unwrap()
        .create_virtual(name, move |p| send.send(p.packet).unwrap())
        .unwrap();
    let mut output = middy::Output::new()
        .with_port(name)
        .unwrap()
        .with_channel(3)
        .unwrap();
    let ports = output.ports().unwrap();
    let port = ports.iter().find(|p| p.name() == name).unwrap();
    fail_send_after(port.backend_id().try_into().unwrap(), 1);
    let failure = output
        .send([60, 61, 62].map(|n| middy::NoteOn::new(n).unwrap()))
        .unwrap_err();
    fail_send_after(port.backend_id().try_into().unwrap(), -1);
    assert_eq!(failure.report.sent_events, 1);
    assert_eq!(failure.report.buffered_events, 0);
    for status in [0x92, 0x82] {
        let packet = received.recv_timeout(Duration::from_secs(3)).unwrap();
        let Packet::Bytes(bytes) = packet else {
            panic!("expected MIDI 1")
        };
        assert_eq!(&bytes[..2], &[status, 60]);
    }
    assert_eq!(output.recovery().recovery_sent, 1);
    output.close().unwrap();
    assert!(received.try_recv().is_err());
    input.close().unwrap();
}

#[test]
fn prepared_routing_batch_preserves_worker_delivery_progress_and_cleanup() {
    use middy::{drivers::RoutedBytes, midi, routing::Delivery, NoteOn};
    use std::thread;

    const FLAG: &str = "MIDDY_EXPERIMENTAL_DIRECT_SEND";
    const CHILD: &str = "MIDDY_TEST_ROUTING_BATCH_CHILD";
    let Some(mode) = std::env::var_os(CHILD) else {
        for mode in ["worker", "direct"] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.env(CHILD, mode).env_remove(FLAG).args([
                "--exact",
                "prepared_routing_batch_preserves_worker_delivery_progress_and_cleanup",
            ]);
            if mode == "direct" {
                child.env(FLAG, "1");
            }
            assert!(child.status().unwrap().success(), "{mode}");
        }
        return;
    };
    let direct = mode == "direct";
    let _fixture = enable_fixture();
    let deliveries = [60, 61, 62].map(|note| Delivery {
        id: 0,
        route: "forward".into(),
        destination: "output".into(),
        message: NoteOn::new(note).unwrap().into(),
        wire_bytes: 3,
    });
    let packets = Arc::new(RoutedBytes::prepare(&deliveries, Some(2), 3, 9).unwrap());
    for completed in 0..=3 {
        let name = format!("prepared-routing-batch-{completed}");
        let (send, received) = mpsc::channel();
        let target = Arc::new(Mutex::new(std::sync::Weak::<
            middy::transport::OutputConnection,
        >::new()));
        let callback_target = Arc::clone(&target);
        let nested = Arc::clone(&packets);
        let input = Input::new(Default::default())
            .unwrap()
            .create_virtual(&name, move |p| {
                let port = callback_target.lock().unwrap().upgrade().unwrap();
                let result = nested.send(&port);
                send.send((thread::current().id(), p.packet, result))
                    .unwrap();
            })
            .unwrap();
        let output = Output::new(Default::default()).unwrap();
        let port = output
            .ports()
            .unwrap()
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap();
        let output = Arc::new(output.connect(&port).unwrap());
        *target.lock().unwrap() = Arc::downgrade(&output);
        assert_eq!(output.uses_direct_send(), direct);
        if completed < 3 {
            fail_send_after(port.backend_id().try_into().unwrap(), completed as i32);
        }
        let mut tracker = midi::OutputState::default();
        assert!(packets.preflight(&tracker));
        let result = packets.send(&output);
        assert_eq!(packets.completed(&result), completed);
        if completed < 3 {
            assert!(matches!(result, Err(midi::Error::Send(Error::CompoundSend {
                completed_messages: Some(n), total_messages: 3, cause,
            })) if n == completed && matches!(*cause, Error::Native(_))));
        } else {
            result.unwrap();
        }
        let mut delivered = Vec::new();
        for (sender, packet, nested) in received.try_iter() {
            assert_eq!(sender == thread::current().id(), direct);
            assert!(matches!(nested, Err(midi::Error::Send(Error::CompoundSend {
                completed_messages: Some(0), total_messages: 3, cause,
            })) if *cause == Error::CallbackThread));
            delivered.push(packet);
        }
        assert_eq!(
            delivered,
            [60, 61, 62][..completed]
                .iter()
                .map(|note| Packet::Bytes(vec![0x91, *note, 90]))
                .collect::<Vec<_>>()
        );
        packets.confirm(&mut tracker, completed).unwrap();
        assert_eq!(
            tracker.cleanup().collect::<Vec<_>>(),
            [60, 61, 62][..completed]
                .iter()
                .map(|note| Packet::Bytes(vec![0x81, *note, 0]))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            Arc::into_inner(output).unwrap().close().is_err(),
            completed < 3
        );
        input.close().unwrap();
    }
}

#[test]
fn direct_short_sends_use_the_caller_and_preserve_worker_boundaries() {
    // Set the experiment only in a fresh process, never in the parallel test runner.
    const FLAG: &str = "MIDDY_EXPERIMENTAL_DIRECT_SEND";
    if std::env::var_os(FLAG).is_none_or(|value| value != "1") {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env(FLAG, "1")
            .args([
                "--exact",
                "direct_short_sends_use_the_caller_and_preserve_worker_boundaries",
                "simultaneous_raw_and_compound_sends_do_not_interleave_command_messages",
                "compound_send_stops_at_each_failed_boundary_and_reports_known_progress",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let _fixture = enable_fixture();
    let (observed, events) = mpsc::channel();
    let target = Arc::new(Mutex::new(std::sync::Weak::<
        middy::transport::OutputConnection,
    >::new()));
    let callback_target = Arc::clone(&target);
    let name = "direct-short-send";
    let input = Input::new(InputOptions::default())
        .unwrap()
        .create_virtual(name, move |packet| {
            let connection = callback_target.lock().unwrap().upgrade().unwrap();
            let nested = connection.send(&Packet::Bytes(vec![0xf8]));
            observed
                .send((std::thread::current().id(), packet.packet, nested))
                .unwrap();
        })
        .unwrap();
    let mut output = Output::new(OutputOptions::default()).unwrap();
    for pass in 0..2 {
        let port = output
            .ports()
            .unwrap()
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap();
        let connection = Arc::new(output.connect(&port).unwrap());
        assert!(connection.uses_direct_send());
        *target.lock().unwrap() = Arc::downgrade(&connection);
        let caller = std::thread::current().id();
        for bytes in [
            vec![0xb0, 7, 1],
            vec![0xf0, 1, 0xf7],
            vec![0xf0, 2, 3, 0xf7],
        ] {
            let short = bytes[0] != 0xf0;
            let packet = Packet::Bytes(bytes);
            connection.send(&packet).unwrap();
            let (thread, delivered, nested) = events.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(thread == caller, short);
            assert_eq!(delivered, packet);
            assert_eq!(nested, Err(Error::CallbackThread));
        }
        let connection = Arc::into_inner(connection).unwrap();
        if pass == 1 {
            fail_send_after(port.backend_id().try_into().unwrap(), 0);
            let packet = Packet::Bytes(vec![0xf8]);
            let error = connection.send(&packet).unwrap_err();
            assert!(matches!(error, Error::Native(_)));
            assert_eq!(connection.send(&packet), Err(error));
            assert!(events.try_recv().is_err());
            assert!(connection.close().is_err());
            break;
        }
        output = connection.close().unwrap();
    }
    input.close().unwrap();
}

#[test]
fn simultaneous_raw_and_compound_sends_do_not_interleave_command_messages() {
    use std::sync::{Barrier, Mutex};
    let _fixture = enable_fixture();
    let received = Arc::new(Mutex::new(Vec::new()));
    let capture = Arc::clone(&received);
    let name = "compound-serialization";
    let input = Input::new(InputOptions::default())
        .unwrap()
        .create_virtual(name, move |packet| {
            capture.lock().unwrap().push(packet.packet);
        })
        .unwrap();
    let output = Output::new(OutputOptions::default()).unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|p| p.name() == name)
        .unwrap();
    let output = output.connect(&port).unwrap();
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            barrier.wait();
            for _ in 0..50 {
                loop {
                    match output.send_command(
                        &middy::messages::ParameterSet::new(0, 128)
                            .and_then(|m| m.with_resolution(14))
                            .and_then(|m| m.with_channel(1))
                            .unwrap(),
                    ) {
                        Ok(()) => break,
                        Err(Error::CompoundSend {
                            completed_messages: Some(0),
                            cause,
                            ..
                        }) if *cause == Error::Busy => std::thread::yield_now(),
                        result => panic!("unexpected fixture send result {result:?}"),
                    }
                }
            }
        });
        scope.spawn(|| {
            barrier.wait();
            for _ in 0..50 {
                loop {
                    match output.send(&Packet::Bytes(vec![0xf8])) {
                        Ok(()) => break,
                        Err(Error::Busy) => std::thread::yield_now(),
                        result => panic!("unexpected fixture send result {result:?}"),
                    }
                }
            }
        });
    });
    let expected: Vec<_> = middy::midi1::expand(
        &middy::messages::ParameterSet::new(0, 128)
            .and_then(|m| m.with_resolution(14))
            .and_then(|m| m.with_channel(1))
            .unwrap(),
    )
    .unwrap()
    .iter()
    .map(|m| Packet::Bytes(middy::midi1::encode(m).unwrap()))
    .collect();
    let mut received = received.lock().unwrap().clone().into_iter().peekable();
    let mut commands = 0;
    let mut clocks = 0;
    while let Some(packet) = received.next() {
        if packet == Packet::Bytes(vec![0xf8]) {
            clocks += 1;
        } else {
            assert_eq!(packet, expected[0]);
            for packet in &expected[1..] {
                assert_eq!(received.next().as_ref(), Some(packet));
            }
            commands += 1;
        }
    }
    assert_eq!((commands, clocks), (50, 50));
    drop(output.close().unwrap());
    drop(input.close().unwrap());
}

#[test]
fn ffi_round_trip_preserves_bytes_ump_clocks_and_client_ownership() {
    let _fixture = enable_fixture();
    for (encoding, packet) in [
        (Encoding::Midi1Bytes, Packet::Bytes(vec![0x90, 60, 100])),
        (Encoding::Ump, Packet::Ump(vec![0x40903c00, 0xc0000000])),
    ] {
        for timestamps in [TimestampMode::Absolute, TimestampMode::Off] {
            let options = InputOptions {
                encoding,
                timestamps,
                ..InputOptions::default()
            };
            let name = format!("fixture-{encoding:?}-{timestamps:?}");
            let (sender, receiver) = mpsc::channel();
            let input = Input::new(options)
                .unwrap()
                .create_virtual(&name, move |packet| {
                    sender.send(packet).unwrap();
                })
                .unwrap();
            let output = Output::new(OutputOptions {
                encoding: options.encoding,
                backend: options.backend,
            })
            .unwrap();
            let port = output
                .ports()
                .unwrap()
                .into_iter()
                .find(|port| port.name() == name)
                .unwrap();
            let output = output.connect(&port).unwrap();
            drop(Input::new(options).unwrap());
            drop(
                Output::new(OutputOptions {
                    encoding: options.encoding,
                    backend: options.backend,
                })
                .unwrap(),
            );
            output.send(&packet).unwrap();
            let received = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(received.packet, packet);
            assert_eq!(received.clock, input.clock());
            assert_eq!(
                received.timestamp_ns.is_some(),
                timestamps == TimestampMode::Absolute
            );
            drop(output.close().unwrap());
            let client = input.close().unwrap();
            let reopened = client.create_virtual(&name, |_| {}).unwrap();
            assert_ne!(received.clock, reopened.clock());
            drop(reopened.close().unwrap());
        }
    }
}

#[test]
fn ffi_input_connect_and_virtual_output_use_cloned_source_metadata() {
    let _fixture = enable_fixture();
    for encoding in [Encoding::Midi1Bytes, Encoding::Ump] {
        let options = InputOptions {
            encoding,
            ..InputOptions::default()
        };
        let name = format!("fixture-source-{encoding:?}");
        let output = Output::new(OutputOptions {
            encoding: options.encoding,
            backend: options.backend,
        })
        .unwrap()
        .create_virtual(&name)
        .unwrap();
        let input = Input::new(options).unwrap();
        let port = input
            .ports()
            .unwrap()
            .into_iter()
            .find(|port| port.name() == name)
            .unwrap();
        let (sender, receiver) = mpsc::channel();
        let input = input
            .connect(&port, move |packet| {
                sender.send(packet).unwrap();
            })
            .unwrap();
        let packet = if encoding == Encoding::Midi1Bytes {
            Packet::Bytes(vec![0x90, 60, 100])
        } else {
            Packet::Ump(vec![0x40903c00, 0xc0000000])
        };
        output.send(&packet).unwrap();
        assert_eq!(
            receiver
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .packet,
            packet
        );
        drop(input.close().unwrap());
        drop(output.close().unwrap());
    }
}

#[test]
fn failed_input_disposal_retains_callback_context_and_suppresses_delivery() {
    let _fixture = enable_fixture();
    let dropped = Arc::new(AtomicBool::new(false));
    struct Probe(Arc<AtomicBool>);
    impl Drop for Probe {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let probe = Probe(Arc::clone(&dropped));
    let (sender, receiver) = mpsc::channel();
    let name = "fixture-retained-input";
    let input = Input::new(InputOptions::default())
        .unwrap()
        .create_virtual(name, move |packet| {
            std::hint::black_box(&probe);
            sender.send(packet).unwrap();
        })
        .unwrap();
    let output = Output::new(OutputOptions::default()).unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|port| port.name() == name)
        .unwrap();
    let endpoint = u32::try_from(port.backend_id()).unwrap();
    fail_disposal(endpoint);
    assert!(input.close().is_err());
    assert!(endpoint_exists(endpoint));
    assert_eq!(emit(endpoint, &[0x90, 60, 100]), 0);
    assert!(receiver.try_recv().is_err());
    assert!(!dropped.load(Ordering::SeqCst));
    drop(output);
}

#[test]
#[ignore = "requires a fresh process with all 32 native client slots available"]
fn repeated_failed_disposals_each_retain_one_endpoint_and_client_slot() {
    let _fixture = enable_fixture();
    let observer = Output::new(OutputOptions::default()).unwrap();
    let mut retained = Vec::new();
    for i in 0..3 {
        let name = format!("retained-after-disposal-{i}");
        let input = Input::new(InputOptions::default())
            .unwrap()
            .create_virtual(&name, |_| {})
            .unwrap();
        let port = observer
            .ports()
            .unwrap()
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap();
        let endpoint = u32::try_from(port.backend_id()).unwrap();
        fail_disposal(endpoint);
        assert!(input.close().is_err());
        retained.push(endpoint);
    }
    assert!(retained.into_iter().all(endpoint_exists));
    let remaining: Vec<_> = (0..28)
        .map(|_| Output::new(OutputOptions::default()).unwrap())
        .collect();
    assert!(matches!(
        Output::new(OutputOptions::default()),
        Err(Error::Resource(_))
    ));
    drop(remaining);
}

#[test]
fn ump_send_reports_an_accepted_prefix_and_does_not_retry_after_failure() {
    let _fixture = enable_fixture();
    let options = InputOptions {
        encoding: Encoding::Ump,
        ..InputOptions::default()
    };
    let (sender, receiver) = mpsc::channel();
    let name = "fixture-partial-ump-send";
    let input = Input::new(options)
        .unwrap()
        .create_virtual(name, move |packet| {
            sender.send(packet).unwrap();
        })
        .unwrap();
    let output = Output::new(OutputOptions {
        encoding: options.encoding,
        backend: options.backend,
    })
    .unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|port| port.name() == name)
        .unwrap();
    fail_send_after(u32::try_from(port.backend_id()).unwrap(), 1);
    let output = output.connect(&port).unwrap();
    let result = output.send(&Packet::Ump(vec![
        0x40903c00, 0xc0000000, 0x40903d00, 0x80000000,
    ]));
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("after 2 of 4 words"));
    assert_eq!(
        receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .packet,
        Packet::Ump(vec![0x40903c00, 0xc0000000])
    );
    assert!(output
        .send(&Packet::Ump(vec![0x40903d00, 0x80000000]))
        .is_err());
    assert!(receiver.try_recv().is_err());
    assert!(output.close().is_err());
    drop(input.close().unwrap());
}

#[test]
fn failed_output_disposal_retains_the_endpoint() {
    let _fixture = enable_fixture();
    let name = "fixture-retained-output";
    let output = Output::new(OutputOptions::default())
        .unwrap()
        .create_virtual(name)
        .unwrap();
    let input = Input::new(InputOptions::default()).unwrap();
    let port = input
        .ports()
        .unwrap()
        .into_iter()
        .find(|port| port.name() == name)
        .unwrap();
    let endpoint = u32::try_from(port.backend_id()).unwrap();
    fail_disposal(endpoint);
    assert!(output.close().is_err());
    assert!(endpoint_exists(endpoint));
}

#[test]
fn refreshed_and_foreign_discovery_snapshots_cannot_open_a_connection() {
    let _fixture = enable_fixture();
    let name = "fixture-stale-port";
    let input = Input::new(InputOptions::default())
        .unwrap()
        .create_virtual(name, |_| {})
        .unwrap();
    let output = Output::new(OutputOptions::default()).unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|port| port.name() == name)
        .unwrap();
    output.ports().unwrap();
    assert!(output.connect(&port).is_err());
    let other = Output::new(OutputOptions::default()).unwrap();
    assert!(other.connect(&port).is_err());
    drop(input.close().unwrap());
}

#[test]
fn inline_forward_matches_ordinary_before_and_after_fallback() {
    use middy::{
        events::{InputItem, Payload},
        midi, routing,
    };
    use std::collections::BTreeMap;

    const DISABLE: &str = "MIDDY_DISABLE_INLINE_FORWARD";
    const CHILD: &str = "MIDDY_TEST_INLINE_FORWARD_CHILD";
    const SOURCE: &str = "forward-equivalence-source";
    const DESTINATION: &str = "forward-equivalence-destination";
    let Some(mode) = std::env::var_os(CHILD) else {
        for mode in ["ordinary", "inline"] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .env(CHILD, mode)
                .env_remove("MIDDY_EXPERIMENTAL_DIRECT_SEND")
                .env_remove(DISABLE)
                .args([
                    "--exact",
                    "inline_forward_matches_ordinary_before_and_after_fallback",
                ]);
            if mode == "ordinary" {
                child.env(DISABLE, "1");
            }
            assert!(child.status().unwrap().success(), "{mode}");
        }
        return;
    };
    let inline = mode == "inline";
    let _fixture = enable_fixture();
    concurrent_feedback_during_send(inline, false);
    concurrent_feedback_during_send(inline, true);
    for fail in [false, true] {
        let source = Output::new(OutputOptions::default())
            .unwrap()
            .create_virtual(SOURCE)
            .unwrap();
        let (source_threads, source_thread) = mpsc::channel();
        let observer = Input::new(InputOptions::default()).unwrap();
        let port = observer
            .ports()
            .unwrap()
            .into_iter()
            .find(|port| port.name() == SOURCE)
            .unwrap();
        let observer = observer
            .connect(&port, move |_| {
                source_threads.send(std::thread::current().id()).unwrap();
            })
            .unwrap();

        let mut input = midi::Input::new().with_subprocess(false).unwrap();
        let port = input
            .ports()
            .unwrap()
            .into_iter()
            .find(|port| port.name() == SOURCE)
            .unwrap();
        let mut input = input.connect(&port).unwrap();
        let (sender, received) = mpsc::channel();
        let destination = Input::new(InputOptions::default())
            .unwrap()
            .create_virtual(DESTINATION, move |packet| {
                sender
                    .send((packet.packet, std::thread::current().id()))
                    .unwrap();
            })
            .unwrap();
        let mut output = midi::Output::new().with_subprocess(false).unwrap();
        let port = output
            .ports()
            .unwrap()
            .into_iter()
            .find(|port| port.name() == DESTINATION)
            .unwrap();
        let endpoint = port.backend_id().try_into().unwrap();
        let mut output = output.connect(&port).unwrap();
        if fail {
            fail_send_after(endpoint, 1);
        }
        let (start, started) = mpsc::channel();
        let result = std::thread::scope(|scope| {
            let source = &source;
            scope.spawn(move || {
                started.recv().unwrap();
                // Let forwarding enter its receive wait before delivering the first packet.
                std::thread::sleep(Duration::from_millis(50));
                let packets: &[&[u8]] = if fail {
                    &[&[0x90, 60, 90], &[0x90, 61, 91]]
                } else {
                    &[
                        &[0x90, 60, 90],
                        &[0x91, 61, 91],
                        &[0xf0, 0x7d, 1, 0xf7],
                        &[0xf8],
                    ]
                };
                for bytes in packets {
                    source.send(&Packet::Bytes(bytes.to_vec())).unwrap();
                }
            });
            start.send(()).unwrap();
            input.forward_to(
                &mut output,
                routing::ForwardOptions {
                    channel: Some(1),
                    to_channel: Some(16),
                    include_system: Some(true),
                    duration: Some(Duration::from_secs(1)),
                    ..routing::ForwardOptions::default()
                },
            )
        });

        let observed: Vec<_> = received.try_iter().collect();
        let source_thread_id = source_thread.try_recv().unwrap();
        let (_, delivery_thread) = observed.first().expect("expected accepted first note");
        assert_eq!(*delivery_thread == source_thread_id, inline);
        let packets: Vec<_> = observed.iter().map(|(packet, _)| packet.clone()).collect();
        let first = Packet::Bytes(vec![0x9f, 60, 90]);
        if fail {
            let error = result.unwrap_err();
            assert!(
                matches!(error.cause, midi::Error::Send(Error::Native(_))),
                "{error:?}"
            );
            assert_eq!(packets, [first]);
        } else {
            let mut report = result.unwrap();
            assert_eq!(report.inline_count, u64::from(inline));
            report.inline_count = 0;
            report.batch_stats = (0, 0, 0);
            let expected = routing::Report {
                received: 4,
                filtered: 1,
                admitted: 3,
                confirmed: 3,
                routes: BTreeMap::from([(
                    "forward".into(),
                    routing::RouteReport {
                        admitted: 3,
                        confirmed: 3,
                        ..routing::RouteReport::default()
                    },
                )]),
                ..routing::Report::default()
            };
            assert_eq!(format!("{report:?}"), format!("{expected:?}"));
            assert_eq!(
                packets,
                [
                    first,
                    Packet::Bytes(vec![0xf0, 0x7d, 1, 0xf7]),
                    Packet::Bytes(vec![0xf8]),
                ]
            );
            assert_ne!(observed[1].1, source_thread_id);
            assert_ne!(observed[2].1, source_thread_id);
        }
        assert_eq!(output.close().is_err(), fail);
        if !fail {
            assert_eq!(
                received.try_recv().unwrap().0,
                Packet::Bytes(vec![0x8f, 60, 0])
            );
        }

        let probe = Packet::Bytes(vec![0x90, 62, 92]);
        source.send(&probe).unwrap();
        let item = input
            .receive(Some(Duration::from_secs(1)), None)
            .unwrap()
            .unwrap();
        let InputItem::Message(payload) = item else {
            panic!("expected input after forwarding");
        };
        let Payload::Message(message) = *payload else {
            panic!("expected input message after forwarding");
        };
        assert_eq!(middy::midi1::encode(&message).unwrap(), [0x90, 62, 92]);
        assert!(received.try_recv().is_err());
        input.close().unwrap();
        drop(observer.close().unwrap());
        drop(destination.close().unwrap());
        drop(source.close().unwrap());
    }
}

fn concurrent_feedback_during_send(inline: bool, record: bool) {
    use middy::{archive::Record, midi, routing};
    let mut input = midi::Input::new()
        .with_subprocess(false)
        .unwrap()
        .create_virtual("feedback-input")
        .unwrap();
    let recording = record.then(|| {
        input
            .start_recording(None, &midi::RecordingOptions::default())
            .unwrap()
    });
    let mut output = midi::Output::new().with_subprocess(false).unwrap();
    let endpoint = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|port| port.name() == "feedback-input")
        .unwrap()
        .backend_id()
        .try_into()
        .unwrap();
    let (observed, packets) = mpsc::channel();
    let (status, completed) = mpsc::channel();
    let sink = Input::new(InputOptions::default())
        .unwrap()
        .create_virtual("feedback-output", move |packet| {
            let first = packet.packet == Packet::Bytes(vec![0xf8]);
            observed.send(packet.packet).unwrap();
            if first {
                // Simulate a driver waiting for a callback on a second thread.
                // Break the cycle on timeout so regressions fail without hanging.
                let (done, returned) = mpsc::channel();
                std::thread::spawn(move || {
                    let result = emit(endpoint, &[0xfa]);
                    let _ = done.send(result);
                });
                status
                    .send(returned.recv_timeout(Duration::from_secs(1)))
                    .unwrap();
            }
        })
        .unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|port| port.name() == "feedback-output")
        .unwrap();
    let mut output = output.connect(&port).unwrap();
    let initial = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        emit(endpoint, &[0xf8])
    });
    let report = input
        .forward_to(
            &mut output,
            routing::ForwardOptions {
                duration: Some(Duration::from_millis(500)),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(initial.join().unwrap(), 0);
    assert_eq!(completed.try_recv().unwrap(), Ok(0));
    // Recording owns the decoder and keeps the ordinary routing path.
    assert_eq!(report.inline_count, if inline && !record { 2 } else { 0 });
    assert_eq!(
        (report.received, report.confirmed, report.dropped),
        (2, 2, 0)
    );
    assert_eq!(
        packets.try_iter().collect::<Vec<_>>(),
        [Packet::Bytes(vec![0xf8]), Packet::Bytes(vec![0xfa])]
    );
    if let Some(recording) = recording {
        assert!(
            input
                .stop_recording(Duration::from_secs(1))
                .unwrap()
                .complete
        );
        assert_eq!(
            recording
                .records()
                .unwrap()
                .iter()
                .filter(|r| matches!(r, Record::Event(_)))
                .count(),
            2
        );
    }
    input.close().unwrap();
    output.close().unwrap();
    sink.close().unwrap();
}

#[cfg(feature = "routing-trace")]
mod benchmark_callback_relay {
    use super::*;
    use middy::transport::{callback_relay, InputConnection, OutputConnection};

    const SOURCE: &str = "middy-bench-15-123-source";
    const DESTINATION: &str = "middy-bench-15-123-destination";

    fn endpoints(
        expect_worker: bool,
    ) -> (
        OutputConnection,
        InputConnection,
        u32,
        mpsc::Receiver<Packet>,
    ) {
        let (sender, receiver) = mpsc::channel();
        let mut first = true;
        let destination = Input::new(InputOptions::default())
            .unwrap()
            .create_virtual(DESTINATION, move |packet| {
                if first {
                    // The fixture delivers synchronously on the sending thread.
                    assert_eq!(
                        std::thread::current().name() == Some("middy benchmark routing"),
                        expect_worker
                    );
                    first = false;
                }
                sender.send(packet.packet).unwrap();
            })
            .unwrap();
        let output = Output::new(OutputOptions::default()).unwrap();
        let port = output
            .ports()
            .unwrap()
            .into_iter()
            .find(|port| port.name() == DESTINATION)
            .unwrap();
        let source = output.create_virtual(SOURCE).unwrap();
        (
            source,
            destination,
            port.backend_id().try_into().unwrap(),
            receiver,
        )
    }

    const MESSAGES: [&[u8]; 3] = [&[0x91, 61, 90], &[0x90, 61, 90], &[0xf8]];

    fn ordinary(fail: bool) -> (middy::routing::Report, Vec<Packet>) {
        use middy::{drivers::Sender, events, routing, testing};
        let (source, destination, endpoint, received) = endpoints(false);
        let mut input = testing::Input::new(SOURCE).unwrap();
        let clock = events::Clock::new("c".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
        for bytes in MESSAGES {
            input
                .inject(Packet::Bytes(bytes.to_vec()), clock.clone(), None)
                .unwrap();
        }
        let mut output = middy::Output::new();
        let port = output
            .ports()
            .unwrap()
            .into_iter()
            .find(|p| p.name() == DESTINATION)
            .unwrap();
        let mut output = output.connect(&port).unwrap();
        if fail {
            fail_send_after(endpoint, 1);
        }
        let route = routing::Route::new("relay", SOURCE, DESTINATION)
            .and_then(|route| route.with_channel(Some(1)))
            .and_then(|route| route.with_to_channel(Some(16)))
            .map(|route| route.with_include_system(Some(true)))
            .unwrap();
        let mut router = routing::Router::with_limits(vec![route], 8, 1024).unwrap();
        let mut calls = 0;
        let result = routing::run_with(
            &mut router,
            &mut input,
            |delivery| {
                calls += 1;
                Sender::send(&mut output, delivery.message.clone())
            },
            &mut events::MonotonicClock::default(),
            Some(Duration::from_millis(100)),
            &events::Cancellation::default(),
        );
        assert_eq!(calls, 2);
        assert_eq!(result.is_err(), fail);
        assert_eq!(output.close().is_err(), fail);
        drop(destination.close().unwrap());
        drop(source.close().unwrap());
        (router.snapshot(), received.try_iter().collect())
    }

    #[test]
    fn both_executors_match_ordinary_routing_and_cleanup_even_after_partial_failure() {
        let _fixture = enable_fixture();
        for fail in [false, true] {
            let (expected, packets) = ordinary(fail);
            assert_eq!(expected.filtered, 1);
            assert_eq!(expected.confirmed, if fail { 1 } else { 2 });
            assert_eq!(expected.uncertain_delivery, fail.then_some(1));
            if !fail {
                assert!(
                    matches!(packets.last(), Some(Packet::Bytes(b)) if b.starts_with(&[0x8f, 61]))
                );
            }
            for force_worker in [false, true] {
                let (source, destination, endpoint, received) = endpoints(force_worker);
                let finish = callback_relay(
                    SOURCE,
                    DESTINATION,
                    8,
                    force_worker,
                    Some(1),
                    Some(16),
                    true,
                )
                .unwrap();
                if fail {
                    fail_send_after(endpoint, 1);
                }
                for bytes in MESSAGES {
                    source.send(&Packet::Bytes(bytes.to_vec())).unwrap();
                }
                let report = finish().unwrap();
                drop(destination.close().unwrap());
                drop(source.close().unwrap());
                assert_eq!(report.batch_stats.0, 2);
                assert_eq!(report.filtered, expected.filtered);
                assert_eq!(report.confirmed, expected.confirmed);
                assert_eq!(report.uncertain_delivery, expected.uncertain_delivery);
                assert_eq!(report.reason.is_some(), expected.reason.is_some());
                if fail {
                    assert!(report.reason.unwrap().contains("native MIDI"));
                    assert!(expected.reason.as_ref().unwrap().contains("native MIDI"));
                }
                assert_eq!(received.try_iter().collect::<Vec<_>>(), packets);
            }
        }
    }

    #[test]
    fn input_budget_stops_feedback_and_preserves_the_accepted_prefix() {
        let _fixture = enable_fixture();
        for force_worker in [false, true] {
            let (source, destination, _, received) = endpoints(force_worker);
            let finish =
                callback_relay(SOURCE, DESTINATION, 2, force_worker, None, None, true).unwrap();
            for _ in 0..4 {
                source.send(&Packet::Bytes(vec![0xf8])).unwrap();
            }
            let report = finish().unwrap();
            assert!(report.reason.unwrap().contains("limit"));
            assert_eq!(report.confirmed, 2);
            assert_eq!(report.dropped, 1);
            assert_eq!(report.uncertain_delivery, None);
            assert_eq!(received.try_iter().count(), 2);
            drop(destination.close().unwrap());
            drop(source.close().unwrap());
        }
    }

    // Closing a destination is distinct from a synchronous driver send failure.

    #[test]
    fn destination_removal_stops_the_relay() {
        let _fixture = enable_fixture();
        for force_worker in [false, true] {
            let (source, destination, endpoint, received) = endpoints(force_worker);
            let finish =
                callback_relay(SOURCE, DESTINATION, 8, force_worker, None, None, true).unwrap();
            let first = Packet::Bytes(vec![0x90, 60, 90]);
            source.send(&first).unwrap();
            assert_eq!(
                received.recv_timeout(Duration::from_secs(2)).unwrap(),
                first
            );
            drop(destination.close().unwrap());
            assert!(!endpoint_exists(endpoint));
            source.send(&Packet::Bytes(vec![0x90, 61, 90])).unwrap();
            let report = finish().unwrap();
            assert!(report.reason.is_some());
            assert_eq!(report.confirmed, 1);
            assert!(received.try_recv().is_err());
            drop(source.close().unwrap());
        }
    }
}
