const SAMPLE_RATE_HZ: u64 = 48_000;
const NS_PER_SECOND: u64 = 1_000_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Load {
    Continuous,
    Periodic(u64),
}

impl Load {
    fn parse(args: &[String]) -> Result<(Self, bool), &'static str> {
        let (args, realtime) = match args {
            [frames, policy] if policy == "realtime" => (std::slice::from_ref(frames), true),
            _ => (args, false),
        };
        match args {
            [frames] => match frames.as_str() {
                "0" if realtime => Err("realtime audio requires a periodic block size"),
                "0" => Ok((Self::Continuous, false)),
                "64" => Ok((Self::Periodic(64), realtime)),
                "128" => Ok((Self::Periodic(128), realtime)),
                "256" => Ok((Self::Periodic(256), realtime)),
                _ => Err("audio block size must be 0, 64, 128 or 256"),
            },
            _ => Err("expected audio BLOCK_SIZE [realtime]"),
        }
    }

    fn frames(self) -> u64 {
        match self {
            Self::Continuous => 256,
            Self::Periodic(frames) => frames,
        }
    }
}

#[derive(Clone, Copy)]
struct Schedule {
    frames: u64,
}

impl Schedule {
    fn release_ns(self, block: u64) -> u64 {
        (u128::from(block) * u128::from(self.frames) * u128::from(NS_PER_SECOND))
            .div_ceil(u128::from(SAMPLE_RATE_HZ)) as u64
    }

