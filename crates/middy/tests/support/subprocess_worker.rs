//! Device-free peer for the real Rust subprocess client, including controlled faults.
#[path = "../../src/transport/subprocess/wire.rs"]
mod wire;
use std::io::{self, Read, Write};
use wire::Value;
fn tuple(v: Value) -> Vec<Value> {
    match v {
        Value::Tuple(v) | Value::List(v) => v,
        _ => panic!("expected sequence"),
    }
}
fn n(v: &Value) -> i128 {
    match v {
        Value::Integer(v) => *v,
        _ => panic!("expected number"),
    }
}
fn s(v: &Value) -> &str {
    match v {
        Value::String(v) => v,
        _ => panic!("expected string"),
    }
}
fn i(v: impl Into<i128>) -> Value {
    Value::Integer(v.into())
}
fn text(v: impl Into<String>) -> Value {
    Value::String(v.into())
}
fn send(tag: &str, payload: Value) {
    let mut out = io::stdout().lock();
    wire::write(&mut out, &Value::Tuple(vec![text(tag), payload])).unwrap();
    out.flush().unwrap();
}
fn ok(tag: &str, value: Value, dropped: u64) {
    send(tag, Value::Tuple(vec![value, i(dropped)]));
}
fn error(kind: &str, message: &str, fatal: bool, dropped: u64) {
    send(
        "error",
        Value::Tuple(vec![
            Value::Tuple(vec![text(kind), text(message)]),
            Value::Bool(fatal),
            i(dropped),
        ]),
    );
}
fn hang() -> ! {
    loop {
        std::thread::park();
    }
}
fn recovery_fault() {
    let path = std::env::args()
        .nth(3)
        .or_else(|| std::env::var("MIDDY_TEST_WORKER_FAULT").ok())
        .unwrap();
    let action = std::fs::read_to_string(&path).unwrap();
    let action = if let Some(action) = action.strip_suffix("-once") {
        std::fs::write(path, "").unwrap();
        action
    } else {
        &action
    };
    match action {
        "crash" => std::process::exit(19),
        "hang" => hang(),
        _ => (),
    }
}
fn watch_dormant_output() {
    let Ok(path) = std::env::var("MIDDY_TEST_DORMANT_OUTPUT_FAULT") else {
        return;
    };
    if std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .is_err()
    {
        return;
    }
    std::thread::spawn(move || {
        while std::fs::read_to_string(&path).ok().as_deref() != Some("crash") {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::process::exit(19);
    });
}
fn output_log(port: &str, index: i128, value: &str) {
    let path = std::env::args()
        .nth(3)
        .or_else(|| std::env::var("MIDDY_TEST_OUTPUT_LOG").ok())
        .unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(format!("{port}\t{index}\t{value}\n").as_bytes())
        .unwrap();
}
fn scan_log(input: bool, names: &str) {
    let Some(path) = std::env::args()
        .nth(5)
        .or_else(|| std::env::var("MIDDY_TEST_SCAN_LOG").ok())
    else {
        return;
    };
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(
        format!(
            "{}\t{}\t{}\n",
            std::process::id(),
            input,
            names.replace('\n', "|")
        )
        .as_bytes(),
    )
    .unwrap();
}
fn port_entry(line: &str) -> (&str, u64) {
    line.split_once(':')
        .and_then(|(id, name)| id.parse().ok().map(|id| (name, id)))
        .unwrap_or((line, 0))
}
fn main() {
    let mode = std::env::args()
        .nth(1)
        .filter(|v| v != "-m")
        .or_else(|| std::env::var("MIDDY_TEST_MODE").ok())
        .unwrap_or_else(|| "healthy".into());
    let mut input = false;
    let mut ump = false;
    let mut timestamps = true;
    let mut snapshot = 0;
    let mut dropped = 0;
    let mut port_names = Vec::new();
    let mut opened_port = String::new();
    let mut opened_index = 0;
    let mut accepted = 0usize;
    let mut source = io::stdin();
    let recover_input = matches!(mode.as_str(), "recover_input" | "recover_input_fragment");
    let mut magic = [0; 8];
    source.read_exact(&mut magic).unwrap();
    assert_eq!(&magic, wire::MAGIC);
    io::stdout().write_all(wire::MAGIC).unwrap();
    io::stdout().flush().unwrap();
    loop {
        let request = match wire::read(&mut source, i32::MAX as usize) {
            Ok(v) => tuple(v),
            Err(_) => return,
        };
        let operation = s(&request[0]);
        let args = tuple(request[1].clone());
        match operation {
            "init" => {
                if mode == "hang_init" {
                    hang();
                }
                input = args[0] == Value::Bool(true);
                ump = n(&args[1]) >= 0x1000;
                timestamps = args[2] == Value::Bool(true);
                if mode == "broadcast" && !input {
                    watch_dormant_output();
                }
                ok("ok", Value::Null, 0);
            }
            "ports" => {
                snapshot += 1;
                if recover_input
                    || matches!(
                        mode.as_str(),
                        "hotplug" | "broadcast" | "retire_fault" | "recover_scan"
                    )
                {
                    let path = std::env::args()
                        .nth(2)
                        .or_else(|| std::env::var("MIDDY_TEST_PORTS").ok())
                        .unwrap();
                    let ports = std::fs::read_to_string(path).unwrap();
                    scan_log(input, &ports);
                    if mode == "recover_scan" && snapshot > 1 {
                        recovery_fault();
                    }
                    if input && ports == "!wait!\n" {
                        let path = std::env::args().nth(2).unwrap();
                        while std::fs::read_to_string(&path).unwrap() == ports {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                    }
                    if ports == "!fail!\n" {
                        error("native", "device enumeration failed", false, 0);
                        continue;
                    }
                    if ports == "!fatal!\n" {
                        error("native", "device enumeration failed", true, 0);
                        return;
                    }
                    port_names = ports
                        .lines()
                        .map(|line| port_entry(line).0.to_owned())
                        .collect();
                    ok(
                        "ok",
                        Value::List(
                            ports
                                .lines()
                                .map(|line| {
                                    let (name, id) = port_entry(line);
                                    Value::Tuple(vec![text(name), i(id)])
                                })
                                .collect(),
                        ),
                        dropped,
                    );
                    continue;
                }
                if mode == "discovery_error_once" && snapshot == 1 {
                    error(
                        "native",
                        "endpoint disappeared during metadata read",
                        false,
                        0,
                    );
                    continue;
                }
                let name = if input { "input port" } else { "output port" };
                let count = if mode == "ambiguous" { 2 } else { 1 };
                ok(
                    "ok",
                    Value::List(
                        (0..count)
                            .map(|_| Value::Tuple(vec![text(name), i(0)]))
                            .collect(),
                    ),
                    dropped,
                );
            }
            "ping" => {
                if recover_input {
                    recovery_fault();
                }
                ok("ok", Value::Null, dropped);
            }
            "open" => {
                if mode == "broadcast" || mode == "retire_fault" {
                    if args[0] == Value::Null {
                        opened_index = -1;
                        opened_port = s(&args[1]).to_owned();
                    } else {
                        opened_index = n(&args[0]);
                        opened_port = port_names[opened_index as usize].clone();
                    }
                }
                if mode == "failed_open" || opened_port == "OpenFail" {
                    error("native", "device vanished during connect", true, 0);
                    return;
                }
                let generation = n(&args[2]);
                if mode == "pressure" {
                    for (sequence, data, timestamp) in [
                        (0, vec![0xf8], Some(17)),
                        (1, vec![0x90, 60], Some(18)),
                        (2, vec![0xf8], None),
                    ] {
                        send(
                            "message",
                            Value::Tuple(vec![
                                i(generation),
                                i(sequence),
                                timestamp.map_or(Value::Null, i),
                                Value::Bytes(data),
                                i(7),
                            ]),
                        );
                    }
                    dropped = 7;
                }
                if recover_input
                    || matches!(
                        mode.as_str(),
                        "early"
                            | "early_negative"
                            | "early_absent"
                            | "twice"
                            | "combined"
                            | "burst"
                            | "hotplug"
                            | "retire_fault"
                            | "recover_scan"
                            | "fragment"
                    )
                {
                    let data =
                        if mode == "fragment" || (mode == "retire_fault" && opened_index == 1) {
                            // The real-time clock signals that decoding reached the open SysEx.
                            Value::Bytes(vec![0xf0, 0x7d, 1, 0xf8])
                        } else if mode == "combined" {
                            Value::Bytes(vec![0x90, 60, 127, 61, 127, 62, 127])
                        } else if ump {
                            Value::Words(vec![0x40903c00, 0xc0000000])
                        } else {
                            Value::Bytes(vec![0x90, 60, 127])
                        };
                    send(
                        "message",
                        Value::Tuple(vec![
                            i(generation),
                            i(0),
                            if !timestamps || mode == "early_absent" {
                                Value::Null
                            } else if mode == "early_negative" {
                                i(i64::MIN)
                            } else {
                                i(17)
                            },
                            data,
                            i(0),
                        ]),
                    );
                }
                if mode == "recover_input_fragment" {
                    send(
                        "message",
                        Value::Tuple(vec![
                            i(generation),
                            i(1),
                            i(18),
                            Value::Bytes(vec![0xf0, 0x7d, 1]),
                            i(0),
                        ]),
                    );
                }
                if mode == "twice" {
                    send(
                        "message",
                        Value::Tuple(vec![
                            i(generation),
                            i(1),
                            i(18),
                            Value::Bytes(vec![0xf8]),
                            i(0),
                        ]),
                    );
                }
                if mode == "burst" {
                    for index in 1..2049 {
                        send(
                            "message",
                            Value::Tuple(vec![
                                i(generation),
                                i(index),
                                i(index),
                                Value::Bytes(vec![0xf8]),
                                i(0),
                            ]),
                        );
                    }
                }
                ok("ok", Value::Null, dropped);
                if mode == "native_drop" || mode == "native_drop_idle" {
                    dropped = 7;
                    send("dropped", Value::Tuple(vec![i(generation), i(dropped)]));
                    if mode == "native_drop" {
                        send(
                            "message",
                            Value::Tuple(vec![
                                i(generation),
                                i(7),
                                i(17),
                                Value::Bytes(vec![0xf8]),
                                i(dropped),
                            ]),
                        );
                    }
                }
            }
            "send" | "send_command" => {
                if mode == "hang_send" {
                    hang();
                }
                if mode == "crash_send" {
                    std::process::exit(19);
                }
                if mode == "native_error" {
                    error("native", "device disconnected", true, dropped);
                    return;
                }
                let packets = tuple(args[0].clone());
                if mode == "broadcast" {
                    if opened_port == "ReleaseFail"
                        && matches!(packets.first(), Some(Value::Bytes(bytes)) if bytes.first() == Some(&0x80))
                    {
                        error("native", "release failed", false, dropped);
                        continue;
                    }
                    let fail_after = std::env::args()
                        .nth(4)
                        .or_else(|| std::env::var("MIDDY_TEST_FAIL_AFTER").ok())
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(0);
                    let fault_path = std::env::args()
                        .nth(6)
                        .or_else(|| std::env::var("MIDDY_TEST_OUTPUT_FAULT_STATE").ok());
                    let fault = fault_path
                        .as_ref()
                        .and_then(|path| std::fs::read_to_string(path).ok());
                    let accept_then_crash =
                        opened_port == "Fail" && fault.as_deref() == Some("accept-crash-once");
                    if opened_port == "Fail" {
                        if let Some(action @ ("crash-once" | "hang-once")) = fault.as_deref() {
                            std::fs::write(fault_path.as_ref().unwrap(), "ready").unwrap();
                            if action == "crash-once" {
                                std::process::exit(19);
                            }
                            hang();
                        }
                    }
                    for (index, packet) in packets.iter().enumerate() {
                        if opened_port == "Fail"
                            && !accept_then_crash
                            && fault.as_deref() != Some("ready")
                            && (accepted >= fail_after || fault.as_deref() == Some("blocked"))
                        {
                            if let Some(path) = &fault_path {
                                std::fs::write(path, "blocked").unwrap();
                            }
                            if operation == "send_command" {
                                send(
                                    "error",
                                    Value::Tuple(vec![
                                        Value::Tuple(vec![
                                            text("compound"),
                                            Value::Tuple(vec![
                                                i(index as u64),
                                                i(packets.len() as u64),
                                                Value::Tuple(vec![
                                                    text("native"),
                                                    text("destination failed"),
                                                ]),
                                            ]),
                                        ]),
                                        Value::Bool(true),
                                        i(0),
                                    ]),
                                );
                            } else {
                                error("native", "destination failed", true, 0);
                            }
                            return;
                        }
                        let value = match packet {
                            Value::Bytes(bytes) => format!(
                                "b:{}",
                                bytes.iter().map(|v| format!("{v:02x}")).collect::<String>()
                            ),
                            Value::Words(words) => format!(
                                "u:{}",
                                words.iter().map(|v| format!("{v:08x}")).collect::<String>()
                            ),
                            _ => panic!("packet expected"),
                        };
                        output_log(&opened_port, opened_index, &value);
                        accepted += 1;
                    }
                    if accept_then_crash {
                        std::fs::write(fault_path.as_ref().unwrap(), "ready").unwrap();
                        std::process::exit(19);
                    }
                    ok("ok", Value::Null, 0);
                    continue;
                }
                if mode.starts_with("partial_command_") {
                    let completed = mode.rsplit('_').next().unwrap().parse::<u64>().unwrap();
                    let cause = Value::Tuple(vec![text("native"), text("device disconnected")]);
                    let error = Value::Tuple(vec![
                        text("compound"),
                        Value::Tuple(vec![i(completed), i(packets.len() as u64), cause]),
                    ]);
                    send(
                        "error",
                        Value::Tuple(vec![error, Value::Bool(true), i(dropped)]),
                    );
                    return;
                }
                if mode == "check_bytes"
                    && packets != vec![Value::Bytes(vec![0xf0, 0x7d, 0, 0xff, 0xf7])]
                {
                    error("native", "bytes changed in transport", true, dropped);
                    return;
                }
                if mode == "check_ump" && packets != vec![Value::Words(vec![0x40903c00, u32::MAX])]
                {
                    error("native", "UMP words changed in transport", true, dropped);
                    return;
                }
                let expected: Option<&[u8]> = match mode.as_str() {
                    "check_command" => Some(&[
                        0xb0, 0x63, 9, 0xb0, 0x62, 0x52, 0xb0, 6, 0x4e, 0xb0, 0x26, 0x10, 0xb0,
                        0x65, 0x7f, 0xb0, 0x64, 0x7f,
                    ]),
                    "check_bank" => Some(&[0xbf, 0, 0x79, 0xbf, 0x20, 3, 0xcf, 0x7f]),
                    "check_mpe" => Some(&[
                        0xbf, 0x65, 0, 0xbf, 0x64, 6, 0xbf, 6, 15, 0xbf, 0x65, 0x7f, 0xbf, 0x64,
                        0x7f,
                    ]),
                    "check_note" if operation == "send_command" => {
                        Some(&[0xb0, 7, 1, 0xb0, 0x27, 0])
                    }
                    _ => None,
                };
                if let Some(expected) = expected {
                    let bytes =
                        packets
                            .iter()
                            .try_fold(Vec::new(), |mut result, packet| match packet {
                                Value::Bytes(bytes) => {
                                    result.extend_from_slice(bytes);
                                    Some(result)
                                }
                                _ => None,
                            });
                    if bytes.as_deref() != Some(expected) {
                        error("native", "command changed in transport", true, dropped);
                        return;
                    }
                }
                if mode == "check_note"
                    && operation == "send"
                    && !matches!(packets.as_slice(),[Value::Bytes(v)] if v==&[0x90,60,100]||v==&[0x80,60,0])
                {
                    error("native", "note bytes changed in transport", true, dropped);
                    return;
                }
                ok("ok", Value::Null, dropped);
            }
            "close" | "shutdown" => {
                if mode == "retire_fault" && opened_port == "First" && operation == "close" {
                    error("native", "first disposal failed", true, 7);
                    return;
                }
                if mode == "broadcast" && !opened_port.is_empty() {
                    output_log(&opened_port, opened_index, "close");
                }
                if mode == "hang_close" {
                    hang();
                }
                ok(
                    if operation == "shutdown" {
                        "shutdown"
                    } else {
                        "ok"
                    },
                    Value::Null,
                    dropped,
                );
                if operation == "shutdown" {
                    return;
                }
            }
            _ => {
                error("invalid", "unknown fixture operation", false, dropped);
            }
        }
    }
}
