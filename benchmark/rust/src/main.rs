mod files;

use std::hint::black_box;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Instant;

use middy::midi1::{self, DecodeItem, Decoder};
use middy::notes::{self, IntoNote};
use middy::NoteOn;

const NOTE_PACKET: [u8; 3] = [0x90, 60, 100];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = Options::parse(std::env::args().skip(1))?;
    let mut report = Report {
        out: io::BufWriter::new(io::stdout().lock()),
        first: true,
    };
    writeln!(report.out, "[")?;
    measure_messages(&options, &mut report)?;
    if let Some(input) = &options.smf_input {
        files::measure(input, options.repetitions, &mut report)?;
    }
    writeln!(report.out, "\n]")?;
    report.out.flush()?;
    Ok(())
}

struct Options {
    repetitions: usize,
    iterations: usize,
    smf_input: Option<PathBuf>,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut options = Self {
            repetitions: 7,
            iterations: 30_000,
            smf_input: None,
        };
        while let Some(flag) = args.next() {
            let value = args
                .next()
                .ok_or_else(|| format!("missing value for {flag}"))?;
            match flag.as_str() {
                "--iterations" => options.iterations = positive(&value)?,
                "--repetitions" => options.repetitions = positive(&value)?,
                "--smf-input" => options.smf_input = Some(value.into()),
                _ => return Err(format!("unknown Rust benchmark option: {flag}")),
            }
        }
        Ok(options)
    }
}

fn positive(argument: &str) -> Result<usize, String> {
    match argument.parse() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(format!("expected a positive integer, got {argument}")),
    }
}

struct Report<W: Write> {
    out: W,
    first: bool,
}

impl<W: Write> Report<W> {
    fn row(
        &mut self,
        workload: &str,
        unit: &str,
        samples: &[f64],
        metadata: &[(&str, u64)],
    ) -> io::Result<()> {
        if !self.first {
            writeln!(self.out, ",")?;
        }
        self.first = false;
        // All string fields are literals controlled by this benchmark.
        write!(self.out, "  {{\"library\":\"middy-rust\",\"workload\":\"{workload}\",\"unit\":\"{unit}\",\"value\":{},\"samples\":{samples:?}", median(samples))?;
        for (name, value) in metadata {
            write!(self.out, ",\"{name}\":{value}")?;
        }
        write!(self.out, "}}")
    }
}

fn median(samples: &[f64]) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let midpoint = sorted.len() / 2;
    (sorted[(sorted.len() - 1) / 2] + sorted[midpoint]) * 0.5
}

fn measure_messages(options: &Options, report: &mut Report<impl Write>) -> io::Result<()> {
    let full = note(60);
    let named = note("C4");
    let constant = note(notes::C4);
    assert_eq!(midi1::encode(&full).unwrap(), NOTE_PACKET);
    assert_eq!(full, named);
    assert_eq!(full, constant);
    let defaults = NoteOn::new(60).unwrap();
    assert_eq!(
        (
            defaults.note().number(),
            defaults.velocity(),
            defaults.channel()
        ),
        (60, 90, None)
    );
    assert_eq!(full.clone().with_channel(5).unwrap().channel(), Some(5));
    assert_eq!(full.clone().transpose(12).unwrap().note().number(), 72);
    assert_messages(&decode_one(&NOTE_PACKET), 1, Expected::Notes);

    measure("construct_full", 1, None, options, report, || {
        note(black_box(60))
    })?;
    measure("construct_defaults", 1, None, options, report, || {
        NoteOn::new(black_box(60)).unwrap()
    })?;
    measure("construct_note_name", 1, None, options, report, || {
        note(black_box("C4"))
    })?;
    measure("construct_note_constant", 1, None, options, report, || {
        note(black_box(&notes::C4))
    })?;
    measure("read_attributes", 1, None, options, report, || {
        let value = black_box(&full);
        (value.note(), value.velocity(), value.channel())
    })?;
    measure("edit_channel", 1, None, options, report, || {
        black_box(&full).clone().with_channel(black_box(5)).unwrap()
    })?;
    measure("transpose", 1, None, options, report, || {
        black_box(&full).clone().transpose(black_box(12)).unwrap()
    })?;
    measure("encode", 1, None, options, report, || {
        midi1::encode(black_box(&full)).unwrap()
    })?;
    measure("decode_one", 1, None, options, report, || {
        decode_one(black_box(&NOTE_PACKET)).pop().unwrap()
    })?;

    for batch in [1, 8, 128, 1024, 16384] {
        measure_stream(
            "decode_stream",
            &NOTE_PACKET.repeat(batch),
            batch,
            Expected::Notes,
            options,
            report,
        )?;
    }
    let mut running = vec![0x90];
    running.extend(NOTE_PACKET[1..].repeat(1024));
    measure_stream(
        "decode_running_status",
        &running,
        1024,
        Expected::Notes,
        options,
        report,
    )?;
    measure_stream(
        "decode_interleaved_realtime",
        &[0x90, 60, 0xf8, 100].repeat(1024),
        2048,
        Expected::ClockAndNotes,
        options,
        report,
    )?;
    for size in [1024, 65536, 1048576] {
        let mut packet = vec![0x7d; size + 2];
        packet[0] = 0xf0;
        packet[size + 1] = 0xf7;
        measure_stream(
            "decode_sysex",
            &packet,
            1,
            Expected::SysEx(&packet),
            options,
            report,
        )?;
    }
    Ok(())
}

