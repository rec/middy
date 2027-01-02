//! No MIDI endpoints: the real subprocess client talks to a controlled native peer.
use middy::{midi, midi::SubprocessOptions, transport, Input, NoteOn, Output};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
static SERIAL: Mutex<()> = Mutex::new(());
fn fixture() -> PathBuf {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY
        .get_or_init(|| {
            let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let directory = project.join("../../target/subprocess-tests");
            std::fs::create_dir_all(&directory).unwrap();
            let path = directory.join(format!(
                "worker-{}{}",
                std::process::id(),
                std::env::consts::EXE_SUFFIX
            ));
            assert!(std::process::Command::new("rustc")
                .args(["--edition=2021", "-O"])
                .arg(project.join("tests/support/subprocess_worker.rs"))
                .arg("-o")
                .arg(&path)
                .status()
                .unwrap()
                .success());
            path
        })
        .clone()
}
fn options(mode: &str) -> SubprocessOptions {
    SubprocessOptions {
        program: fixture(),
        args: vec![mode.into()],
        timeout: Duration::from_secs(1),
    }
}

fn output_fixture(names: &str) -> (PathBuf, PathBuf, SubprocessOptions) {
    let topology = fixture().with_extension("outputs");
    let log = fixture().with_extension("output-log");
    std::fs::write(&topology, names).unwrap();
    std::fs::write(&log, "").unwrap();
    let scans = log.with_extension("scans");
    std::fs::write(&scans, "").unwrap();
    let mut worker = options("broadcast");
    worker.args.extend([
        topology.clone().into_os_string(),
        log.clone().into_os_string(),
        "0".into(),
        scans.into_os_string(),
    ]);
    (topology, log, worker)
}
fn recovery_fixture(mode: &str, names: &str) -> (PathBuf, PathBuf, SubprocessOptions) {
    let topology = fixture().with_extension("recovery-ports");
    let fault = fixture().with_extension("recovery-fault");
    write_ports(&topology, names);
    write_ports(&fault, "");
    let mut worker = options(mode);
    worker.args.extend([
        topology.clone().into_os_string(),
        fault.clone().into_os_string(),
    ]);
    (topology, fault, worker)
}
fn write_ports(topology: &std::path::Path, names: &str) {
    let pending = topology.with_extension("pending");
    std::fs::write(&pending, names).unwrap();
    std::fs::rename(pending, topology).unwrap();
}
fn change_outputs(topology: &std::path::Path, log: &std::path::Path, names: &str) {
    write_ports(topology, names);
    let expected = names.replace('\n', "|");
    let deadline = Instant::now() + Duration::from_secs(3);
    while std::fs::read_to_string(log.with_extension("scans"))
        .unwrap()
        .lines()
        .filter(|s| s.split('\t').nth(2) == Some(expected.as_str()))
        .count()
        < 2
    {
        assert!(
            Instant::now() < deadline,
            "shared scanner did not observe topology"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn sent_to(log: &std::path::Path, name: &str) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .filter_map(|s| {
            let fields: Vec<_> = s.split('\t').collect();
            (fields[0] == name && fields[2] != "close").then(|| fields[2].to_owned())
        })
        .collect()
}
fn default_output(worker: SubprocessOptions) -> Output {
    Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
}
fn wait_for_output(mut predicate: impl FnMut() -> bool, description: &str) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !predicate() {
        assert!(Instant::now() < deadline, "{description}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
#[test]
fn discovery_poller_defaults_to_the_configured_worker() {
    let _serial = SERIAL.lock().unwrap();
    let (_, _, worker) = output_fixture("Synth\n");
    let invalid = transport::subprocess::SubprocessOptions {
        timeout: Duration::ZERO,
        ..worker.clone()
    };
    assert!(
        middy::discovery::Poller::new(transport::Encoding::Midi1Bytes)
            .unwrap()
            .with_subprocess_options(invalid)
            .is_err()
    );
    let mut poller = middy::discovery::Poller::new(transport::Encoding::Midi1Bytes)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap();
    let report = poller.poll().unwrap();
    assert!(!report.stopped, "{:?}", report.reason);
    for direction in ["input", "output"] {
        assert!(report.ports.iter().any(|port| {
            port.endpoint.name() == "Synth" && port.endpoint.direction() == direction
        }));
    }
}

#[test]
fn inputs_and_outputs_share_polling_and_sending_does_not_trigger_scans() {
    use std::collections::BTreeMap;
    let _serial = SERIAL.lock().unwrap();
    let mut names = String::from("Synth\n");
    for n in 0..256 {
        names.push_str(&format!("Pad {n}\n"));
    }
    let (_, log, worker) = output_fixture(&names);
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    for _ in 0..3 {
        let mut input = Input::new()
            .with_subprocess(true)
            .unwrap()
            .with_subprocess_options(worker.clone())
            .unwrap()
            .with_port(std::iter::empty::<&str>())
            .unwrap();
        assert!(input.receive(Some(Duration::ZERO), None).unwrap().is_none());
        inputs.push(input);
        let mut output = Output::new()
            .with_subprocess(true)
            .unwrap()
            .with_subprocess_options(worker.clone())
            .unwrap()
            .with_port("Synth")
            .unwrap();
        output.send(middy::TimingClock::new().unwrap()).unwrap();
        outputs.push(output);
    }
    let scans = log.with_extension("scans");
    let before = std::fs::read_to_string(&scans).unwrap().lines().count();
    let start = Instant::now();
    for _ in 0..100 {
        for output in &mut outputs {
            output.send(middy::TimingClock::new().unwrap()).unwrap();
        }
    }
    std::thread::sleep(Duration::from_millis(350));
    let records = std::fs::read_to_string(&scans).unwrap();
    let budget = 2 * (start.elapsed().as_millis() / 100 + 2) as usize;
    assert!(records.lines().count() - before <= budget);
    let mut calls = BTreeMap::new();
    for record in records.lines() {
        let mut fields = record.split('\t');
        *calls
            .entry((fields.next().unwrap(), fields.next().unwrap()))
            .or_insert(0) += 1;
    }
    assert_eq!(
        calls
            .iter()
            .filter(|((_, input), _)| *input == "true")
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|((_, input), _)| *input == "false")
            .count(),
        4
    );
    assert_eq!(calls.values().filter(|n| **n > 1).count(), 2);
    inputs.pop().unwrap().close().unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert!(std::fs::read_to_string(&scans).unwrap().lines().count() > records.lines().count());
    for input in &mut inputs {
        input.close().unwrap();
    }
    for output in &mut outputs {
        output.close().unwrap();
    }
    drop(inputs);
    drop(outputs);
    std::thread::sleep(Duration::from_millis(150));
    let stopped = std::fs::read_to_string(&scans).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(std::fs::read_to_string(&scans).unwrap(), stopped);
}
#[test]
fn selected_outputs_follow_new_matches_and_keep_independent_cleanup_state() {
    let _serial = SERIAL.lock().unwrap();
    for collection in [false, true] {
        let (topology, log, worker) = output_fixture("Synth A\nSynth B\nOther\n");
        let output = Output::new()
            .with_recover(false)
            .unwrap()
            .with_subprocess(true)
            .unwrap()
            .with_subprocess_options(worker)
            .unwrap();
        let mut output = if collection {
            output.with_port(["Synth *", "* A"])
        } else {
            output.with_port("Synth *")
        }
        .unwrap();
        assert_eq!(
            output.send(NoteOn::new(60).unwrap()).unwrap().sent_events,
            1
        );
        change_outputs(&topology, &log, "Synth A\nSynth B\nSynth C\nOther\n");
        output.send(NoteOn::new(61).unwrap()).unwrap();
        change_outputs(&topology, &log, "Synth A\nSynth C\nOther\n");
        output.send(NoteOn::new(62).unwrap()).unwrap();
        output.close().unwrap();
        assert_eq!(
            sent_to(&log, "Synth A"),
            ["b:903c5a", "b:903d5a", "b:903e5a", "b:803c00", "b:803d00", "b:803e00"]
        );
        assert_eq!(
            sent_to(&log, "Synth B"),
            ["b:903c5a", "b:903d5a", "b:803c00", "b:803d00"]
        );
        assert_eq!(
            sent_to(&log, "Synth C"),
            ["b:903d5a", "b:903e5a", "b:803d00", "b:803e00"]
        );
        assert!(sent_to(&log, "Other").is_empty());
    }
}
#[test]
fn scan_interval_changes_existing_and_future_inputs_and_outputs() {
    let _serial = SERIAL.lock().unwrap();
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            middy::midi::set_scan_interval(Duration::from_millis(100)).unwrap();
        }
    }
    let _reset = Reset;
    middy::midi::set_scan_interval(Duration::from_secs(30)).unwrap();
    let (_, log, worker) = output_fixture("Synth\n");
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker.clone())
        .unwrap()
        .with_port(std::iter::empty::<&str>())
        .unwrap();
    assert!(input.receive(Some(Duration::ZERO), None).unwrap().is_none());
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_port("Synth")
        .unwrap();
    output.send(middy::TimingClock::new().unwrap()).unwrap();
    let scans = log.with_extension("scans");
    let before = std::fs::read_to_string(&scans).unwrap();
    for invalid in [Duration::ZERO, Duration::MAX] {
        assert!(matches!(
            middy::midi::set_scan_interval(invalid),
            Err(transport::Error::Invalid(_))
        ));
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(std::fs::read_to_string(&scans).unwrap(), before);
    let directions = ["true", "false"];
    let scans_for = |contents: &str, direction: &str| {
        contents
            .lines()
            .filter(|s| s.split('\t').nth(1) == Some(direction))
            .count()
    };
    let previous = directions.map(|direction| scans_for(&before, direction));
    middy::midi::set_scan_interval(Duration::from_millis(20)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let after = std::fs::read_to_string(&scans).unwrap();
        if directions
            .into_iter()
            .zip(previous)
            .all(|(direction, count)| scans_for(&after, direction) >= count + 3)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "interval update did not wake both scanners"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    input.close().unwrap();
    output.close().unwrap();
}
#[test]
fn blocked_input_scan_allows_interval_changes_and_output_discovery() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, log, mut worker) = output_fixture("Synth\n");
    worker.timeout = Duration::from_secs(4);
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker.clone())
        .unwrap()
        .with_port(std::iter::empty::<&str>())
        .unwrap();
    input.receive(Some(Duration::ZERO), None).unwrap();
    write_ports(&topology, "!wait!\n");
    let deadline = Instant::now() + Duration::from_secs(2);
    while !std::fs::read_to_string(log.with_extension("scans"))
        .unwrap()
        .contains("!wait!")
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let start = Instant::now();
    middy::midi::set_scan_interval(Duration::from_millis(100)).unwrap();
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_port("!wait!")
        .unwrap();
    output.send(middy::TimingClock::new().unwrap()).unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    write_ports(&topology, "Synth\n");
    input.close().unwrap();
    output.close().unwrap();
}

