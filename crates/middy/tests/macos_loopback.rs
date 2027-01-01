#![cfg(target_os = "macos")]

use middy::transport::{
    Encoding, Input, InputOptions, Output, OutputOptions, Packet, TimestampMode,
};
use std::sync::mpsc;
use std::time::Duration;

// Explicitly opt in: these tests create temporary software endpoints only.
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
#[ignore = "requires authorization to create CoreMIDI virtual ports"]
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
#[ignore = "requires authorization to create CoreMIDI virtual ports"]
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
