#![cfg(any(
    target_os = "macos",
    all(target_os = "linux", feature = "inline-forward")
))]

#[cfg(target_os = "macos")]
use middy::transport::{Encoding, TimestampMode};
use middy::transport::{Input, InputOptions, Output, OutputOptions, Packet};
use std::sync::mpsc;
use std::time::Duration;

// Explicitly opt in: these tests create temporary software endpoints only.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires authorization to create CoreMIDI virtual ports"]
fn virtual_ports_preserve_byte_and_native_ump_packets() {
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
            let name = format!(
                "middy-test-{}-{encoding:?}-{timestamps:?}",
                std::process::id()
            );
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
            output.send(&packet).unwrap();
            let received = receiver.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(received.packet, packet);
            assert_eq!(received.clock, input.clock());
            assert_eq!(
                received.timestamp_ns.is_some(),
                timestamps == TimestampMode::Absolute
            );
            assert!(!input.callback_panicked());
            drop(output.close().unwrap());
            let client = input.close().unwrap();
            let old_clock = received.clock;
            let reopened = client.create_virtual(&name, |_| {}).unwrap();
            assert_ne!(old_clock, reopened.clock());
            drop(reopened.close().unwrap());
        }
    }
}

#[test]
#[ignore = "requires disposable MIDI virtual ports"]
fn forwarding_preserves_system_traffic_and_tracks_the_output_channel() {
    let origin = format!("middy-forward-in-{}", std::process::id());
    let destination = format!("middy-forward-out-{}", std::process::id());
    let mut source = middy::Input::new().create_virtual(&origin).unwrap();
    let sender = Output::new(OutputOptions::default()).unwrap();
    let port = sender
        .ports()
        .unwrap()
        .into_iter()
        .find(|p| p.name() == origin)
        .unwrap();
    let sender = sender.connect(&port).unwrap();
    let (tx, rx) = mpsc::channel();
    let sink = Input::new(InputOptions::default())
        .unwrap()
        .create_virtual(&destination, move |p| {
            tx.send(p.packet).unwrap();
        })
        .unwrap();
    let mut output = middy::Output::new().with_channel(5).unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|p| p.name() == destination)
        .unwrap();
    let mut output = output.connect(&port).unwrap();
    let send = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        for bytes in [vec![0x90, 60, 90], vec![0xf8], vec![0xf0, 0x7d, 1, 2, 0xf7]] {
            sender.send(&Packet::Bytes(bytes)).unwrap();
        }
        sender
    });
    let report = source
        .forward_to(
            &mut output,
            middy::routing::ForwardOptions {
                duration: Some(Duration::from_millis(500)),
                remap_channel: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
    let sender = send.join().unwrap();
    assert_eq!(report.confirmed, 3);
    output.close().unwrap();
    for bytes in [
        vec![0x94, 60, 90],
        vec![0xf8],
        vec![0xf0, 0x7d, 1, 2, 0xf7],
        vec![0x84, 60, 0],
    ] {
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            Packet::Bytes(bytes)
        );
    }
    sender.send(&Packet::Bytes(vec![0xf8])).unwrap();
    assert!(source
        .receive(Some(Duration::from_secs(2)), None)
        .unwrap()
        .is_some());
    sender.close().unwrap();
    source.close().unwrap();
    sink.close().unwrap();
}