#[test]
fn shared_scan_failure_reaches_each_input_subscriber() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, _, worker) = output_fixture("Synth\n");
    let mut inputs = Vec::new();
    for _ in 0..2 {
        let mut input = Input::new()
            .with_subprocess(true)
            .unwrap()
            .with_subprocess_options(worker.clone())
            .unwrap()
            .with_port(std::iter::empty::<&str>())
            .unwrap();
        assert!(input.receive(Some(Duration::ZERO), None).unwrap().is_none());
        inputs.push(input);
    }
    write_ports(&topology, "!fatal!\n");
    for input in &mut inputs {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !input.closed() {
            assert!(
                Instant::now() < deadline,
                "idle input did not report worker failure"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(input
            .failure()
            .unwrap()
            .to_string()
            .contains("device enumeration failed"));
        let error = input
            .receive(Some(Duration::from_secs(3)), None)
            .unwrap_err();
        assert!(error.to_string().contains("device enumeration failed"));
    }
    write_ports(&topology, "Synth\n");
    let mut reopened = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_port(std::iter::empty::<&str>())
        .unwrap();
    assert!(reopened
        .receive(Some(Duration::ZERO), None)
        .unwrap()
        .is_none());
    reopened.close().unwrap();
    for input in &mut inputs {
        let _ = input.close();
    }
}

#[test]
fn shared_scan_workers_recover_for_followers_in_both_directions() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, fault, worker) = recovery_fixture("recover_scan", "Existing\n");
    let mut inputs: Vec<_> = (0..2)
        .map(|_| {
            Input::new()
                .with_subprocess(true)
                .unwrap()
                .with_subprocess_options(worker.clone())
                .unwrap()
                .with_port("Reappeared")
                .unwrap()
                .open()
                .unwrap()
        })
        .collect();
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker.clone())
        .unwrap()
        .with_port("Existing")
        .unwrap()
        .open()
        .unwrap();
    write_ports(&fault, "crash");
    for input in [true, false] {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !midi::scan_status().iter().any(|status| {
            status.input == input
                && status.subprocess.as_ref() == Some(&worker)
                && matches!(status.error, Some(transport::Error::Worker(_)))
        }) {
            assert!(
                Instant::now() < deadline,
                "scanner did not report worker loss"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    output.send(middy::TimingClock::new().unwrap()).unwrap();
    write_ports(&topology, "Existing\nReappeared\n");
    write_ports(&fault, "");
    for input in &mut inputs {
        assert!(matches!(
            input.receive(Some(Duration::from_secs(3)), None).unwrap(),
            Some(middy::events::InputItem::Message(_))
        ));
        assert!(!input.closed());
        input.close().unwrap();
    }
    output.close().unwrap();
}

#[test]
fn followed_inputs_reopen_crashed_and_hung_workers_without_hotplug() {
    use middy::events::{InputItem, StreamDiagnosticKind};
    use transport::all::AllItem;
    let _serial = SERIAL.lock().unwrap();
    for (failure, raw) in [("crash", false), ("hang", true)] {
        let (_, fault, worker) = recovery_fixture("recover_input", "Keyboard\n");
        let input = transport::Input::new_subprocess(Default::default(), worker.clone()).unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let follower = input
            .connect_all(
                "source".into(),
                1024,
                raw,
                Some(worker),
                None,
                move |item| {
                    send.send(item).unwrap();
                },
            )
            .unwrap();
        let next = || receive.recv_timeout(Duration::from_secs(4)).unwrap();
        let clock = match next() {
            AllItem::Decoded(InputItem::Message(_)) if !raw => None,
            AllItem::Raw(InputItem::Message(packet), clock) if raw => {
                assert_eq!(packet.sequence, 0);
                Some(clock)
            }
            _ => panic!("initial packet expected"),
        };
        write_ports(&fault, failure);
        let diagnostic = match next() {
            AllItem::Decoded(InputItem::Diagnostic(diagnostic)) if !raw => diagnostic,
            AllItem::Raw(InputItem::Diagnostic(diagnostic), retiring_clock) if raw => {
                assert_eq!(clock.as_ref(), Some(&retiring_clock));
                diagnostic
            }
            _ => panic!("worker disconnect expected"),
        };
        assert_eq!(diagnostic.kind, StreamDiagnosticKind::ClockChange);
        assert_eq!(diagnostic.reason, "MIDI input worker disconnected");
        write_ports(&fault, "");
        match next() {
            AllItem::Decoded(InputItem::Message(_)) if !raw => (),
            AllItem::Raw(InputItem::Message(packet), replacement_clock) if raw => {
                assert_eq!(packet.sequence, 0);
                assert_ne!(clock.as_ref(), Some(&replacement_clock));
            }
            _ => panic!("packet from replacement expected"),
        }
        assert!(follower.worker_failure().is_none());
        follower.close().unwrap();
    }
}

#[test]
fn closing_a_follower_during_a_hung_worker_probe_is_bounded() {
    let _serial = SERIAL.lock().unwrap();
    let (_, fault, worker) = recovery_fixture("recover_input", "Keyboard\n");
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .open()
        .unwrap();
    assert!(matches!(
        input.receive(Some(Duration::from_secs(3)), None).unwrap(),
        Some(middy::events::InputItem::Message(_))
    ));
    write_ports(&fault, "hang-once");
    let deadline = Instant::now() + Duration::from_secs(3);
    while std::fs::read_to_string(&fault).unwrap() == "hang-once" {
        assert!(Instant::now() < deadline, "input worker was never probed");
        std::thread::sleep(Duration::from_millis(5));
    }
    let closing = Instant::now();
    input.close().unwrap();
    assert!(closing.elapsed() < Duration::from_secs(3));
    assert!(input.receive(Some(Duration::ZERO), None).is_err());
}

#[test]
fn vanished_destination_is_reported_for_broadcast_and_pin() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, log, worker) = output_fixture("Good\nGone\n");
    let follower = |pattern| {
        Output::new()
            .with_subprocess(true)
            .unwrap()
            .with_subprocess_options(worker.clone())
            .unwrap()
            .with_port(pattern)
            .unwrap()
    };
    middy::midi::set_scan_interval(Duration::from_secs(60)).unwrap();
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            middy::midi::set_scan_interval(Duration::from_millis(100)).unwrap();
        }
    }
    let _reset = Reset;
    let mut existing = follower("Good");
    existing.send(middy::TimingClock::new().unwrap()).unwrap();
    write_ports(&topology, "Good\n");
    let mut output = follower("*");
    let error = output.send(middy::TimingClock::new().unwrap()).unwrap_err();
    let middy::events::PlaybackCause::Send(midi::Error::BroadcastSend(progress)) = error.cause
    else {
        panic!("expected partial destination report");
    };
    assert_eq!(progress.failed_port.name, "Gone");
    assert_eq!(progress.completed_ports.len(), 1);
    assert_eq!(progress.total_ports, 2);
    let mut mpe = follower("*");
    let note = middy::TimedNote::new(Duration::from_millis(2), 60)
        .unwrap()
        .bend(Duration::from_millis(1), 2.0)
        .unwrap();
    assert!(mpe.send(note).is_err());
    assert_eq!(sent_to(&log, "Good"), ["b:f8", "b:f8"]);
}
#[test]
fn broadcast_recovers_after_reporting_device_and_command_progress() {
    use middy::events::PlaybackCause;
    let _serial = SERIAL.lock().unwrap();
    for compound in [false, true] {
        let (_, log, mut worker) = output_fixture("Good\nFail\nLater\n");
        worker.args[3] = if compound { "1" } else { "0" }.into();
        let recovered = log.with_extension(format!("recovered-{compound}"));
        worker.args.push(recovered.clone().into_os_string());
        let mut output = Output::new()
            .with_recover(false)
            .unwrap()
            .with_subprocess(true)
            .unwrap()
            .with_subprocess_options(worker)
            .unwrap()
            .with_port("*")
            .unwrap();
        let failure = if compound {
            output
                .send(middy::ControlChange::new_with(1, 10000, 14).unwrap())
                .unwrap_err()
        } else {
            output.send(NoteOn::new(60).unwrap()).unwrap_err()
        };
        assert_eq!(failure.report.sent_events, 0);
        let PlaybackCause::Send(error) = failure.cause else {
            panic!("send error expected")
        };
        assert_eq!(error.routing_unavailable(), Some(false));
        let midi::Error::BroadcastSend(error) = error else {
            panic!("destination progress expected")
        };
        assert!(!output.closed());
        assert!(output.worker_failure().is_none());
        assert_eq!(
            error
                .completed_ports
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["Good"]
        );
        assert_eq!(error.failed_port.name, "Fail");
        assert_eq!(error.total_ports, 3);
        if compound {
            assert!(matches!(
                &*error.cause,
                midi::Error::Send(transport::Error::CompoundSend {
                    completed_messages: Some(1),
                    ..
                })
            ));
        }
        assert!(sent_to(&log, "Later").is_empty());
        let mut failed_port_packets = sent_to(&log, "Fail");
        let clock = middy::TimingClock::new().unwrap();
        let failure = output.send(clock.clone()).unwrap_err();
        let PlaybackCause::Send(midi::Error::BroadcastSend(progress)) = failure.cause else {
            panic!("destination progress expected")
        };
        assert_eq!(
            progress
                .completed_ports
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["Good", "Later"]
        );
        assert_eq!(sent_to(&log, "Later"), ["b:f8"]);
        assert_eq!(sent_to(&log, "Fail"), failed_port_packets);

        std::fs::write(&recovered, "ready").unwrap();
        std::thread::sleep(Duration::from_millis(220));
        assert_eq!(output.send(clock).unwrap().sent_events, 1);
        output.close().unwrap();
        assert_eq!(sent_to(&log, "Later"), ["b:f8", "b:f8"]);
        failed_port_packets.push("b:f8".to_owned());
        assert_eq!(sent_to(&log, "Fail"), failed_port_packets);
        assert!(sent_to(&log, "Good")
            .contains(&if compound { "b:b00100" } else { "b:803c00" }.to_owned()));
    }
}