    fn block_at(self, elapsed_ns: u64) -> u64 {
        (u128::from(elapsed_ns) * u128::from(SAMPLE_RATE_HZ)
            / (u128::from(self.frames) * u128::from(NS_PER_SECOND))) as u64
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use crate::clock::Clock;
    use std::hint::black_box;
    use std::io::{self, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::Duration;

    const MAX_FRAMES: usize = 256;
    const MAX_PASSES: u64 = 1_024;

    #[derive(Clone, Copy, Default)]
    struct Biquad {
        z1: f32,
        z2: f32,
    }

    impl Biquad {
        fn process(&mut self, input: f32) -> f32 {
            // Low-pass biquad in transposed direct form II.
            let output = 0.067_455 * input + self.z1;
            self.z1 = 0.134_911 * input + 1.142_981 * output + self.z2;
            self.z2 = 0.067_455 * input - 0.412_802 * output;
            output
        }
    }

    struct Dsp {
        input: [[f32; 2]; MAX_FRAMES],
        output: [[f32; 2]; MAX_FRAMES],
        filters: [[Biquad; 4]; 2],
    }

    impl Dsp {
        fn new() -> Self {
            let input = std::array::from_fn(|i| {
                let phase = i as f32 * std::f32::consts::TAU / MAX_FRAMES as f32;
                [phase.sin(), (3.0 * phase).cos()]
            });
            Self {
                input,
                output: [[0.0; 2]; MAX_FRAMES],
                filters: [[Biquad::default(); 4]; 2],
            }
        }

        fn process(&mut self, frames: usize, passes: u64) {
            let input = black_box(&self.input[..frames]);
            let output = &mut self.output[..frames];
            for _ in 0..passes {
                for (input, output) in input.iter().zip(output.iter_mut()) {
                    for ((&input, output), filters) in
                        input.iter().zip(output.iter_mut()).zip(&mut self.filters)
                    {
                        *output = filters
                            .iter_mut()
                            .fold(input, |sample, filter| filter.process(sample));
                    }
                }
                black_box(&*output);
            }
        }

        fn calibrate(&mut self, clock: Clock, frames: usize, period_ns: u64) -> u64 {
            let target_ns = period_ns * 15 / 100;
            let mut passes = 1;
            loop {
                let best_ns = (0..5)
                    .map(|_| {
                        let start = clock.now_ns();
                        self.process(frames, passes);
                        clock.now_ns() - start
                    })
                    .min()
                    .unwrap()
                    .max(1);
                if best_ns >= target_ns / 2 || passes == MAX_PASSES {
                    return (passes * target_ns / best_ns).clamp(1, MAX_PASSES);
                }
                passes = (passes * 2).min(MAX_PASSES);
            }
        }
    }

    pub(super) fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
        let (load, realtime) = Load::parse(args)?;
        let clock = Clock::new()?;
        let ready = AtomicBool::new(false);
        let stopped = AtomicBool::new(false);
        thread::scope(|scope| {
            let worker = scope.spawn(|| run_workload(clock, load, realtime, &ready, &stopped));
            let read = (|| -> io::Result<()> {
                while !ready.load(Ordering::Acquire) {
                    if worker.is_finished() {
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                {
                    let mut out = io::stdout().lock();
                    writeln!(out, "READY")?;
                    out.flush()?;
                }
                io::stdin().read_line(&mut String::new())?;
                Ok(())
            })();
            stopped.store(true, Ordering::Relaxed);
            let report = worker
                .join()
                .map_err(|_| "audio workload thread panicked")??;
            read?;
            println!("{}", report.json());
            Ok(())
        })
    }

    struct Report {
        block_frames: u64,
        passes: u64,
        elapsed_ns: u64,
        blocks: u64,
        skipped: u64,
        overruns: u64,
        work_ns: u64,
        max_work_ns: u64,
        realtime: bool,
    }

    impl Report {
        fn json(self) -> String {
            let blocks_per_second =
                self.blocks as f64 * NS_PER_SECOND as f64 / self.elapsed_ns.max(1) as f64;
            let missed_deadlines = self.skipped + self.overruns;
            format!(
                concat!(
                    "{{\"sample_rate_hz\":{},\"block_frames\":{},\"passes_per_block\":{},",
                    "\"elapsed_ns\":{},\"blocks\":{},\"blocks_per_second\":{:.3},",
                    "\"missed_deadlines\":{},\"skipped_blocks\":{},\"overruns\":{},",
                    "\"work_ns\":{},\"max_work_ns\":{},\"realtime\":{}}}"
                ),
                SAMPLE_RATE_HZ,
                self.block_frames,
                self.passes,
                self.elapsed_ns,
                self.blocks,
                blocks_per_second,
                missed_deadlines,
                self.skipped,
                self.overruns,
                self.work_ns,
                self.max_work_ns,
                self.realtime,
            )
        }
    }

    fn run_workload(
        clock: Clock,
        load: Load,
        realtime: bool,
        ready: &AtomicBool,
        stopped: &AtomicBool,
    ) -> Result<Report, String> {
        let frames = load.frames();
        let schedule = Schedule { frames };
        let mut dsp = Dsp::new();
        let (block_frames, passes) = match load {
            Load::Continuous => (0, 1),
            Load::Periodic(_) => (
                frames,
                dsp.calibrate(clock, frames as usize, schedule.release_ns(1)),
            ),
        };
        if realtime {
            crate::audio_policy::request(frames as usize)?;
        }
        ready.store(true, Ordering::Release);
        let start = clock.now_ns();
        let mut next = 0;
        let mut blocks = 0;
        let mut skipped = 0;
        let mut overruns = 0;
        let mut work_ns = 0;
        let mut max_work_ns = 0;
        while !stopped.load(Ordering::Relaxed) {
            if block_frames != 0 {
                clock.wait_until(start + schedule.release_ns(next))?;
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
            }
            let work_start = clock.now_ns();
            if block_frames != 0 {
                let current = schedule.block_at(work_start - start).max(next);
                skipped += current - next;
                next = current;
            }
            dsp.process(frames as usize, passes);
            let work_end = clock.now_ns();
            next += 1;
            blocks += 1;
            let work = work_end - work_start;
            work_ns += work;
            max_work_ns = max_work_ns.max(work);
            if block_frames != 0 && work_end > start + schedule.release_ns(next) {
                overruns += 1;
            }
        }
        Ok(Report {
            block_frames,
            passes,
            elapsed_ns: clock.now_ns() - start,
            blocks,
            skipped,
            overruns,
            work_ns,
            max_work_ns,
            realtime,
        })
    }
}

#[cfg(target_os = "macos")]
pub fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    macos::run(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_supported_block_sizes_and_continuous_mode() {
        for frames in [64, 128, 256] {
            let (load, realtime) = Load::parse(&[frames.to_string()]).unwrap();
            assert_eq!(load, Load::Periodic(frames));
            assert_eq!(load.frames(), frames);
            assert!(!realtime);
        }
        let (load, realtime) = Load::parse(&["0".into()]).unwrap();
        assert_eq!(load, Load::Continuous);
        assert_eq!(load.frames(), 256);
        assert!(!realtime);
        assert_eq!(
            Load::parse(&["64".into(), "realtime".into()]),
            Ok((Load::Periodic(64), true))
        );
        assert!(Load::parse(&["0".into(), "realtime".into()]).is_err());
        assert!(Load::parse(&[]).is_err());
        assert!(Load::parse(&["32".into()]).is_err());
        assert!(Load::parse(&["64".into(), "256".into()]).is_err());
    }

    #[test]
    fn releases_are_absolute_and_late_wakes_can_skip_blocks() {
        let schedule = Schedule { frames: 64 };
        assert_eq!(schedule.release_ns(1), 1_333_334);
        assert_eq!(schedule.release_ns(3), 4_000_000);
        assert_eq!(schedule.release_ns(750), NS_PER_SECOND);
        assert_eq!(schedule.block_at(3_999_999), 2);
        assert_eq!(schedule.block_at(4_000_000), 3);
    }
}