#[test]
#[ignore = "requires disposable MIDI virtual ports"]
fn bounded_feedback_stops_and_reuses_the_same_connections() {
    const MODE: &str = "MIDDY_TEST_FEEDBACK_MODE";
    if std::env::var_os(MODE).is_none() {
        for mode in ["ordinary", "inline"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "bounded_feedback_stops_and_reuses_the_same_connections",
                    "--nocapture",
                ])
                .env(MODE, mode)
                .env(
                    "MIDDY_DISABLE_INLINE_FORWARD",
                    if mode == "ordinary" { "1" } else { "0" },
                )
                .env_remove("MIDDY_EXPERIMENTAL_DIRECT_SEND")
                .status()
                .unwrap();
            assert!(status.success(), "{mode} feedback failed");
        }
        return;
    }
    // Keep teardown inside the timeout too. A wedged driver must not hold up
    // the test runner while dropping a connection or joining the sender.
    let (done, finished) = mpsc::channel();
    let run = std::thread::spawn(move || {
        feedback_rounds();
        done.send(()).unwrap();
    });
    if let Err(mpsc::RecvTimeoutError::Timeout) = finished.recv_timeout(Duration::from_secs(30)) {
        panic!("MIDI feedback did not shut down");
    }
    run.join().unwrap();
}

fn feedback_rounds() {
    use middy::{events::Cancellation, routing::ForwardOptions};

    let inline = std::env::var_os("MIDDY_DISABLE_INLINE_FORWARD").as_deref()
        != Some(std::ffi::OsStr::new("1"));
    let origin = format!("middy-cycle-in-{}", std::process::id());
    let destination = format!("middy-cycle-out-{}", std::process::id());
    let sender = Output::new(OutputOptions::default())
        .unwrap()
        .create_virtual(&origin)
        .unwrap();
    let mut input = middy::Input::new().with_subprocess(false).unwrap();
    let port = input
        .ports()
        .unwrap()
        .into_iter()
        .find(|p| p.name() == origin)
        .unwrap();
    let mut input = input.connect(&port).unwrap();
    let (tx, mut rx) = mpsc::channel();
    let sink = Input::new(InputOptions::default())
        .unwrap()
        .create_virtual(&destination, move |p| {
            tx.send(p.packet).unwrap();
        })
        .unwrap();
    let mut output = middy::Output::new().with_subprocess(false).unwrap();
    let port = output
        .ports()
        .unwrap()
        .into_iter()
        .find(|p| p.name() == destination)
        .unwrap();
    let mut output = output.connect(&port).unwrap();

    for round in 0..16 {
        let cancel = Cancellation::default();
        let report = std::thread::scope(|scope| {
            let (rx, sender, cancel_ref) = (&mut rx, &sender, &cancel);
            let feedback = scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                let expected = Packet::Bytes(vec![0xb0, 1, round]);
                let mut packet = expected.clone();
                // Feed back only the packet actually received, with a hard
                // hop limit independent of cancellation and route duration.
                for _ in 0..64 {
                    sender.send(&packet).unwrap();
                    packet = rx.recv_timeout(Duration::from_secs(1)).unwrap();
                    assert_eq!(packet, expected);
                }
                cancel_ref.cancel();
            });
            let result = input.forward_to(
                &mut output,
                ForwardOptions {
                    duration: Some(Duration::from_secs(3)),
                    cancel: Some(&cancel),
                    ..Default::default()
                },
            );
            feedback.join().unwrap();
            result.unwrap()
        });
        assert_eq!(report.received, 64);
        assert_eq!(report.confirmed, 64);
        assert_eq!(report.inline_count, if inline { 64 } else { 0 });
        assert_eq!(report.dropped, 0);
        assert_eq!(report.pending, 0);
        assert!(report.uncertain_delivery.is_none());
        assert_eq!(report.reason.as_deref(), Some("cancelled by caller"));
    }
    input.close().unwrap();
    output.close().unwrap();
    // Closing restores the last modulation value to zero exactly once.
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap(),
        Packet::Bytes(vec![0xb0, 1, 0])
    );
    sender.close().unwrap();
    sink.close().unwrap();
    assert!(rx.try_recv().is_err());
}

#[test]
#[ignore = "requires disposable MIDI virtual ports"]
fn refreshing_ports_rejects_old_discovery_snapshots() {
    let name = format!("middy-stale-test-{}", std::process::id());
    let input = Input::new(InputOptions::default())
        .unwrap()
        .create_virtual(&name, |_| {})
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
    drop(input.close().unwrap());
}