#[test]
fn recovering_broadcast_never_replays_a_partially_delivered_message() {
    let _serial = SERIAL.lock().unwrap();
    let (_, log, mut worker) = output_fixture("Good\nFail\nLater\n");
    let fault = log.with_extension("partial-broadcast");
    write_ports(&fault, "blocked");
    worker.args.push(fault.clone().into_os_string());
    let mut output = default_output(worker).with_port("*").unwrap();
    let report = output
        .send(middy::ControlChange::new(7, 85).unwrap())
        .unwrap();
    assert_eq!(report.sent_events, 0);
    assert_eq!((report.buffered_events, report.uncertain_events), (0, 1));
    assert_eq!(sent_to(&log, "Good"), ["b:b00755"]);
    assert!(sent_to(&log, "Fail").is_empty() && sent_to(&log, "Later").is_empty());

    write_ports(&fault, "ready");
    wait_for_output(
        || output.recovery().reconnections == 1,
        "broadcast did not restore its failed destination",
    );
    let recovery = output.recovery();
    assert_eq!(
        (recovery.pending, recovery.replayed, recovery.uncertain),
        (0, 0, 1)
    );
    let report = output
        .send(middy::ControlChange::new(7, 86).unwrap())
        .unwrap();
    assert_eq!(report.sent_events, 1);
    output.close().unwrap();
    assert_eq!(sent_to(&log, "Good"), ["b:b00755", "b:b00756"]);
    assert_eq!(sent_to(&log, "Fail"), ["b:b00756"]);
    assert_eq!(sent_to(&log, "Later"), ["b:b00756"]);
}

#[test]
fn followed_output_reopens_a_crashed_or_timed_out_destination() {
    let _serial = SERIAL.lock().unwrap();
    for action in ["crash-once", "hang-once"] {
        let (_, log, mut worker) = output_fixture("Good\nFail\nLater\n");
        let fault = log.with_extension(action);
        std::fs::write(&fault, "ready").unwrap();
        worker.args.push(fault.clone().into_os_string());
        let mut output = Output::new()
            .with_subprocess(true)
            .unwrap()
            .with_subprocess_options(worker)
            .unwrap()
            .with_port("*")
            .unwrap();
        let clock = middy::TimingClock::new().unwrap();
        output.send(clock.clone()).unwrap();

        std::fs::write(&fault, action).unwrap();
        let middy::events::PlaybackCause::Send(midi::Error::BroadcastSend(progress)) =
            output.send(clock.clone()).unwrap_err().cause
        else {
            panic!("broadcast progress expected");
        };
        assert_eq!(progress.failed_port.name, "Fail");
        assert_eq!(progress.completed_ports[0].name, "Good");
        if action == "crash-once" {
            assert!(matches!(
                *progress.cause,
                midi::Error::Send(transport::Error::Worker(_))
            ));
        } else {
            assert!(matches!(
                *progress.cause,
                midi::Error::Send(transport::Error::Timeout(_))
            ));
        }
        assert!(!output.closed());
        assert!(output.worker_failure().is_none());
        std::thread::sleep(Duration::from_millis(120));

        assert_eq!(output.send(clock).unwrap().sent_events, 1);
        output.close().unwrap();
        assert_eq!(sent_to(&log, "Good"), ["b:f8", "b:f8", "b:f8"]);
        assert_eq!(sent_to(&log, "Fail"), ["b:f8", "b:f8"]);
        assert_eq!(sent_to(&log, "Later"), ["b:f8", "b:f8"]);
    }
}

