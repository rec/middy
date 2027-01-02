#[cfg(any(target_os = "macos", test))]
mod audio;
#[cfg(target_os = "macos")]
mod audio_policy;
#[cfg(target_os = "macos")]
mod clock;
#[cfg(target_os = "macos")]
mod core_midi;
#[cfg(any(target_os = "macos", test))]
mod mixed;

#[cfg(target_os = "macos")]
use std::io::{self, BufRead, Write};

#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|command| command == "audio") {
        return audio::run(&args[1..]);
    }
    let clock = clock::Clock::new()?;
    let prefix = format!("middy-bench-{}-{}", std::process::id(), clock.now_ns());
    let source = format!("{prefix}-source");
    let destination = format!("{prefix}-destination");
    let mut midi = core_midi::Instrument::new(&prefix, &source, &destination, clock)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut trace = Vec::new();
    writeln!(out, "READY {source} {destination}")?;
    out.flush()?;

    for line in io::stdin().lock().lines() {
        match line?.parse()? {
            Command::Send(run) => write_trace(&mut out, &run.send(&midi, clock)?)?,
            Command::Schedule(run) => {
                trace = run.send(&midi, clock)?;
                writeln!(out, "OK")?;
            }
            Command::Sent => write_trace(&mut out, &trace)?,
            Command::Drain => {
                let samples = midi.drain()?;
                writeln!(out, "RECEIVED {}", samples.len())?;
                for (time, [status, a, b]) in samples {
                    writeln!(out, "{time} {status} {a} {b}")?;
                }
                writeln!(out, "END")?;
            }
            Command::Wait(count, timeout_ns) => {
                writeln!(out, "COUNT {}", midi.wait(count, timeout_ns)?)?;
            }
            Command::Baseline(on) => {
                midi.baseline(on)?;
                writeln!(out, "OK")?;
            }
            Command::Clear => {
                midi.clear()?;
                writeln!(out, "OK")?;
            }
            Command::Clock => writeln!(out, "CLOCK {}", clock.now_ns())?,
            Command::Quit => break,
        }
        out.flush()?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn write_trace(out: &mut impl Write, times: &[(u64, u64)]) -> io::Result<()> {
    writeln!(out, "SENT {}", times.len())?;
    for (sequence, (scheduled, sent)) in times.iter().enumerate() {
        writeln!(out, "{sequence} {scheduled} {sent}")?;
    }
    writeln!(out, "END")
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("The native MIDI benchmark requires macOS and CoreMIDI.");
    std::process::ExitCode::FAILURE
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Control,
    Note,
    NotePairs,
    Clock,
    ClockPrecise,
    Mixed,
    Packed,
    PackedPrecise,
}

#[cfg(any(target_os = "macos", test))]
impl Mode {
    fn max_count(self) -> u64 {
        match self {
            Self::Note => 128 * 127,
            Self::NotePairs => 2 * 3 * 127,
            Self::Control => 16 * 128 * 128,
            Self::Clock | Self::ClockPrecise => 128 * 128,
            Self::Mixed | Self::Packed | Self::PackedPrecise => mixed::MAX_COUNT as u64,
        }
    }

    fn message(self, sequence: u64) -> ([u8; 3], u16) {
        let low = (sequence % 128) as u8;
        let high = ((sequence / 128) % 128) as u8;
        match self {
            Self::Control => ([0xb0 | (sequence >> 14) as u8, low, high], 3),
            Self::Note => ([0x90, low, high + 1], 3),
            Self::NotePairs => {
                let pair = sequence / 2;
                let status = if sequence % 2 == 0 { 0x90 } else { 0x80 };
                ([status, 36 + (pair % 3) as u8, 1 + (pair / 3) as u8], 3)
            }
            Self::Clock | Self::ClockPrecise => ([0xf8, 0, 0], 1),
            Self::Mixed | Self::Packed | Self::PackedPrecise => {
                (mixed::message(sequence as usize), 3)
            }
        }
    }

    fn packet_width(self) -> usize {
        match self {
            Self::Packed | Self::PackedPrecise => 16,
            _ => 1,
        }
    }

    fn precise_wait(self) -> bool {
        matches!(self, Self::ClockPrecise | Self::PackedPrecise)
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Eq, PartialEq)]
struct Run {
    count: u64,
    interval_ns: u64,
    start_ns: u64,
    mode: Mode,
}

#[cfg(target_os = "macos")]
impl Run {
    fn send(
        self,
        midi: &core_midi::Instrument,
        clock: clock::Clock,
    ) -> Result<Vec<(u64, u64)>, Box<dyn std::error::Error>> {
        let mut times = Vec::with_capacity(self.count as usize);
        let mut packet = core_midi::PacketList::single();
        let start = if self.start_ns == 0 {
            clock.now_ns()
        } else {
            self.start_ns
        };
        let span = (self.count - 1)
            .checked_mul(self.interval_ns)
            .and_then(|span| start.checked_add(span))
            .ok_or("send schedule exceeds the nanosecond clock range")?;
        clock.check_deadline(span)?;
        let width = self.mode.packet_width();
        for sequence in (0..self.count).step_by(width) {
            let scheduled = start + sequence * self.interval_ns;
            let end = (sequence + width as u64).min(self.count);
            if width > 1 {
                let mut data = [0; 48];
                for (chunk, n) in data.chunks_exact_mut(3).zip(sequence..end) {
                    chunk.copy_from_slice(&mixed::message(n as usize));
                }
                packet.set_data(&data[..3 * (end - sequence) as usize]);
            } else {
                let (bytes, len) = self.mode.message(sequence);
                packet.set_data(&bytes[..usize::from(len)]);
            }
            if self.interval_ns != 0 || (sequence == 0 && self.start_ns != 0) {
                if self.mode.precise_wait() {
                    clock.wait_until_precise(scheduled)?;
                } else {
                    clock.wait_until(scheduled)?;
                }
            }
            let sent = clock.now_ns();
            midi.send(&packet)?;
            times.resize(end as usize, (scheduled, sent));
        }
        Ok(times)
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Eq, PartialEq)]
enum Command {
    Send(Run),
    Schedule(Run),
    Sent,
    Drain,
    Wait(usize, u64),
    Baseline(bool),
    Clear,
    Clock,
    Quit,
}

#[cfg(any(target_os = "macos", test))]
impl std::str::FromStr for Command {
    type Err = String;

    fn from_str(line: &str) -> Result<Self, Self::Err> {
        let parts: Vec<_> = line.split_ascii_whitespace().collect();
        match parts.as_slice() {
            [command @ ("send" | "schedule"), count, interval, start, mode @ ..] => {
                let mode = match mode {
                    [] | ["cc"] => Mode::Control,
                    ["note"] => Mode::Note,
                    ["note-pairs"] => Mode::NotePairs,
                    ["clock"] => Mode::Clock,
                    ["clock-precise"] => Mode::ClockPrecise,
                    ["mixed"] => Mode::Mixed,
                    ["packed"] => Mode::Packed,
                    ["packed-precise"] => Mode::PackedPrecise,
                    _ => {
                        return Err(
                            "send mode must be cc, note, note-pairs, clock, clock-precise, mixed, packed or packed-precise"
                                .into(),
                        )
                    }
                };
                let count = parse_number(count, "count")?;
                if !(1..=mode.max_count()).contains(&count) {
                    return Err(format!(
                        "send count must be between 1 and {}",
                        mode.max_count()
                    ));
                }
                let run = Run {
                    count,
                    interval_ns: parse_number(interval, "interval_ns")?,
                    start_ns: parse_number(start, "start_ns")?,
                    mode,
                };
                Ok(if *command == "send" {
                    Self::Send(run)
                } else {
                    Self::Schedule(run)
                })
            }
            ["sent"] => Ok(Self::Sent),
            ["drain"] => Ok(Self::Drain),
            ["clear"] => Ok(Self::Clear),
            ["wait", count, timeout] => Ok(Self::Wait(
                parse_number(count, "count")?,
                parse_number(timeout, "timeout_ns")?,
            )),
            ["baseline", "0"] => Ok(Self::Baseline(false)),
            ["baseline", "1"] => Ok(Self::Baseline(true)),
            ["clock"] => Ok(Self::Clock),
            ["quit"] => Ok(Self::Quit),
            _ => Err(format!("unknown MIDI benchmark command: {line}")),
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn parse_number<T: std::str::FromStr>(field: &str, name: &str) -> Result<T, String> {
    field
        .parse()
        .map_err(|_| format!("invalid {name}: {field}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_numbers_fit_in_midi_data_bytes() {
        assert_eq!(Mode::Control.message(0), ([0xb0, 0, 0], 3));
        assert_eq!(Mode::Control.message(16383), ([0xb0, 127, 127], 3));
        assert_eq!(Mode::Control.message(16384), ([0xb1, 0, 0], 3));
        assert_eq!(Mode::Control.message(262143), ([0xbf, 127, 127], 3));
        assert!("send 262145 0 0 cc".parse::<Command>().is_err());
        assert_eq!(Mode::Note.message(128), ([0x90, 0, 2], 3));
        assert_eq!(Mode::Note.message(16255), ([0x90, 127, 127], 3));
        assert_eq!(Mode::Clock.message(100), ([0xf8, 0, 0], 1));
    }

    #[test]
    fn precise_clock_is_opt_in_for_send_and_schedule() {
        let run = |mode| Run {
            count: 16_384,
            interval_ns: 20_833_333,
            start_ns: 300,
            mode,
        };
        assert_eq!(
            "send 16384 20833333 300 clock".parse(),
            Ok(Command::Send(run(Mode::Clock)))
        );
        assert_eq!(
            "send 16384 20833333 300 clock-precise".parse(),
            Ok(Command::Send(run(Mode::ClockPrecise)))
        );
        assert_eq!(
            "schedule 16384 20833333 300 clock-precise".parse(),
            Ok(Command::Schedule(run(Mode::ClockPrecise)))
        );
        assert!("schedule 16385 20833333 300 clock-precise"
            .parse::<Command>()
            .is_err());
        assert_eq!(Mode::ClockPrecise.message(16_383), ([0xf8, 0, 0], 1));
    }

    #[test]
    fn precise_packed_mode_reuses_the_packed_sequence_and_width() {
        assert_eq!(
            "schedule 17 125000 300 packed-precise".parse(),
            Ok(Command::Schedule(Run {
                count: 17,
                interval_ns: 125_000,
                start_ns: 300,
                mode: Mode::PackedPrecise,
            }))
        );
        assert!("send 262145 125000 300 packed-precise"
            .parse::<Command>()
            .is_err());
        assert_eq!(Mode::PackedPrecise.max_count(), Mode::Packed.max_count());
        assert_eq!(Mode::Packed.packet_width(), 16);
        assert_eq!(
            Mode::PackedPrecise.packet_width(),
            Mode::Packed.packet_width()
        );
        assert!(!Mode::Packed.precise_wait());
        assert!(Mode::PackedPrecise.precise_wait());
        for sequence in [0, 15, 16, 262_143] {
            assert_eq!(
                Mode::PackedPrecise.message(sequence),
                Mode::Packed.message(sequence)
            );
        }
    }

    #[test]
    fn mixed_sequence_has_unique_events_and_paired_notes() {
        use std::collections::HashSet;

        assert_eq!(Mode::Mixed.message(0), ([0x90, 36, 32], 3));
        assert_eq!(Mode::Mixed.message(1), ([0xb0, 16, 0], 3));
        assert_eq!(Mode::Mixed.message(2), ([0xe0, 0, 48], 3));
        assert_eq!(Mode::Mixed.message(3), ([0x80, 36, 32], 3));
        assert_eq!(Mode::Mixed.message(16_384), ([0x91, 36, 32], 3));
        assert_eq!(Mode::Mixed.message(262_143), ([0x8f, 99, 95], 3));
        let payloads: HashSet<_> = (0..Mode::Mixed.max_count())
            .map(|n| Mode::Mixed.message(n))
            .collect();
        assert_eq!(payloads.len(), mixed::MAX_COUNT);
    }

    #[test]
    fn note_pair_sequence_alternates_and_identifies_each_event() {
        let mode = Mode::NotePairs;
        assert_eq!(mode.message(0), ([0x90, 36, 1], 3));
        assert_eq!(mode.message(1), ([0x80, 36, 1], 3));
        assert_eq!(mode.message(2), ([0x90, 37, 1], 3));
        assert_eq!(mode.message(6), ([0x90, 36, 2], 3));
        assert_eq!(mode.message(mode.max_count() - 1), ([0x80, 38, 127], 3));
        assert!("schedule 762 2000000 300 note-pairs"
            .parse::<Command>()
            .is_ok());
        assert!("schedule 763 2000000 300 note-pairs"
            .parse::<Command>()
            .is_err());
    }

    #[test]
    fn parses_paced_and_saturation_commands() {
        let saturated = Command::Send(Run {
            count: 100,
            interval_ns: 0,
            start_ns: 0,
            mode: Mode::Control,
        });
        assert_eq!("send 100 0 0".parse(), Ok(saturated));
        let paced = Command::Send(Run {
            count: 100,
            interval_ns: 200,
            start_ns: 300,
            mode: Mode::Note,
        });
        assert_eq!("send 100 200 300 note".parse(), Ok(paced));
        assert!("send 16257 200 300 note".parse::<Command>().is_err());
        assert!("send 0 0 0".parse::<Command>().is_err());
        assert!("send 1 -1 0".parse::<Command>().is_err());
        assert_eq!("wait 3 100".parse(), Ok(Command::Wait(3, 100)));
        assert_eq!(
            "schedule 200000 10000 0 mixed".parse(),
            Ok(Command::Schedule(Run {
                count: 200_000,
                interval_ns: 10_000,
                start_ns: 0,
                mode: Mode::Mixed,
            }))
        );
        assert_eq!("sent".parse(), Ok(Command::Sent));
        assert_eq!(
            "schedule 17 125000 0 packed".parse(),
            Ok(Command::Schedule(Run {
                count: 17,
                interval_ns: 125_000,
                start_ns: 0,
                mode: Mode::Packed,
            }))
        );
        assert!("schedule 262145 10000 0 mixed".parse::<Command>().is_err());
    }
}
