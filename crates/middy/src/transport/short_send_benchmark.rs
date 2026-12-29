use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{native, Backend, Native, Output, OutputConnection, OutputOptions, Packet, Result};

thread_local! {
    static MEASURING: Cell<bool> = const { Cell::new(false) };
    static DRIVER: Cell<Option<(Instant, Instant)>> = const { Cell::new(None) };
    static WORKER: RefCell<Vec<WorkerTiming>> = const { RefCell::new(Vec::new()) };
}

struct WorkerTiming {
    entered: Instant,
    driver_started: Instant,
    driver_finished: Instant,
    completed: Instant,
}

pub(super) fn driver_start() -> Option<Instant> {
    MEASURING.get().then(Instant::now)
}

pub(super) fn driver_end(started: Option<Instant>) {
    if let Some(started) = started {
        DRIVER.set(Some((started, Instant::now())));
    }
}

fn timed_send(send: impl FnOnce() -> Result<()>) -> Result<()> {
    let entered = Instant::now();
    let result = send();
    let completed = Instant::now();
    let (driver_started, driver_finished) = DRIVER.take().expect("native driver was called");
    WORKER.with_borrow_mut(|samples| {
        samples.push(WorkerTiming {
            entered,
            driver_started,
            driver_finished,
            completed,
        });
    });
    result
}

fn timed_short_send(native: &mut Native, bytes: &[u8]) -> Result<()> {
    timed_send(|| native.send_short(bytes))
}

const SAMPLES: usize = 5_000;
const WARMUP: usize = 500;
const BYTES: [u8; 3] = [0xb0, 7, 100];

#[test]
#[ignore = "requires the macOS MIDI server and the built middy-native-bench instrument"]
fn profile_short_send_roundtrip() {
    let executable = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/benchmark-native/release/middy-native-bench");
    let mut instrument = Command::new(executable)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the independent CoreMIDI benchmark instrument");
    let mut commands = instrument.stdin.take().unwrap();
    let mut replies = BufReader::new(instrument.stdout.take().unwrap());
    let mut line = String::new();
    replies.read_line(&mut line).unwrap();
    let names: Vec<_> = line.split_whitespace().collect();
    let ["READY", _, destination] = names.as_slice() else {
        panic!("invalid instrument greeting: {line}");
    };
    assert!(destination.starts_with(&format!("middy-bench-{}-", instrument.id())));
    assert!(destination.ends_with("-destination"));

    let output = Output::new(OutputOptions {
        backend: Some(Backend::CoreMidi),
        ..OutputOptions::default()
    })
    .unwrap();
    let ports = output.ports().unwrap();
    let matching: Vec<_> = ports.iter().filter(|p| p.name() == *destination).collect();
    let [port] = matching.as_slice() else {
        panic!("expected one instrument-owned endpoint named {destination}");
    };
    let connection = output.connect(port).unwrap();
    let packet = Packet::Bytes(BYTES.to_vec());
    for _ in 0..WARMUP {
        connection.send(&packet).unwrap();
    }
    measure(&connection, "boxed", false);
    measure(&connection, "inline", true);
    connection.close().unwrap();

    let count = WARMUP + 2 * SAMPLES;
    writeln!(commands, "wait {count} 2000000000").unwrap();
    commands.flush().unwrap();
    line.clear();
    replies.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), format!("COUNT {count}"));
    writeln!(commands, "quit").unwrap();
    drop(commands);
    assert!(instrument.wait().unwrap().success());
}

fn measure(connection: &OutputConnection, name: &str, inline: bool) {
    connection
        .worker
        .call(|_| {
            WORKER.replace(Vec::with_capacity(SAMPLES));
            MEASURING.set(true);
            Ok(())
        })
        .unwrap();
    let mut caller = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let started = Instant::now();
        let submitted;
        if inline {
            let reply = connection
                .worker
                .submit_short(&BYTES, timed_short_send)
                .unwrap();
            submitted = Instant::now();
            reply.recv().unwrap();
        } else {
            let owned = Packet::Bytes(native::copy(&BYTES).unwrap());
            let reply = connection
                .worker
                .submit(move |native| timed_send(|| native.send(&owned)))
                .unwrap();
            submitted = Instant::now();
            reply.recv().unwrap().unwrap();
        }
        caller.push((started, submitted, Instant::now()));
    }
    let worker = connection
        .worker
        .call(|_| {
            MEASURING.set(false);
            Ok(WORKER.take())
        })
        .unwrap();
    assert_eq!(worker.len(), caller.len());
    let mut phases: [Vec<Duration>; 7] = std::array::from_fn(|_| Vec::with_capacity(SAMPLES));
    for ((started, submitted, received), worker) in caller.into_iter().zip(worker) {
        for (samples, duration) in phases.iter_mut().zip([
            submitted - started,
            worker.entered - started,
            worker.driver_started - worker.entered,
            worker.driver_finished - worker.driver_started,
            worker.completed - worker.driver_finished,
            received - worker.completed,
            received - started,
        ]) {
            samples.push(duration);
        }
    }
    for (phase, samples) in [
        "submission",
        "submission start to worker entry",
        "worker entry to driver",
        "driver",
        "driver return to worker completion",
        "worker completion to reply",
        "roundtrip",
    ]
    .into_iter()
    .zip(&mut phases)
    {
        samples.sort_unstable();
        let p50 = samples[(samples.len() - 1) / 2].as_nanos();
        let p95 = samples[(samples.len() - 1) * 95 / 100].as_nanos();
        println!("{name} {phase} p50={p50} ns p95={p95} ns");
    }
}