#[test]
fn selected_output_survives_no_matches_and_failed_attachment() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, log, worker) = output_fixture("Other\n");
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_port(["Synth *", "OpenFail"])
        .unwrap();
    let clock = middy::TimingClock::new().unwrap();
    let middy::events::PlaybackCause::Send(error) = output.send(clock.clone()).unwrap_err().cause
    else {
        panic!("no matches should fail the send")
    };
    assert!(matches!(
        error,
        midi::Error::Connect(transport::Error::Invalid(_))
    ));
    assert_eq!(error.routing_unavailable(), Some(true));

    change_outputs(&topology, &log, "OpenFail\n");
    let middy::events::PlaybackCause::Send(error) = output.send(clock.clone()).unwrap_err().cause
    else {
        panic!("attachment should fail the send")
    };
    assert_eq!(error.routing_unavailable(), Some(true));

    change_outputs(&topology, &log, "Synth A\nOpenFail\n");
    let partial = output.send(clock.clone()).unwrap_err();
    let middy::events::PlaybackCause::Send(error) = partial.cause else {
        panic!("expected an attachment error")
    };
    assert_eq!(error.routing_unavailable(), Some(false));
    let midi::Error::BroadcastSend(progress) = error else {
        panic!("expected an attachment error with broadcast progress");
    };
    assert_eq!(progress.failed_port.name, "OpenFail");
    assert_eq!(progress.completed_ports[0].name, "Synth A");

    change_outputs(&topology, &log, "Synth A\nSynth B\n");
    assert_eq!(output.send(clock).unwrap().sent_events, 1);
    output.close().unwrap();
    assert_eq!(sent_to(&log, "Synth A"), ["b:f8", "b:f8"]);
    assert_eq!(sent_to(&log, "Synth B"), ["b:f8"]);
}

#[test]
fn cancelled_mpe_cleans_only_the_pinned_destinations() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, log, worker) = output_fixture("Synth A\n");
    let cancel = middy::Cancellation::default();
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_port("Synth *")
        .unwrap();
    let playback = middy::PlaybackOptions {
        cancel: cancel.clone(),
        ..Default::default()
    };
    let note = middy::TimedNote::new(Duration::from_secs(10), 60)
        .unwrap()
        .bend(Duration::from_secs(5), 2.0)
        .unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !sent_to(&log, "Synth A")
                .iter()
                .any(|value| value == "b:913c5a")
            {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            change_outputs(&topology, &log, "Synth A\nSynth New\n");
            cancel.cancel();
        });
        assert!(output.send_with(note, &playback).unwrap().cancelled);
    });
    let packets = sent_to(&log, "Synth A");
    assert!(packets.iter().any(|value| value == "b:813c00"));
    assert!(packets.iter().any(|value| value == "b:b00600"));
    assert!(sent_to(&log, "Synth New").is_empty());
    output.send(middy::TimingClock::new().unwrap()).unwrap();
    output.close().unwrap();
    assert_eq!(sent_to(&log, "Synth New"), ["b:f8"]);
}

#[test]
fn completed_mpe_reconciles_destinations_for_the_next_event_in_the_same_send() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, log, worker) = output_fixture("Synth A\n");
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_port("Synth *")
        .unwrap();
    let note = middy::TimedNote::new(Duration::from_millis(2), 60)
        .unwrap()
        .bend(Duration::from_millis(1), 2.0)
        .unwrap();
    let clock = std::iter::once_with(|| {
        change_outputs(&topology, &log, "Synth A\nSynth New\n");
        middy::TimingClock::new().unwrap()
    });
    output.send((note, clock)).unwrap();
    assert_eq!(sent_to(&log, "Synth New"), ["b:f8"]);
    assert_eq!(sent_to(&log, "Synth A").last().unwrap(), "b:f8");
}

#[test]
fn failed_mpe_setup_preserves_send_and_cleanup_progress() {
    let _serial = SERIAL.lock().unwrap();
    let (_, log, mut worker) = output_fixture("Good\nFail\nLater\n");
    worker.args[3] = "1".into();
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_port("*")
        .unwrap();
    let note = middy::TimedNote::new(Duration::from_millis(20), 60)
        .unwrap()
        .bend(Duration::ZERO, 2.0)
        .unwrap();
    let failure = output.send(note).unwrap_err();
    let middy::events::PlaybackCause::Cleanup {
        trigger: Some(trigger),
        ..
    } = failure.cause
    else {
        panic!("expected both the setup failure and the cleanup failure");
    };
    assert!(matches!(*trigger, middy::events::PlaybackCause::Send(_)));
    assert_eq!(failure.report.sent_events, 0);
    assert!(sent_to(&log, "Good")
        .iter()
        .any(|value| value == "b:b00600"));
    assert!(sent_to(&log, "Later").is_empty());
    assert!(!output.closed());
    assert!(output.worker_failure().is_none());
    output.close().unwrap();
}
#[test]
fn a_second_indistinguishable_endpoint_stops_following_before_broadcast() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, log, worker) = output_fixture("Synth\nOther\n");
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker.clone())
        .unwrap()
        .with_port("Synth")
        .unwrap();
    output.send(middy::TimingClock::new().unwrap()).unwrap();
    change_outputs(&topology, &log, "Other\nSynth\nSynth\n");
    let error = output.send(middy::TimingClock::new().unwrap()).unwrap_err();
    assert!(error.to_string().contains("ambiguous MIDI port"));
    assert_eq!(sent_to(&log, "Synth"), ["b:f8"]);
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap();
    assert!(input
        .receive(Some(Duration::ZERO), None)
        .unwrap_err()
        .to_string()
        .contains("ambiguous MIDI port"));
}

#[test]
fn input_close_waits_for_serial_callbacks_from_two_sources() {
    use std::sync::mpsc;
    let _serial = SERIAL.lock().unwrap();
    let path = fixture().with_extension("callback-ports");
    write_ports(&path, "Keys\nPad\n");
    let mut worker = options("hotplug");
    worker.args.push(path.into_os_string());
    let (delivered, observed) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut first = true;
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_callback(move |item| {
            if let middy::events::InputItem::Message(message) = item {
                use middy::messages::Message;
                delivered
                    .send(message.port().unwrap().name.clone())
                    .unwrap();
                if first {
                    first = false;
                    gate.recv_timeout(Duration::from_secs(3)).unwrap();
                }
            }
        })
        .unwrap()
        .open()
        .unwrap();
    let first = observed.recv_timeout(Duration::from_secs(2)).unwrap();
    let (closed, done) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(move || closed.send(input.close()).unwrap());
        assert!(matches!(
            done.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(observed.try_recv().is_err());
        release.send(()).unwrap();
        done.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
    });
    let second = observed.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_ne!(first, second);
}

#[test]
fn following_callback_delivers_every_message_in_an_admitted_packet() {
    use std::sync::mpsc;
    let _serial = SERIAL.lock().unwrap();
    let (send, receive) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut gate = Some(gate);
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(options("combined"))
        .unwrap()
        .with_receive_limits(8, 1, 8192, 1024)
        .unwrap()
        .with_callback(move |item| {
            if let middy::events::InputItem::Message(message) = item {
                send.send(message).unwrap();
                if let Some(gate) = gate.take() {
                    gate.recv_timeout(Duration::from_secs(3)).unwrap();
                }
            }
        })
        .unwrap()
        .open()
        .unwrap();
    receive.recv_timeout(Duration::from_secs(3)).unwrap();
    release.send(()).unwrap();
    receive.recv_timeout(Duration::from_secs(3)).unwrap();
    receive.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(input.failure().is_none());
    input.close().unwrap();
}

