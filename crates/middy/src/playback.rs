//! Explicit clock mapping and cancellable caller-thread replay. No automatic cleanup sends.
use crate::messages::Message;
use crate::{
    events::{Clock, Payload, Rational, Timestamp},
    files::invalid,
};
use std::fmt;
use std::io;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Mapping {
    pub source: Clock,
    pub target: Clock,
    pub rate: Rational,
    pub offset: Rational,
    pub uncertainty: Option<Rational>,
}
impl Mapping {
    pub fn new(
        source: Clock,
        target: Clock,
        rate: Rational,
        offset: Rational,
        uncertainty: Option<Rational>,
    ) -> io::Result<Self> {
        if rate.numerator() <= 0 || uncertainty.is_some_and(|v| v.numerator() < 0) {
            return Err(invalid(
                0,
                "mapping rate must be positive and uncertainty nonnegative",
            ));
        }
        Ok(Self {
            source,
            target,
            rate,
            offset,
            uncertainty,
        })
    }
    pub fn map(&self, t: &Timestamp) -> io::Result<Rational> {
        if t.clock != self.source {
            return Err(invalid(0, "mapping source clock differs"));
        }
        t.seconds()?
            .multiply(self.rate.numerator(), self.rate.denominator())?
            .checked_add(self.offset)
    }
}
pub struct Planner {
    clock: Clock,
    mappings: Vec<Mapping>,
    origin: Rational,
    last: Option<Rational>,
    allow_rounding: bool,
}
/// Source metadata has no timing mode. The first playable item fixes the
/// mode for the rest of that source.
#[doc(hidden)]
pub struct SourceTiming {
    timed: Option<bool>,
    skipped: usize,
    limit: usize,
}
impl SourceTiming {
    pub fn new(limit: usize) -> Self {
        Self {
            timed: None,
            skipped: 0,
            limit,
        }
    }
    pub fn accept(&mut self, timestamped: Option<bool>) -> io::Result<bool> {
        let Some(timed) = timestamped else {
            if self.skipped >= self.limit {
                return Err(invalid(0, "playback source exceeds the sequence limit"));
            }
            self.skipped += 1;
            return Ok(false);
        };
        self.skipped = 0;
        if *self.timed.get_or_insert(timed) != timed {
            return Err(invalid(
                0,
                "cannot mix timestamped and untimestamped values within one source",
            ));
        }
        Ok(true)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Planned {
    pub delay_ns: u64,
    pub rounding_error_ns: Rational,
}
impl Planner {
    pub fn new(
        origin: Timestamp,
        mappings: Vec<Mapping>,
        allow_rounding: bool,
    ) -> io::Result<Self> {
        let clock = origin.clock.clone();
        if clock.mode() == Some(crate::transport::TimestampMode::Off) {
            return Err(invalid(0, "disabled playback origin"));
        }
        let origin = origin.seconds()?;
        if mappings.len() > 128 {
            return Err(invalid(0, "too many clock mappings"));
        }
        for (i, m) in mappings.iter().enumerate() {
            if m.source.identity() == clock.identity()
                || m.target != clock
                || mappings[..i]
                    .iter()
                    .any(|p| p.source.identity() == m.source.identity())
            {
                return Err(invalid(
                    0,
                    "mapping must have a distinct source, consistent target and unique source identity",
                ));
            }
        }
        Ok(Self {
            clock,
            mappings,
            origin,
            last: None,
            allow_rounding,
        })
    }
    pub fn deadline(&mut self, event: &Payload) -> io::Result<Planned> {
        let timestamp = event
            .timestamp()
            .ok_or_else(|| invalid(0, "playback requires an explicit timestamp"))?;
        let seconds = if timestamp.clock == self.clock {
            timestamp.seconds()?
        } else {
            self.mappings
                .iter()
                .find(|m| m.source == timestamp.clock)
                .ok_or_else(|| invalid(0, "unmapped clock domain"))?
                .map(timestamp)?
        };
        if let Some(last) = self.last {
            if seconds.checked_sub(last)?.numerator() < 0 {
                return Err(invalid(
                    0,
                    "playback times regress; resolve discontinuities explicitly",
                ));
            }
        }
        let delay = seconds.checked_sub(self.origin)?;
        if delay.numerator() < 0 {
            return Err(invalid(0, "timestamp precedes the playback origin"));
        }
        let (n, error) = delay
            .multiply(1_000_000_000, 1)?
            .round(self.allow_rounding)?;
        let delay_ns = n
            .try_into()
            .map_err(|_| invalid(0, "playback duration exceeds u64 nanoseconds"))?;
        self.last = Some(seconds);
        Ok(Planned {
            delay_ns,
            rounding_error_ns: error,
        })
    }
}
#[derive(Clone, Default)]
pub struct Cancellation {
    state: Arc<(Mutex<bool>, Condvar)>,
}
impl Cancellation {
    pub fn cancel(&self) {
        let mut s = self.state.0.lock().unwrap_or_else(|p| p.into_inner());
        *s = true;
        self.state.1.notify_all();
    }
    pub fn cancelled(&self) -> bool {
        *self.state.0.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn wait_for(&self, timeout: Duration) -> bool {
        let s = self.state.0.lock().unwrap_or_else(|p| p.into_inner());
        let (s, _) = self
            .state
            .1
            .wait_timeout_while(s, timeout, |v| !*v)
            .unwrap_or_else(|p| p.into_inner());
        !*s
    }
}
pub trait PlaybackClock {
    fn now_ns(&mut self) -> u64;
    fn wait_until(&mut self, deadline_ns: u64, cancel: &Cancellation) -> io::Result<bool>;
}
pub struct MonotonicClock {
    origin: Instant,
}
impl Default for MonotonicClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}
impl PlaybackClock for MonotonicClock {
    fn now_ns(&mut self) -> u64 {
        self.origin.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
    }
    fn wait_until(&mut self, deadline: u64, cancel: &Cancellation) -> io::Result<bool> {
        let instant = self
            .origin
            .checked_add(Duration::from_nanos(deadline))
            .ok_or_else(|| invalid(0, "monotonic deadline overflow"))?;
        while let Some(remaining) = instant.checked_duration_since(Instant::now()) {
            if !cancel.wait_for(remaining) {
                return Ok(false);
            }
        }
        Ok(!cancel.cancelled())
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Report {
    pub sent_events: u64,
    pub cancelled: bool,
    pub max_lateness_ns: u64,
    pub rounded_events: u64,
    pub lateness: Option<Box<crate::metrics::Distribution>>,
}
impl Report {
    /// Schedule a single deadline. The binding supplies an interruptible wait
    /// so Python signals can be delivered while the interpreter lock is released.
    #[doc(hidden)]
    pub fn wait<C: PlaybackClock + ?Sized, E>(
        &mut self,
        clock: &mut C,
        deadline: u64,
        cancel: &Cancellation,
        wait: impl FnOnce(&mut C, u64, &Cancellation) -> Result<bool, E>,
    ) -> Result<Option<u64>, E> {
        if cancel.cancelled() || !wait(clock, deadline, cancel)? || cancel.cancelled() {
            self.cancelled = true;
            return Ok(None);
        }
        Ok(Some(clock.now_ns().saturating_sub(deadline)))
    }
    #[doc(hidden)]
    pub fn sent(
        &mut self,
        lateness: u64,
        rounded: bool,
        histogram: &mut Option<crate::metrics::Histogram>,
    ) -> io::Result<()> {
        self.sent_events = self
            .sent_events
            .checked_add(1)
            .ok_or_else(|| invalid(0, "playback event count exhausted"))?;
        self.rounded_events += u64::from(rounded);
        self.max_lateness_ns = self.max_lateness_ns.max(lateness);
        if let Some(histogram) = histogram {
            histogram.observe(lateness)?;
            self.lateness = Some(Box::new(histogram.snapshot()));
        }
        Ok(())
    }
}
#[derive(Debug)]
pub enum Cause<E> {
    Source(io::Error),
    Send(E),
    Cleanup {
        error: E,
        trigger: Option<Box<Cause<E>>>,
    },
}
#[derive(Debug)]
pub struct Failure<E> {
    pub report: Report,
    pub cause: Cause<E>,
}
impl<E: fmt::Display> fmt::Display for Failure<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "playback stopped after {} accepted events: ",
            self.report.sent_events
        )?;
        self.cause.fmt(f)
    }
}
impl<E: fmt::Display> fmt::Display for Cause<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Source(error) => error.fmt(f),
            Self::Send(error) => error.fmt(f),
            Self::Cleanup { error, trigger } => {
                if let Some(trigger) = trigger {
                    write!(f, "{trigger}; ")?;
                }
                write!(f, "MPE cleanup failed: {error}")
            }
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for Failure<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match &self.cause {
            Cause::Source(e) => e,
            Cause::Send(e) | Cause::Cleanup { error: e, .. } => e,
        })
    }
}
pub fn play<E>(
    mut source: impl Iterator<Item = io::Result<Payload>>,
    mut planner: Planner,
    clock: &mut impl PlaybackClock,
    cancel: &Cancellation,
    mut send: impl FnMut(&Payload) -> Result<(), E>,
    collect_metrics: bool,
) -> Result<Report, Failure<E>> {
    let mut histogram = collect_metrics.then(crate::metrics::Histogram::default);
    let mut report = Report {
        lateness: histogram.as_ref().map(|h| Box::new(h.snapshot())),
        ..Report::default()
    };
    loop {
        if cancel.cancelled() {
            report.cancelled = true;
            return Ok(report);
        }
        let Some(event) = source.next() else {
            report.cancelled = cancel.cancelled();
            return Ok(report);
        };
        let event = event.map_err(|e| Failure {
            report: report.clone(),
            cause: Cause::Source(e),
        })?;
        if cancel.cancelled() {
            report.cancelled = true;
            return Ok(report);
        }
        let planned = planner.deadline(&event).map_err(|e| Failure {
            report: report.clone(),
            cause: Cause::Source(e),
        })?;
        let Some(lateness) = report
            .wait(clock, planned.delay_ns, cancel, |c, d, token| {
                c.wait_until(d, token)
            })
            .map_err(|e| Failure {
                report: report.clone(),
                cause: Cause::Source(e),
            })?
        else {
            return Ok(report);
        };
        send(&event).map_err(|e| Failure {
            report: report.clone(),
            cause: Cause::Send(e),
        })?;
        report
            .sent(
                lateness,
                planned.rounding_error_ns.numerator() != 0,
                &mut histogram,
            )
            .map_err(|error| Failure {
                report: report.clone(),
                cause: Cause::Source(error),
            })?;
    }
}