fn note(pitch: impl IntoNote) -> NoteOn {
    NoteOn::new(pitch)
        .unwrap()
        .with_velocity(black_box(100))
        .unwrap()
        .with_channel(black_box(1))
        .unwrap()
}

fn decode_one(packet: &[u8]) -> Vec<DecodeItem> {
    Decoder::default().feed(packet)
}

fn measure_stream(
    workload: &str,
    packet: &[u8],
    batch: usize,
    expected: Expected<'_>,
    options: &Options,
    report: &mut Report<impl Write>,
) -> io::Result<()> {
    let mut decoder = Decoder::default();
    assert_messages(&decoder.feed(packet), batch, expected);
    assert!(decoder.finish().is_empty());
    let payload = match expected {
        Expected::SysEx(packet) => Some(packet.len() - 2),
        _ => None,
    };
    measure(workload, batch, payload, options, report, || {
        decoder.feed(black_box(packet))
    })
}

fn measure<T>(
    workload: &str,
    batch: usize,
    payload: Option<usize>,
    options: &Options,
    report: &mut Report<impl Write>,
    mut operation: impl FnMut() -> T,
) -> io::Result<()> {
    let mut iterations = options.iterations.div_ceil(batch);
    if let Some(bytes) = payload {
        // Cap processed bytes per sample so large SysEx payloads remain opt-in microbenchmarks.
        iterations = iterations.min(16 * 1024 * 1024 / bytes);
    }
    for _ in 0..iterations.min(64) {
        black_box(operation());
    }
    let mut samples = Vec::with_capacity(options.repetitions);
    for _ in 0..options.repetitions {
        let start = Instant::now();
        for _ in 0..iterations {
            black_box(operation());
        }
        samples.push(start.elapsed().as_nanos() as f64 / (iterations as f64 * batch as f64));
    }
    let mut metadata = vec![("batch", batch as u64), ("iterations", iterations as u64)];
    if let Some(payload) = payload {
        metadata.push(("payload_bytes", payload as u64));
    }
    report.row(workload, "ns/message", &samples, &metadata)
}

#[derive(Clone, Copy)]
enum Expected<'a> {
    Notes,
    ClockAndNotes,
    SysEx(&'a [u8]),
}

fn assert_messages(decoded: &[DecodeItem], count: usize, expected: Expected<'_>) {
    assert_eq!(decoded.len(), count);
    for (index, item) in decoded.iter().enumerate() {
        let DecodeItem::Message(message) = item else {
            panic!("unexpected MIDI diagnostic: {item:?}")
        };
        let bytes = match expected {
            Expected::ClockAndNotes if index % 2 == 0 => &[0xf8][..],
            Expected::ClockAndNotes | Expected::Notes => &NOTE_PACKET,
            Expected::SysEx(packet) => packet,
        };
        assert_eq!(midi1::encode(message).unwrap(), bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_and_verifies_each_rust_cpu_workload() {
        let options = Options {
            repetitions: 1,
            iterations: 1,
            smf_input: None,
        };
        let mut report = Report {
            out: Vec::new(),
            first: true,
        };
        measure_messages(&options, &mut report).unwrap();
        let text = String::from_utf8(report.out).unwrap();
        assert_eq!(text.matches("\"unit\":\"ns/message\"").count(), 19);
        assert!(text.contains("\"payload_bytes\":1048576"));
    }
}