#[test]
fn following_recording_preserves_events_after_receive_overflow() {
    use middy::{archive::Record, RecordingOptions};
    let _serial = SERIAL.lock().unwrap();
    let path = fixture().with_extension("recording-overflow-ports");
    write_ports(&path, "");
    let mut worker = options("hotplug");
    worker.args.push(path.clone().into_os_string());
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_receive_limits(8, 1, 8192, 1024)
        .unwrap();
    let recorder = input
        .start_recording(None, &RecordingOptions::default())
        .unwrap();
    write_ports(&path, "Keys\nPad\n");
    let deadline = Instant::now() + Duration::from_secs(3);
    while input.failure().is_none() {
        assert!(Instant::now() < deadline, "receive queue did not overflow");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        input
            .stop_recording(Duration::from_secs(1))
            .unwrap()
            .complete
    );
    assert_eq!(
        recorder
            .records()
            .unwrap()
            .into_iter()
            .filter(|item| matches!(item, Record::Event(_)))
            .count(),
        2
    );
    assert!(input.receive(Some(Duration::ZERO), None).unwrap().is_some());
    assert!(input.receive(Some(Duration::ZERO), None).is_err());
}

#[test]
fn single_port_receive_reports_native_loss_during_silence() {
    let _serial = SERIAL.lock().unwrap();
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(options("native_drop_idle"))
        .unwrap();
    let ports = input.ports().unwrap();
    let mut input = input.connect(&ports[0]).unwrap();
    let item = input.receive(Some(Duration::from_secs(2)), None).unwrap();
    assert!(matches!(item, Some(middy::events::InputItem::Diagnostic(d)) if d.lost == 7));
    assert!(input.receive(Some(Duration::ZERO), None).unwrap().is_none());
}

#[test]
fn default_output_stays_single_and_each_selected_ump_output_releases_its_notes() {
    let _serial = SERIAL.lock().unwrap();
    let (_, log, worker) = output_fixture("Synth\nSynth\nOther\n");
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap();
    output.send(middy::TimingClock::new().unwrap()).unwrap();
    output.close().unwrap();
    assert_eq!(sent_to(&log, "Synth"), ["b:f8"]);
    let (_, log, worker) = output_fixture("Synth A\nSynth B\nOther\n");
    let mut output = Output::new()
        .with_transport(transport::OutputOptions {
            encoding: transport::Encoding::Ump,
            backend: None,
        })
        .unwrap()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_port(["Synth", "Synth*"])
        .unwrap();
    output
        .send(transport::Packet::Ump(vec![0x20903c64]))
        .unwrap();
    output.close().unwrap();
    assert_eq!(sent_to(&log, "Synth A"), ["u:20903c64", "u:20803c00"]);
    assert_eq!(sent_to(&log, "Synth B"), ["u:20903c64", "u:20803c00"]);
    assert!(sent_to(&log, "Other").is_empty());
}

#[test]
fn default_output_releases_holds_before_replaying_to_a_returned_device() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, log, worker) = output_fixture("41:Synth\n99:Other\n");
    let mut output = default_output(worker)
        .with_reconnect_window(Duration::from_secs(2))
        .unwrap();
    let first = output.send(NoteOn::new(60).unwrap()).unwrap();
    assert_eq!((first.sent_events, first.buffered_events), (1, 0));
    write_ports(&topology, "99:Other\n");
    wait_for_output(
        || output.recovery().disconnections == 1,
        "output did not disconnect",
    );

    let attack = output.send(NoteOn::new(61).unwrap()).unwrap();
    let release = output.send(middy::NoteOff::new(61).unwrap()).unwrap();
    for report in [attack, release] {
        assert_eq!(report.sent_events, 0);
        assert_eq!(report.buffered_events, 1);
        assert_eq!((report.dropped_events, report.uncertain_events), (0, 0));
    }
    assert_eq!(output.recovery().pending, 2);
    write_ports(&topology, "99:Other\n42:Synth\n");
    wait_for_output(
        || sent_to(&log, "Synth").len() >= 4,
        "idle output did not replay",
    );
    wait_for_output(
        || output.recovery().replayed == 2,
        "replay was not confirmed",
    );
    let recovery = output.recovery();
    assert_eq!((recovery.buffered, recovery.pending), (2, 0));
    assert_eq!(
        (
            recovery.disconnections,
            recovery.reconnections,
            recovery.recovery_sent
        ),
        (1, 1, 1)
    );
    assert_eq!((recovery.dropped, recovery.uncertain), (0, 0));
    output.close().unwrap();
    assert_eq!(
        sent_to(&log, "Synth"),
        ["b:903c5a", "b:803c00", "b:903d5a", "b:803d00"]
    );
    assert!(sent_to(&log, "Other").is_empty());
}

#[test]
fn routed_recovery_releases_only_surviving_output_generations() {
    use middy::drivers::Sender;
    use middy::routing::{Delivery, Dispatch, RouteGenerations};

    let _serial = SERIAL.lock().unwrap();
    let (topology, log, worker) = output_fixture("41:Synth A\n51:Synth B\n");
    let mut output = default_output(worker).with_port("Synth *").unwrap();
    let delivery = |message| Delivery {
        id: 0,
        route: "keys".into(),
        destination: "synths".into(),
        message,
        wire_bytes: 3,
    };
    let attack = delivery(NoteOn::new(60).unwrap().into());
    let pedal = delivery(middy::ControlChange::new(64, 127).unwrap().into());
    let note_off = delivery(middy::NoteOff::new(60).unwrap().into());
    let pedal_off = delivery(middy::ControlChange::new(64, 0).unwrap().into());
    let old = RouteGenerations::default();
    assert!(output
        .send_routed_stamped(&[attack.clone(), pedal], Dispatch::Routed(&old))
        .unwrap());
    let old = old.current();
    assert_ne!(old, 0);

    write_ports(&topology, "51:Synth B\n");
    wait_for_output(
        || {
            std::fs::read_to_string(&log)
                .unwrap()
                .lines()
                .any(|line| line.starts_with("Synth A\t") && line.ends_with("\tclose"))
        },
        "departing connection did not retire",
    );
    assert!(output
        .send_routed_stamped(&[pedal_off], Dispatch::Release(old))
        .unwrap());

    write_ports(&topology, "42:Synth A\n51:Synth B\n");
    wait_for_output(
        || output.recovery().recovery_sent == 2,
        "returning connection did not release its old note and pedal",
    );
    // Both instruments now hold the same note, but the reconnected one only
    // holds the new attack. The old source's release must go to B alone.
    let new = RouteGenerations::default();
    assert!(output
        .send_routed_stamped(&[attack], Dispatch::Routed(&new))
        .unwrap());
    assert!(output
        .send_routed_stamped(std::slice::from_ref(&note_off), Dispatch::Release(old))
        .unwrap());
    assert_eq!(
        sent_to(&log, "Synth A"),
        ["b:903c5a", "b:b0407f", "b:803c00", "b:b04000", "b:903c5a"]
    );
    assert!(output
        .send_routed_stamped(&[note_off], Dispatch::Release(new.current()))
        .unwrap());
    output.close().unwrap();
    assert_eq!(
        sent_to(&log, "Synth B"),
        ["b:903c5a", "b:b0407f", "b:b04000", "b:903c5a", "b:803c00", "b:803c00"]
    );
    assert_eq!(
        sent_to(&log, "Synth A"),
        ["b:903c5a", "b:b0407f", "b:803c00", "b:b04000", "b:903c5a", "b:803c00"]
    );
}

