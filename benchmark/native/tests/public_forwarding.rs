#![cfg(target_os = "macos")]

#[path = "../src/mixed.rs"]
mod mixed;

use std::io::{BufRead, BufReader, Lines, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use middy::transport::{InputOptions, OutputOptions};
use middy::{routing, Backend, Input, Message, Output};

const PATH_ENV: &str = "MIDDY_BENCH_FORWARD_PATH";
const WORKLOAD_ENV: &str = "MIDDY_BENCH_FORWARD_WORKLOAD";
const DIRECT_ENV: &str = "MIDDY_EXPERIMENTAL_DIRECT_SEND";
const PATHS: [&str; 8] = [
    "individual",
    "batch-8",
    "batch-16",
    "batch-32",
    "batch-64",
    "batch-128",
    "routing",
    "direct",
];
const WORKLOADS: [(&str, usize, u64); 4] = [
    ("low", 256, 2_000_000),
    ("sustained", 200_000, 10_000),
    ("packed", 8000, 125_000),
    ("clock", 72, 20_833_333),
];

#[test]
#[ignore = "requires disposable CoreMIDI endpoints"]
fn benchmark_routing() {
    run_trials(true);
}

#[cfg(feature = "routing-trace")]
#[test]
#[ignore = "requires disposable CoreMIDI endpoints"]
fn benchmark_clock_stages() {
    measure("clock-precise", "routing", 1440, 20_833_333);
}

#[cfg(feature = "inline-forward")]
#[test]
#[ignore = "requires disposable CoreMIDI endpoints"]
fn benchmark_inline_forwarding_clock_pair() {
    const MODE_ENV: &str = "MIDDY_BENCH_INLINE_FORWARD_PATH";
    const DISABLE_ENV: &str = "MIDDY_DISABLE_INLINE_FORWARD";
    const PULSES: usize = 288;
    const INTERVAL_NS: u64 = 60_000_000_000 / (120 * 24);
    if let Ok(mode) = std::env::var(MODE_ENV) {
        assert!(matches!(mode.as_str(), "ordinary" | "inline"));
        measure("clock-precise", &mode, PULSES, INTERVAL_NS);
        return;
    }

    let executable = std::env::current_exe().unwrap();
    for (round, modes) in [["ordinary", "inline"], ["inline", "ordinary"]]
        .into_iter()
        .enumerate()
    {
        for mode in modes {
            println!("Round {}: {mode}", round + 1);
            let mut command = Command::new(&executable);
            command
                .args([
                    "--exact",
                    "benchmark_inline_forwarding_clock_pair",
                    "--ignored",
                    "--nocapture",
                ])
                .env(MODE_ENV, mode)
                .env_remove(DIRECT_ENV)
                .env_remove(DISABLE_ENV);
            if mode == "ordinary" {
                command.env(DISABLE_ENV, "1");
            }
            let status = command.status().expect("start paired forwarding trial");
            assert!(status.success(), "{mode} exited with {status}");
        }
    }
}

#[test]
#[ignore = "requires the macOS MIDI server and creates disposable instrument endpoints"]
fn benchmark_public_forwarding() {
    run_trials(false);
}

fn run_trials(routing_only: bool) {
    if let Ok(path) = std::env::var(PATH_ENV) {
        let selected = std::env::var(WORKLOAD_ENV).unwrap();
        let &(workload, count, interval_ns) = WORKLOADS.iter().find(|c| c.0 == selected).unwrap();
        measure(workload, &path, count, interval_ns);
        return;
    }

    let repeats =
        std::env::var("MIDDY_BENCH_FORWARD_TRIALS").map_or(1, |v| v.parse::<usize>().unwrap());
    assert!(repeats > 0);
    let executable = std::env::current_exe().unwrap();
    let mut failures = Vec::new();
    for trial in 0..repeats {
        for (index, (workload, _, _)) in WORKLOADS.iter().enumerate() {
            let mut paths = PATHS;
            if (trial + index) % 2 == 1 {
                paths.reverse();
            }
            for path in paths {
                if (routing_only || matches!(*workload, "packed" | "clock")) && path != "routing" {
                    continue;
                }
                let mut command = Command::new(&executable);
                command
                    .args([
                        "--exact",
                        "benchmark_public_forwarding",
                        "--ignored",
                        "--nocapture",
                    ])
                    .env(PATH_ENV, path)
                    .env(WORKLOAD_ENV, workload)
                    .env_remove(DIRECT_ENV);
                if path == "direct" {
                    command.env(DIRECT_ENV, "1");
                }
                let mut child = command.spawn().expect("start one forwarding trial");
                let deadline = Instant::now() + Duration::from_secs(20);
                let name = format!("{workload} {path}, trial {}", trial + 1);
                loop {
                    if let Some(status) = child.try_wait().unwrap() {
                        if !status.success() {
                            failures.push(format!("{name} exited with {status}"));
                        }
                        break;
                    }
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        child.wait().unwrap();
                        failures.push(format!("{name} exceeded 20 seconds"));
                        break;
                    }
                    thread::sleep(Duration::from_millis(25));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn measure(workload: &'static str, path: &str, count: usize, interval_ns: u64) {
    assert!(count <= mixed::MAX_COUNT);
    let mut instrument = Instrument::start();
    let greeting = instrument.reply();
    let names: Vec<_> = greeting.split_whitespace().collect();
    let ["READY", instrument_source, instrument_destination] = names.as_slice() else {
        panic!("Invalid instrument greeting: {greeting}");
    };
    for (name, suffix) in [
        (instrument_source, "-source"),
        (instrument_destination, "-destination"),
    ] {
        assert!(name.starts_with(&format!("middy-bench-{}-", instrument.child.id())));
        assert!(name.ends_with(suffix));
    }

    let mut source = Input::new()
        .with_transport(InputOptions {
            backend: Some(Backend::CoreMidi),
            ..InputOptions::default()
        })
        .unwrap()
        .with_receive_limits(262_144, 262_144, 8_388_608, 1_048_576)
        .unwrap();
    let ports = source.ports().unwrap();
    let matching: Vec<_> = ports
        .iter()
        .filter(|p| p.name() == *instrument_source)
        .collect();
    let [port] = matching.as_slice() else {
        panic!("Expected one instrument source named {instrument_source}");
    };
    let mut source = if workload == "packed" {
        source
            .with_port(*instrument_source)
            .unwrap()
            .open()
            .unwrap()
    } else {
        source.connect(port).unwrap()
    };

    let mut output = Output::new()
        .with_transport(OutputOptions {
            backend: Some(Backend::CoreMidi),
            ..OutputOptions::default()
        })
        .unwrap();
    let ports = output.ports().unwrap();
    let matching: Vec<_> = ports
        .iter()
        .filter(|p| p.name() == *instrument_destination)
        .collect();
    let [port] = matching.as_slice() else {
        panic!("Expected one instrument destination named {instrument_destination}");
    };
    let mut output = output.connect(port).unwrap();

    #[cfg(feature = "routing-trace")]
    if workload == "clock-precise" && path == "routing" {
        assert!(middy::routing_trace::start(count));
    }
    let capture = thread::spawn(move || {
        instrument.write("clock");
        let start = instrument.count("CLOCK") + 25_000_000;
        let mode = match workload {
            "packed" => "packed",
            "clock" | "clock-precise" => workload,
            _ => "mixed",
        };
        instrument.write(&format!("schedule {count} {interval_ns} {start} {mode}"));
        assert_eq!(instrument.reply(), "OK");
        instrument.write(&format!("wait {count} 8000000000"));
        let received = instrument.count("COUNT");
        assert_eq!(received, count as u64, "destination delivery");
        instrument
    });

    let mut batch_details = String::new();
    if matches!(path, "routing" | "ordinary" | "inline") {
        let report = source
            .forward_to(
                &mut output,
                routing::ForwardOptions {
                    duration: Some(Duration::from_nanos(
                        count as u64 * interval_ns + 500_000_000,
                    )),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(report.confirmed, count as u64, "routing report: {report:?}");
        let (batches, max_batch, peak) = report.batch_stats;
        batch_details = format!("; {batches} batches, max batch {max_batch}, peak pending {peak}");
        #[cfg(feature = "inline-forward")]
        if matches!(path, "ordinary" | "inline") {
            let expected = if path == "inline" { count as u64 } else { 0 };
            assert_eq!(report.inline_count, expected, "routing report: {report:?}");
            batch_details.push_str(&format!(", {} inline", report.inline_count));
        }
        assert!(
            report.uncertain_delivery.is_none(),
            "routing report: {report:?}"
        );
    } else if let Some(maximum) = path.strip_prefix("batch-") {
        let mut forwarded = 0;
        let mut batches = 0;
        let mut max_batch = 0;
        for group in source.batches(maximum.parse().unwrap()).unwrap() {
            let group = group.unwrap();
            let size = group.len();
            output
                .send(group.into_iter().map(Message::without_metadata))
                .unwrap();
            forwarded += size;
            batches += 1;
            max_batch = max_batch.max(size);
            if forwarded >= count {
                break;
            }
        }
        batch_details = format!("; {batches} batches, max batch {max_batch}");
    } else {
        for message in source.by_ref().take(count) {
            output.send(message.unwrap()).unwrap();
        }
    }

    let mut instrument = capture.join().unwrap();
    assert_eq!(source.dropped_packets(), 0);
    instrument.write("sent");
    assert_eq!(instrument.count("SENT"), count as u64);
    let times: Vec<_> = (0..count)
        .map(|index| {
            let [sequence, _, actual] = instrument.fields();
            assert_eq!(sequence, index as u64);
            actual
        })
        .collect();
    assert_eq!(instrument.reply(), "END");
    instrument.write("drain");
    assert_eq!(instrument.count("RECEIVED"), count as u64);
    let mut by_end = 0;
    let mut latencies = Vec::with_capacity(count);
    let last_source = times[count - 1];
    let mut last_destination = last_source;
    for (index, sent) in times.iter().copied().enumerate() {
        let [timestamp, status, first, second] = instrument.fields();
        let bytes = [status, first, second].map(|v| u8::try_from(v).unwrap());
        let expected = if workload.starts_with("clock") {
            [0xf8, 0, 0]
        } else {
            mixed::message(index)
        };
        assert_eq!(bytes, expected, "MIDI event {index}");
        latencies.push(timestamp.checked_sub(sent).expect("receive preceded send"));
        by_end += usize::from(timestamp <= last_source);
        last_destination = last_destination.max(timestamp);
    }
    assert_eq!(instrument.reply(), "END");
    #[cfg(feature = "routing-trace")]
    if workload == "clock-precise" && path == "routing" {
        let columns = middy::routing_trace::finish().expect("complete routing trace");
        let arrivals: Vec<_> = times.iter().zip(&latencies).map(|(s, l)| s + l).collect();
        let stages = [
            "input", "decode", "enqueue", "inbox", "route", "prepare", "output", "delivery",
        ];
        let mut previous = &times;
        for (stage, column) in stages.iter().zip(columns.iter().chain([&arrivals])) {
            assert_eq!(column.len(), count);
            assert!(column.is_sorted());
            let mut durations: Vec<_> = column
                .iter()
                .zip(previous)
                .map(|(end, start)| end.checked_sub(*start).expect("stage time reversed"))
                .collect();
            durations.sort_unstable();
            println!(
                "{stage:10} p99 {:.1} µs",
                durations[(count * 99).div_ceil(100) - 1] as f64 / 1000.0
            );
            previous = column;
        }
    }
    source.close().unwrap();
    output.close().unwrap();

    if matches!(path, "ordinary" | "inline") {
        let mut jitter: Vec<_> = latencies.windows(2).map(|p| p[1].abs_diff(p[0])).collect();
        jitter.sort_unstable();
        println!(
            "Added clock jitter p99 {:.1} µs, {} intervals over 1 ms",
            jitter[(jitter.len() * 99).div_ceil(100) - 1] as f64 / 1000.0,
            jitter.iter().filter(|&&ns| ns > 1_000_000).count()
        );
    }
    latencies.sort_unstable();
    let percentile = |p: usize| latencies[(count * p).div_ceil(100) - 1] as f64 / 1000.0;
    let median = (latencies[(count - 1) / 2] + latencies[count / 2]) as f64 / 2000.0;
    let events_per_second = |end: u64| (count - 1) as f64 * 1e9 / (end - times[0]) as f64;
    let drained_ms = (last_destination - last_source) as f64 / 1e6;
    let verification = if workload.starts_with("clock") {
        "pulse count verified"
    } else {
        "ordered"
    };
    println!(
        "{workload:10} {path:10} {:9.0} offered/s {:9.0} delivered/s; p50 {median:.1} µs p95 {:.1} µs p99 {:.1} µs max {:.1} µs; {by_end}/{count} by source end; {drained_ms:.2} ms to drain; {verification}{batch_details}",
        events_per_second(last_source),
        events_per_second(last_destination),
        percentile(95),
        percentile(99),
        percentile(100),
    );
}

struct Instrument {
    child: Child,
    commands: ChildStdin,
    replies: Lines<BufReader<ChildStdout>>,
}

impl Instrument {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_middy-native-bench"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the independent CoreMIDI benchmark instrument");
        Self {
            commands: child.stdin.take().unwrap(),
            replies: BufReader::new(child.stdout.take().unwrap()).lines(),
            child,
        }
    }

    fn write(&mut self, command: &str) {
        writeln!(self.commands, "{command}").unwrap();
    }

    fn reply(&mut self) -> String {
        self.replies
            .next()
            .expect("benchmark instrument exited")
            .unwrap()
    }

    fn count(&mut self, expected: &str) -> u64 {
        let reply = self.reply();
        let (prefix, count) = reply.split_once(' ').expect("instrument omitted count");
        assert_eq!(prefix, expected);
        count.parse().unwrap()
    }

    fn fields<const N: usize>(&mut self) -> [u64; N] {
        let reply = self.reply();
        let mut fields = reply.split_whitespace();
        let values = std::array::from_fn(|_| fields.next().unwrap().parse().unwrap());
        assert_eq!(fields.next(), None);
        values
    }
}

impl Drop for Instrument {
    fn drop(&mut self) {
        let _ = writeln!(self.commands, "quit");
        let _ = self.child.wait();
    }
}
