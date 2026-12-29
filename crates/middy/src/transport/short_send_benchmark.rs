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
    if !MEASURING.get() {
        return send();
    }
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
    for (name, inline, interval) in [
        ("boxed", false, Duration::ZERO),
        ("inline", true, Duration::ZERO),
        ("paced inline", true, Duration::from_millis(2)),
    ] {
        measure_handoff(&connection, name, inline, interval);
        verify_delivery(name, &mut commands, &mut replies);
        if inline {
            let direct = if interval.is_zero() {
                "direct"
            } else {
                "paced direct"
            };
            measure_direct(&connection, direct, interval);
            verify_delivery(direct, &mut commands, &mut replies);
        }
    }
    connection.close().unwrap();

    writeln!(commands, "quit").unwrap();
    drop(commands);
    assert!(instrument.wait().unwrap().success());
}

fn verify_delivery(name: &str, commands: &mut impl Write, replies: &mut impl BufRead) {
    let count = WARMUP + SAMPLES;
    writeln!(commands, "wait {count} 2000000000").unwrap();
    commands.flush().unwrap();
    let mut line = String::new();
    replies.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), format!("COUNT {count}"), "{name} delivery");
    println!("{name} destination received {count} messages ({WARMUP} warmup + {SAMPLES} measured)");

    writeln!(commands, "clear").unwrap();
    commands.flush().unwrap();
    line.clear();
    replies.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "OK");
}

fn pace(start: Instant, interval: Duration, index: usize) {
    if !interval.is_zero() {
        let deadline = start + interval * (index as u32 + 1);
        if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    }
}

fn measure_handoff(connection: &OutputConnection, name: &str, inline: bool, interval: Duration) {
    for _ in 0..WARMUP {
        send_via_worker(connection, inline);
    }
    connection
        .worker
        .call(|_| {
            WORKER.replace(Vec::with_capacity(SAMPLES));
            MEASURING.set(true);
            Ok(())
        })
        .unwrap();
    let mut caller = Vec::with_capacity(SAMPLES);
    let run_started = Instant::now();
    for index in 0..SAMPLES {
        pace(run_started, interval, index);
        let started = Instant::now();
        let submitted = send_via_worker(connection, inline);
        caller.push((started, submitted, Instant::now()));
    }
    let elapsed = run_started.elapsed();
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
        print_latency(name, phase, samples);
    }
    print_throughput(name, elapsed);
}

fn send_via_worker(connection: &OutputConnection, inline: bool) -> Instant {
    if inline {
        let reply = connection
            .worker
            .submit_short(&BYTES, timed_short_send)
            .unwrap();
        let submitted = Instant::now();
        reply.recv().unwrap();
        submitted
    } else {
        let owned = Packet::Bytes(native::copy(&BYTES).unwrap());
        let reply = connection
            .worker
            .submit(move |native| timed_send(|| native.send(&owned)))
            .unwrap();
        let submitted = Instant::now();
        reply.recv().unwrap().unwrap();
        submitted
    }
}

fn measure_direct(connection: &OutputConnection, name: &str, interval: Duration) {
    // The entire loop runs on the thread that owns the open libremidi output.
    // Use the same short send as the inline handoff for each individual message.
    let (elapsed, mut calls, worker) = connection
        .worker
        .call(move |native| {
            for _ in 0..WARMUP {
                native.send_short(&BYTES)?;
            }
            let mut calls = Vec::with_capacity(SAMPLES);
            WORKER.replace(Vec::with_capacity(SAMPLES));
            MEASURING.set(true);
            let run_started = Instant::now();
            for index in 0..SAMPLES {
                pace(run_started, interval, index);
                let started = Instant::now();
                timed_short_send(native, &BYTES)?;
                calls.push(started.elapsed());
            }
            let elapsed = run_started.elapsed();
            MEASURING.set(false);
            Ok((elapsed, calls, WORKER.take()))
        })
        .unwrap();
    assert_eq!(worker.len(), calls.len());
    let mut driver: Vec<_> = worker
        .into_iter()
        .map(|timing| timing.driver_finished - timing.driver_started)
        .collect();
    print_latency(name, "driver", &mut driver);
    print_latency(name, "call", &mut calls);
    print_throughput(name, elapsed);
}

fn print_latency(name: &str, phase: &str, samples: &mut [Duration]) {
    samples.sort_unstable();
    let percentile = |p: usize| samples[(samples.len() - 1) * p / 100].as_nanos();
    let (p50, p95, p99) = (percentile(50), percentile(95), percentile(99));
    println!("{name} {phase} p50={p50} ns p95={p95} ns p99={p99} ns");
}

fn print_throughput(name: &str, elapsed: Duration) {
    let per_second = SAMPLES as f64 / elapsed.as_secs_f64();
    println!("{name} throughput {per_second:.0} messages/s ({SAMPLES} sends in {elapsed:?})");
}