#[test]
fn default_output_keeps_cleanup_after_the_replay_window() {
    let _serial = SERIAL.lock().unwrap();
    for window in [Duration::ZERO, Duration::from_millis(250)] {
        let (topology, log, worker) = output_fixture("41:Synth\n99:Other\n");
        let mut output = default_output(worker)
            .with_reconnect_window(window)
            .unwrap();
        output
            .send((
                NoteOn::new(60).unwrap(),
                middy::ControlChange::new(64, 127).unwrap(),
            ))
            .unwrap();
        write_ports(&topology, "99:Other\n");
        wait_for_output(
            || output.recovery().disconnections == 1,
            "output did not disconnect",
        );
        let report = output.send(NoteOn::new(61).unwrap()).unwrap();
        assert_eq!(report.sent_events, 0);
        assert_eq!(report.dropped_events, u64::from(window.is_zero()));
        assert_eq!(report.buffered_events, u64::from(!window.is_zero()));
        wait_for_output(
            || output.recovery().dropped == 1,
            "pending event did not expire",
        );
        assert_eq!(output.recovery().pending, 0);

        change_outputs(&topology, &log, "99:Other\n42:Synth\n43:Synth\n");
        assert_eq!(output.recovery().reconnections, 0);
        assert_eq!(sent_to(&log, "Synth").len(), 2);
        write_ports(&topology, "99:Other\n42:Synth\n");
        wait_for_output(
            || output.recovery().recovery_sent == 2,
            "confirmed holds were not released",
        );
        let recovery = output.recovery();
        assert_eq!((recovery.reconnections, recovery.replayed), (1, 0));
        output.close().unwrap();
        assert_eq!(
            sent_to(&log, "Synth"),
            ["b:903c5a", "b:b0407f", "b:803c00", "b:b04000"]
        );
        assert!(sent_to(&log, "Other").is_empty());
    }
}

#[test]
fn waiting_default_output_buffers_only_single_immediate_channel_messages() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, log, worker) = output_fixture("");
    let mut output = default_output(worker)
        .with_reconnect_window(Duration::from_secs(2))
        .unwrap()
        .open()
        .unwrap();
    let workflow_message = NoteOn::new(60).unwrap().into();
    assert!(middy::drivers::Sender::send(&mut output, workflow_message).is_err());
    assert_eq!(output.recovery().buffered, 0);
    for failure in [
        output.send(middy::TimingClock::new().unwrap()).unwrap_err(),
        output
            .send(middy::SysEx::new(vec![125]).unwrap())
            .unwrap_err(),
        output
            .send(transport::Packet::Bytes(vec![0x90, 62]))
            .unwrap_err(),
        output
            .send(middy::TimedNote::new(Duration::from_millis(1), 62).unwrap())
            .unwrap_err(),
        output
            .send(middy::ControlChange::new_with(1, 10000, 14).unwrap())
            .unwrap_err(),
        output
            .send((NoteOn::new(62).unwrap(), middy::NoteOff::new(62).unwrap()))
            .unwrap_err(),
    ] {
        assert_eq!(failure.report.sent_events, 0);
        assert_eq!(
            (
                failure.report.buffered_events,
                failure.report.uncertain_events
            ),
            (0, 0)
        );
    }
    assert_eq!(output.recovery().pending, 0);
    let report = output
        .send(middy::ControlChange::new(7, 85).unwrap())
        .unwrap();
    assert_eq!((report.sent_events, report.buffered_events), (0, 1));
    write_ports(&topology, "42:Synth\n99:Other\n");
    wait_for_output(
        || output.recovery().replayed == 1,
        "waiting output did not replay",
    );
    output.close().unwrap();
    assert_eq!(sent_to(&log, "Synth"), ["b:b00755"]);
    assert!(sent_to(&log, "Other").is_empty());
}

#[test]
fn default_output_does_not_repeat_a_send_after_worker_loses_its_reply() {
    let _serial = SERIAL.lock().unwrap();
    let (_, log, mut worker) = output_fixture("41:Fail\n99:Other\n");
    let fault = log.with_extension("accept-crash");
    write_ports(&fault, "ready");
    worker.args.push(fault.clone().into_os_string());
    let mut output = default_output(worker)
        .with_reconnect_window(Duration::from_secs(2))
        .unwrap();
    output.send(NoteOn::new(60).unwrap()).unwrap();
    write_ports(&fault, "accept-crash-once");
    let report = output
        .send(middy::ControlChange::new(7, 85).unwrap())
        .unwrap();
    assert_eq!(
        (
            report.sent_events,
            report.buffered_events,
            report.dropped_events,
            report.uncertain_events
        ),
        (0, 0, 0, 1)
    );
    wait_for_output(
        || output.recovery().reconnections == 1,
        "worker was not replaced",
    );
    let recovery = output.recovery();
    assert_eq!(
        (recovery.pending, recovery.replayed, recovery.uncertain),
        (0, 0, 1)
    );
    output.close().unwrap();
    assert_eq!(sent_to(&log, "Fail"), ["b:903c5a", "b:b00755", "b:803c00"]);
    assert!(sent_to(&log, "Other").is_empty());
}

