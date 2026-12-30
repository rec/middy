#![cfg(target_os = "macos")]

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use middy::transport::{Backend, OutputOptions};
use middy::{ControlChange, Output};

const WARMUP: usize = 500;
const SAMPLES: usize = 5_000;
const TOTAL: usize = WARMUP + SAMPLES;

#[test]
#[ignore = "requires the macOS MIDI server and creates disposable instrument endpoints"]
fn benchmark_public_output() {
    let mode = if std::env::var_os("MIDDY_EXPERIMENTAL_DIRECT_SEND").is_some_and(|v| v == "1") {
        "direct"
    } else {
        "worker"
    };
    let mut instrument = Command::new(env!("CARGO_BIN_EXE_middy-native-bench"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the independent CoreMIDI benchmark instrument");
    let mut commands = instrument.stdin.take().unwrap();
    let mut replies = BufReader::new(instrument.stdout.take().unwrap()).lines();
    let mut reply = || {
        replies
            .next()
            .expect("benchmark instrument exited")
            .unwrap()
    };
    let greeting = reply();
    let names: Vec<_> = greeting.split_whitespace().collect();
    let ["READY", _, destination] = names.as_slice() else {
        panic!("invalid instrument greeting: {greeting}");
    };
    assert!(destination.starts_with(&format!("middy-bench-{}-", instrument.id())));
    assert!(destination.ends_with("-destination"));

    let mut output = Output::new()
        .with_transport(OutputOptions {
            backend: Some(Backend::CoreMidi),
            ..OutputOptions::default()
        })
        .unwrap();
    let ports = output.ports().unwrap();
    let matching: Vec<_> = ports.iter().filter(|p| p.name() == *destination).collect();
    let [port] = matching.as_slice() else {
        panic!("expected one instrument-owned endpoint named {destination}");
    };
    let mut output = output.connect(port).unwrap();

    for (phase, interval) in [
        ("unpaced", Duration::ZERO),
        ("500 Hz", Duration::from_millis(2)),
    ] {
        let offset = if interval.is_zero() { 0 } else { TOTAL };
        let expected: Vec<_> = (offset..offset + TOTAL)
            .map(|index| {
                // Sequence bits span three bytes while avoiding tracked controllers.
                [
                    0xb0 | (index >> 12) as u8,
                    16 + (index % 32) as u8,
                    ((index >> 5) % 128) as u8,
                ]
            })
            .collect();
        let messages: Vec<_> = expected
            .iter()
            .map(|[status, controller, value]| {
                ControlChange::new(i64::from(*controller), i64::from(*value))
                    .unwrap()
                    .with_channel(i64::from(status & 0x0f) + 1)
                    .unwrap()
            })
            .collect();
        let mut latency = Vec::with_capacity(SAMPLES);
        for message in messages.iter().take(WARMUP) {
            output.send(message.clone()).unwrap();
        }
        writeln!(commands, "wait {WARMUP} 2000000000").unwrap();
        assert_eq!(reply(), format!("COUNT {WARMUP}"), "{phase} warmup");

        let started = Instant::now();
        for (index, message) in messages.into_iter().skip(WARMUP).enumerate() {
            if !interval.is_zero() {
                let deadline = started + interval * index as u32;
                if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
            let call_started = Instant::now();
            let result = output.send(message);
            latency.push(call_started.elapsed());
            result.unwrap();
        }
        let elapsed = started.elapsed();

        writeln!(commands, "wait {TOTAL} 2000000000").unwrap();
        assert_eq!(reply(), format!("COUNT {TOTAL}"), "{phase} delivery");
        writeln!(commands, "drain").unwrap();
        assert_eq!(reply(), format!("RECEIVED {TOTAL}"));
        for (index, bytes) in expected.iter().enumerate() {
            let sample = reply();
            let mut fields = sample.split_whitespace();
            let _: u64 = fields.next().unwrap().parse().unwrap();
            let received = std::array::from_fn(|_| fields.next().unwrap().parse::<u8>().unwrap());
            assert_eq!(fields.next(), None);
            assert_eq!(&received, bytes, "{phase} MIDI message {index}");
        }
        assert_eq!(reply(), "END");

        latency.sort_unstable();
        let percentile = |p: usize| latency[(SAMPLES - 1) * p / 100].as_nanos();
        println!(
            "{mode} {phase}: {:.0} sends/s; p50={} ns p95={} ns p99={} ns; received {TOTAL} in order ({WARMUP} warmup + {SAMPLES} measured)",
            SAMPLES as f64 / elapsed.as_secs_f64(),
            percentile(50),
            percentile(95),
            percentile(99),
        );
    }
    output.close().unwrap();
    writeln!(commands, "quit").unwrap();
    drop(commands);
    assert!(instrument.wait().unwrap().success());
}