#[test]
fn routing_to_default_output_selects_one_destination_and_owns_replay() {
    let _serial = SERIAL.lock().unwrap();
    let (topology, log, worker) = output_fixture("41:Synth\n99:Other\n");
    let mut output = default_output(worker);
    let mut source = middy::testing::Input::new("keys").unwrap();
    let clock =
        middy::events::Clock::new("test".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
    let options = || middy::routing::ForwardOptions {
        duration: Some(Duration::from_millis(100)),
        reconnect_window: Some(Duration::ZERO),
        ..Default::default()
    };
    source
        .inject(
            transport::Packet::Bytes(vec![0xb0, 7, 85]),
            clock.clone(),
            None,
        )
        .unwrap();
    assert_eq!(
        source.forward_to(&mut output, options()).unwrap().confirmed,
        1
    );
    write_ports(&topology, "99:Other\n");
    wait_for_output(
        || output.recovery().disconnections == 1,
        "output did not disconnect",
    );
    source
        .inject(
            transport::Packet::Bytes(vec![0xb0, 7, 86]),
            clock.clone(),
            None,
        )
        .unwrap();
    let report = source.forward_to(&mut output, options()).unwrap();
    assert_eq!((report.dropped, report.confirmed), (1, 0));
    assert_eq!(
        (output.recovery().pending, output.recovery().buffered),
        (0, 0)
    );
    write_ports(&topology, "99:Other\n42:Synth\n");
    wait_for_output(
        || output.recovery().reconnections == 1,
        "output did not reconnect",
    );
    source
        .inject(transport::Packet::Bytes(vec![0xb0, 7, 87]), clock, None)
        .unwrap();
    assert_eq!(
        source.forward_to(&mut output, options()).unwrap().confirmed,
        1
    );
    output.close().unwrap();
    assert_eq!(sent_to(&log, "Synth"), ["b:b00755", "b:b00757"]);
    assert!(sent_to(&log, "Other").is_empty());
}

#[test]
fn fixed_output_does_not_replace_a_dead_worker() {
    let _serial = SERIAL.lock().unwrap();
    for virtual_port in [false, true] {
        let (_, log, mut worker) = output_fixture("41:Fail\n99:Other\n");
        let fault = log.with_extension("accept-fixed-crash");
        write_ports(&fault, "ready");
        worker.args.push(fault.clone().into_os_string());
        let mut output = default_output(worker);
        let mut output = if virtual_port {
            output.create_virtual("Fail").unwrap()
        } else {
            let ports = output.ports().unwrap();
            output.connect(&ports[0]).unwrap()
        };
        write_ports(&fault, "accept-crash-once");
        let failure = output
            .send(middy::ControlChange::new(7, 85).unwrap())
            .unwrap_err();
        assert!(matches!(
            failure.cause,
            middy::events::PlaybackCause::Send(midi::Error::Send(transport::Error::Worker(_)))
        ));
        assert!(output.closed());
        assert_eq!(
            (output.recovery().buffered, output.recovery().replayed),
            (0, 0)
        );
        let failure = output
            .send(middy::ControlChange::new(7, 86).unwrap())
            .unwrap_err();
        assert_eq!(
            (failure.report.sent_events, failure.report.buffered_events),
            (0, 0)
        );
        assert_eq!(sent_to(&log, "Fail"), ["b:b00755"]);
        assert!(sent_to(&log, "Other").is_empty());
    }
}

#[test]
fn selected_inputs_follow_the_union_of_patterns_without_duplicate_connections() {
    use middy::{events::InputItem, messages::Message};
    let _serial = SERIAL.lock().unwrap();
    let path = fixture().with_extension("selected-ports");
    let names = "Ignored\nKeyboard A\nKeyboard B\nPad1\nPad2\nkeyboard C\n";
    std::fs::write(&path, names).unwrap();
    let mut worker = options("hotplug");
    worker.args.push(path.clone().into_os_string());
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_port(["Keyboard *", "* A", "Pad1", "Future*"])
        .unwrap();
    let mut selected = std::collections::BTreeSet::new();
    for _ in 0..3 {
        let Some(InputItem::Message(message)) =
            input.receive(Some(Duration::from_secs(3)), None).unwrap()
        else {
            panic!("message expected")
        };
        selected.insert(message.port().unwrap().name.clone());
    }
    assert_eq!(
        selected,
        [
            "Keyboard A".to_owned(),
            "Keyboard B".to_owned(),
            "Pad1".to_owned()
        ]
        .into()
    );
    assert!(input
        .receive(Some(Duration::from_millis(200)), None)
        .unwrap()
        .is_none());
    write_ports(&path, &format!("{names}Unselected new device\nFuture1\n"));
    let Some(InputItem::Message(message)) =
        input.receive(Some(Duration::from_secs(3)), None).unwrap()
    else {
        panic!("new matching input expected")
    };
    assert_eq!(message.port().unwrap().name, "Future1");
    assert!(input
        .receive(Some(Duration::from_millis(200)), None)
        .unwrap()
        .is_none());
    input.close().unwrap();
}

#[test]
fn excluded_channels_do_not_consume_following_input_queue_capacity() {
    let _serial = SERIAL.lock().unwrap();
    let path = fixture().with_extension("filtered-ports");
    write_ports(&path, "Keys\nPads\nBass\n");
    let mut worker = options("hotplug");
    worker.args.push(path.into_os_string());
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap()
        .with_channel(2)
        .unwrap()
        .with_receive_limits(8, 1, 128, 1024)
        .unwrap()
        .open()
        .unwrap();
    assert!(input
        .receive(Some(Duration::from_millis(100)), None)
        .unwrap()
        .is_none());
    assert!(input.last_packet_time().is_some());
    input.close().unwrap();
}

#[test]
fn string_and_collection_selectors_follow_all_matches_even_when_initially_absent() {
    use middy::{events::InputItem, messages::Message};
    let _serial = SERIAL.lock().unwrap();
    let path = fixture().with_extension("one-pattern");
    let pattern = "Keyboard *".to_owned();
    let owned_patterns = vec![pattern.clone()];
    let borrowed_patterns = ["Keyboard *"];
    for form in 0..8 {
        std::fs::write(&path, "Pad\n").unwrap();
        let mut worker = options("hotplug");
        worker.args.push(path.clone().into_os_string());
        let input = Input::new()
            .with_subprocess(true)
            .unwrap()
            .with_subprocess_options(worker)
            .unwrap();
        let mut input = match form {
            0 => input.with_port("Keyboard *"),
            1 => input.with_port(["Keyboard *"]),
            2 => input.with_port(pattern.clone()),
            3 => input.with_port(&pattern),
            4 => input.with_port(owned_patterns.clone()),
            5 => input.with_port(&owned_patterns),
            6 => input.with_port(&borrowed_patterns[..]),
            _ => input.with_port(borrowed_patterns.iter()),
        }
        .unwrap();
        assert!(input
            .receive(Some(Duration::from_millis(200)), None)
            .unwrap()
            .is_none());
        write_ports(&path, "Pad\nKeyboard A\nKeyboard B\n");
        let mut names = std::collections::BTreeSet::new();
        for _ in 0..2 {
            let Some(InputItem::Message(message)) =
                input.receive(Some(Duration::from_secs(3)), None).unwrap()
            else {
                panic!("matching input expected")
            };
            names.insert(message.port().unwrap().name.clone());
        }
        assert_eq!(
            names,
            ["Keyboard A".to_owned(), "Keyboard B".to_owned()].into()
        );
        assert!(input
            .receive(Some(Duration::from_millis(200)), None)
            .unwrap()
            .is_none());
        input.close().unwrap();
    }
}

#[test]
fn an_empty_input_selection_never_falls_back_to_all_ports() {
    let _serial = SERIAL.lock().unwrap();
    let mut input = Input::new()
        .raw()
        .unwrap()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(options("early"))
        .unwrap()
        .with_port(std::iter::empty::<String>())
        .unwrap();
    assert!(input
        .receive(Some(Duration::from_millis(200)), None)
        .unwrap()
        .is_none());
    input.close().unwrap();
    assert!(Input::new().with_port(["Keyboard", ""]).is_err());
    assert!(Input::new().with_port("").is_err());
    assert!(Input::new().with_port(String::new()).is_err());
    assert!(Input::new().with_port(&["Keyboard", ""][..]).is_err());
}

#[test]
fn all_port_recording_marks_a_pending_sysex_incomplete() {
    let _serial = SERIAL.lock().unwrap();
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(options("fragment"))
        .unwrap();
    let Some(middy::events::InputItem::Message(message)) =
        input.receive(Some(Duration::from_secs(3)), None).unwrap()
    else {
        panic!("expected interleaved timing clock")
    };
    assert!(matches!(
        *message,
        middy::events::Payload::Message(middy::messages::AnyMessage::TimingClock(_))
    ));
    let recorder = input.start_recording(None, &Default::default()).unwrap();
    assert!(input.last_packet_time().is_some());
    let report = input.stop_recording(Duration::from_secs(1)).unwrap();
    assert!(!report.complete);
    assert!(report.failure.unwrap().contains("unfinished"));
    assert!(recorder.records().is_some());
    input.close().unwrap();
}

#[test]
fn simultaneous_removal_finishes_pending_source_after_first_close_fails() {
    use middy::events::{InputItem as Item, StreamDiagnosticKind as DiagnosticKind};
    use transport::all::AllItem;
    let _serial = SERIAL.lock().unwrap();
    let path = fixture().with_extension("retire");
    write_ports(&path, "First\nSecond\n");
    let mut worker = options("retire_fault");
    worker.args.push(path.clone().into_os_string());
    let client = transport::Input::new_subprocess(Default::default(), worker.clone()).unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let follower = client
        .connect_all(
            "inputs".into(),
            1024,
            false,
            Some(worker),
            None,
            move |item| send.send(item).unwrap(),
        )
        .unwrap();
    let next = || receive.recv_timeout(Duration::from_secs(3)).unwrap();
    for _ in 0..2 {
        assert!(matches!(next(), AllItem::Decoded(Item::Message(_))));
    }
    write_ports(&path, "");
    let diagnostics = follower.diagnostics();
    let mut disconnects = 0;
    let mut truncated = false;
    while disconnects < 2 {
        if let AllItem::Decoded(Item::Diagnostic(d)) = next() {
            disconnects += usize::from(d.kind == DiagnosticKind::ClockChange);
            truncated |= d.kind == DiagnosticKind::Truncated;
        }
    }
    assert!(truncated);
    assert!(follower
        .close()
        .err()
        .unwrap()
        .to_string()
        .contains("first disposal failed"));
    assert_eq!(diagnostics.dropped_packets(), 7);
}

#[test]
fn default_input_follows_hotplug_and_preserves_port_descriptions_in_recordings() {
    use middy::{archive, events::InputItem, messages::Message};
    let _serial = SERIAL.lock().unwrap();
    let path = fixture().with_extension("ports");
    std::fs::write(&path, "").unwrap();
    let mut worker = options("hotplug");
    worker.args.push(path.clone().into_os_string());
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(worker)
        .unwrap();
    assert!(input.receive(Some(Duration::ZERO), None).unwrap().is_none());
    let recorder = input.start_recording(None, &Default::default()).unwrap();
    write_ports(&path, "Keyboard\nKeyboard B\n");
    let mut ports = Vec::new();
    for _ in 0..2 {
        let InputItem::Message(message) = input
            .receive(Some(Duration::from_secs(3)), None)
            .unwrap()
            .unwrap()
        else {
            panic!("message expected")
        };
        let port = message.port().unwrap().clone();
        assert!(matches!(port.name.as_str(), "Keyboard" | "Keyboard B"));
        ports.push(port);
    }
    assert_ne!(ports[0].identity, ports[1].identity);
    assert!(input.last_packet_time().is_some());
    write_ports(&path, "");
    for _ in 0..2 {
        assert!(matches!(
            input.receive(Some(Duration::from_secs(3)), None).unwrap(),
            Some(InputItem::Diagnostic(_))
        ));
    }
    write_ports(&path, "Keyboard\n");
    let Some(InputItem::Message(message)) =
        input.receive(Some(Duration::from_secs(3)), None).unwrap()
    else {
        panic!("reconnected input expected")
    };
    assert!(!ports.contains(message.port().unwrap()));
    ports.push(message.port().unwrap().clone());
    input.close().unwrap();
    assert!(input.last_packet_time().is_some());
    let records = recorder.records().unwrap();
    let mut bytes = Vec::new();
    let mut writer = archive::Writer::new(&mut bytes, 1_048_576).unwrap();
    for record in records {
        writer.write(&record).unwrap();
    }
    writer.finish(true, "").unwrap();
    drop(writer);
    let saved: Vec<_> = archive::Reader::new(std::io::Cursor::new(bytes), 1_048_576, true)
        .unwrap()
        .filter_map(|r| match r.unwrap() {
            archive::Record::Event(m) => m.port().cloned(),
            _ => None,
        })
        .collect();
    assert_eq!(saved, ports);
}
#[test]
fn high_level_input_and_output_use_the_shared_worker_without_python() {
    let _serial = SERIAL.lock().unwrap();
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(options("healthy"))
        .unwrap();
    assert_eq!(output.send(Vec::<NoteOn>::new()).unwrap().sent_events, 0);
    let ports = output.ports().unwrap();
    assert_eq!(ports[0].name(), "output port");
    let mut output = output.connect(&ports[0]).unwrap();
    output.send(NoteOn::new(60).unwrap()).unwrap();
    output.close().unwrap();
    assert!(output.closed());
    let mut input = Input::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(options("early"))
        .unwrap();
    let ports = input.ports().unwrap();
    let mut input = input.connect(&ports[0]).unwrap();
    let message = input.receive(Some(Duration::from_secs(1)), None).unwrap();
    assert!(message.is_some());
    input.close().unwrap();
    assert!(input.closed());
}
#[test]
fn implicit_open_retains_the_terminal_worker_failure() {
    let _serial = SERIAL.lock().unwrap();
    let mut output = Output::new()
        .with_recover(false)
        .unwrap()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(options("failed_open"))
        .unwrap();
    let message = middy::TimingClock::new().unwrap();
    let failure = output.send(message.clone()).unwrap_err();
    assert_eq!(failure.report.sent_events, 0);
    assert!(matches!(
        failure.cause,
        middy::events::PlaybackCause::Send(midi::Error::Connect(transport::Error::Native(_)))
    ));
    assert!(output.closed());
    assert!(matches!(
        output.worker_failure().as_deref(),
        Some(midi::Error::Transport(transport::Error::Native(reason)))
            if reason == "device vanished during connect"
    ));
    let next = output.send(message).unwrap_err();
    assert!(matches!(
        next.cause,
        middy::events::PlaybackCause::Send(midi::Error::Closed)
    ));
    output.close().unwrap();
    assert_eq!(
        output.worker_failure().unwrap().to_string(),
        "device vanished during connect"
    );
}

#[test]
fn initialization_send_close_and_child_crash_have_bounded_failure() {
    let _serial = SERIAL.lock().unwrap();
    let start = Instant::now();
    let mut output = Output::new()
        .with_subprocess(true)
        .unwrap()
        .with_subprocess_options(options("hang_init"))
        .unwrap();
    assert!(matches!(
        output.ports(),
        Err(midi::Error::Init(transport::Error::Timeout(_)))
    ));
    assert!(start.elapsed() < Duration::from_secs(4));
    for mode in ["hang_send", "crash_send", "native_error", "hang_close"] {
        let client = transport::Output::new_subprocess(Default::default(), options(mode)).unwrap();
        let ports = client.ports().unwrap();
        let connection = client.connect(&ports[0]).unwrap();
        let start = Instant::now();
        if mode == "hang_close" {
            assert!(matches!(
                connection.close(),
                Err(transport::Error::Timeout(_))
            ));
        } else {
            let error = connection
                .send(&transport::Packet::Bytes(vec![0xf8]))
                .unwrap_err();
            assert!(matches!(
                error,
                transport::Error::Timeout(_)
                    | transport::Error::Worker(_)
                    | transport::Error::Native(_)
            ));
            assert!(connection.worker_failure().is_some());
        }
        assert!(start.elapsed() < Duration::from_secs(4));
    }
}
#[test]
fn failures_reap_workers_without_retaining_process_capacity() {
    let _serial = SERIAL.lock().unwrap();
    let mut failures = Vec::new();
    for _ in 0..40 {
        let client =
            transport::Output::new_subprocess(Default::default(), options("crash_send")).unwrap();
        let ports = client.ports().unwrap();
        let connection = client.connect(&ports[0]).unwrap();
        assert!(connection
            .send(&transport::Packet::Bytes(vec![0xf8]))
            .is_err());
        failures.push(connection);
    }
}
#[test]
fn worker_limit_and_spawn_failure_keep_distinct_resource_and_worker_categories() {
    let _serial = SERIAL.lock().unwrap();
    for _ in 0..35 {
        let mut missing = options("healthy");
        missing.program = fixture().with_extension("missing");
        assert!(matches!(
            transport::Output::new_subprocess(Default::default(), missing),
            Err(transport::Error::Worker(_))
        ));
    }
    let mut clients = Vec::new();
    for _ in 0..32 {
        clients.push(
            transport::Output::new_subprocess(Default::default(), options("healthy")).unwrap(),
        );
    }
    assert!(matches!(
        transport::Output::new_subprocess(Default::default(), options("healthy")),
        Err(transport::Error::Resource(_))
    ));
    drop(clients);
}

#[path = "../src/transport/subprocess/wire.rs"]
mod wire;
#[test]
fn standalone_worker_can_start_and_exit_without_creating_a_native_client() {
    use std::io::{Read, Write};
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_middy-worker"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(wire::MAGIC).unwrap();
    wire::write(
        &mut input,
        &wire::Value::Tuple(vec![
            wire::Value::String("shutdown".into()),
            wire::Value::List(vec![]),
        ]),
    )
    .unwrap();
    input.flush().unwrap();
    let mut output = child.stdout.take().unwrap();
    let mut magic = [0; 8];
    output.read_exact(&mut magic).unwrap();
    assert_eq!(&magic, wire::MAGIC);
    assert_eq!(
        wire::read(&mut output, 8_388_608).unwrap(),
        wire::Value::Tuple(vec![
            wire::Value::String("shutdown".into()),
            wire::Value::Tuple(vec![wire::Value::Null, wire::Value::Integer(0)])
        ])
    );
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn bounded_forwarding_retains_the_prefix_and_combines_loss_during_silence() {
    let _serial = SERIAL.lock().unwrap();
    let (packets, received) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let client = transport::Input::new_subprocess(
        transport::InputOptions {
            receive_byte_limit: 2,
            ..Default::default()
        },
        options("pressure"),
    )
    .unwrap();
    let ports = client.ports().unwrap();
    let connection = client
        .connect(&ports[0], move |packet| {
            let first = packet.sequence == 0;
            packets.send(packet).unwrap();
            if first {
                wait.recv_timeout(Duration::from_secs(2)).unwrap();
            }
        })
        .unwrap();
    let first = received.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!((first.sequence, first.timestamp_ns), (0, Some(17)));
    assert_eq!(connection.dropped_packets(), 8);
    release.send(()).unwrap();
    let last = received.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!((last.sequence, last.timestamp_ns), (2, None));
    let diagnostics = connection.diagnostics();
    connection.close().unwrap();
    assert_eq!(diagnostics.dropped_packets(), 8);
}
