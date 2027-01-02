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
#[doc = events_doc!(ClockMapping)]
pub struct Mapping {
    #[doc = events_doc!(source)]
    pub source: Clock,
    #[doc = events_doc!(target)]
    pub target: Clock,
    #[doc = events_doc!(rate)]
    pub rate: Rational,
    #[doc = events_doc!(offset)]
    pub offset: Rational,
    #[doc = events_doc!(uncertainty)]
    pub uncertainty: Option<Rational>,
}
impl Mapping {
    #[doc = events_doc!(ClockMapping.new)]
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
    #[doc = events_doc!(map)]
    pub fn map(&self, t: &Timestamp) -> io::Result<Rational> {
        if t.clock != self.source {
            return Err(invalid(0, "mapping source clock differs"));
        }
        t.seconds()?
            .multiply(self.rate.numerator(), self.rate.denominator())?
            .checked_add(self.offset)
    }
}
#[doc = events_doc!(PlaybackPlan)]
pub struct Planner {
    clock: Clock,
    mappings: Vec<Mapping>,
    origin: Rational,
    last: Option<Rational>,
    allow_rounding: bool,
}
// Both send implementations infer timing from the first playable item,
// skipping metadata. The mode lasts only for the current source.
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
#[doc = events_doc!(PlannedEvent)]
pub struct Planned {
    #[doc = events_doc!(delay_ns)]
    pub delay_ns: u64,
    #[doc = events_doc!(rounding_error_ns)]
    pub rounding_error_ns: Rational,
}
impl Planner {
    #[doc = events_doc!(PlaybackPlan.new)]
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
    #[doc = events_doc!(deadline)]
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
#[doc = events_doc!(Cancellation)]
pub struct Cancellation {
    state: Arc<(Mutex<bool>, Condvar)>,
}
impl Cancellation {
    #[doc = events_doc!(Cancellation.cancel)]
    pub fn cancel(&self) {
        let mut s = self.state.0.lock().unwrap_or_else(|p| p.into_inner());
        *s = true;
        self.state.1.notify_all();
    }
    #[doc = events_doc!(Cancellation.cancelled)]
    pub fn cancelled(&self) -> bool {
        *self.state.0.lock().unwrap_or_else(|p| p.into_inner())
    }
    #[doc = events_doc!(Cancellation.wait_for)]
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
#[doc = events_doc!(PlaybackClock)]
pub trait PlaybackClock {
    #[doc = events_doc!(now_ns)]
    fn now_ns(&mut self) -> u64;
    #[doc = events_doc!(wait_until)]
    fn wait_until(&mut self, deadline_ns: u64, cancel: &Cancellation) -> io::Result<bool>;
}
#[doc = events_doc!(MonotonicClock)]
#[derive(Clone)]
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
impl MonotonicClock {
    #[doc(hidden)]
    pub fn at_ns(&self, instant: Instant) -> u64 {
        instant
            .saturating_duration_since(self.origin)
            .as_nanos()
            .min(u128::from(u64::MAX)) as u64
    }
}
impl PlaybackClock for MonotonicClock {
    fn now_ns(&mut self) -> u64 {
        self.at_ns(Instant::now())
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
#[doc = events_doc!(PlaybackReport)]
pub struct Report {
    #[doc = events_doc!(sent_events)]
    pub sent_events: u64,
    #[doc = events_doc!(buffered_events)]
    pub buffered_events: u64,
    #[doc = events_doc!(dropped_events)]
    pub dropped_events: u64,
    #[doc = events_doc!(uncertain_events)]
    pub uncertain_events: u64,
    #[doc = fields_doc!(cancelled)]
    pub cancelled: bool,
    #[doc = events_doc!(max_lateness_ns)]
    pub max_lateness_ns: u64,
    #[doc = events_doc!(rounded_events)]
    pub rounded_events: u64,
    #[doc = events_doc!(lateness)]
    pub lateness: Option<Box<crate::metrics::Distribution>>,
}
impl Report {
    #[doc(hidden)]
    pub fn delivery(
        &mut self,
        outcome: crate::output::DeliveryOutcome,
        lateness: u64,
        histogram: &mut Option<crate::metrics::Histogram>,
    ) -> io::Result<()> {
        use crate::output::DeliveryOutcome;
        let count = match outcome {
            DeliveryOutcome::Sent => return self.sent(lateness, false, histogram),
            DeliveryOutcome::Buffered => &mut self.buffered_events,
            DeliveryOutcome::Dropped => &mut self.dropped_events,
            DeliveryOutcome::Uncertain => &mut self.uncertain_events,
        };
        *count = count
            .checked_add(1)
            .ok_or_else(|| invalid(0, "playback event count exhausted"))?;
        Ok(())
    }

    // The Python binding supplies an interruptible wait for signal handling.
    // Playback owns cancellation and lateness accounting for Rust callers.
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
    // Rust and Python playback share this bookkeeping. Only the playback
    // loop knows which sends succeeded and owns the matching histogram.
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
#[doc = events_doc!(PlaybackCause)]
pub enum Cause<E> {
    #[doc = events_doc!(Source)]
    Source(io::Error),
    #[doc = events_doc!(Send)]
    Send(E),
    #[doc = events_doc!(Cleanup)]
    Cleanup {
        #[doc = events_doc!(error)]
        error: E,
        #[doc = events_doc!(trigger)]
        trigger: Option<Box<Cause<E>>>,
    },
}
#[derive(Debug)]
#[doc = events_doc!(PlaybackError)]
pub struct Failure<E> {
    #[doc = events_doc!(report)]
    pub report: Report,
    #[doc = fields_doc!(cause)]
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
#[doc = events_doc!(play)]
pub fn play<E>(
    mut source: impl Iterator<Item = io::Result<Payload>>,
    mut planner: Planner,
    clock: &mut impl PlaybackClock,
    cancel: &Cancellation,
    mut send: impl FnMut(&Payload) -> Result<(), E>,
    collect_metrics: bool,
) -> Result<Report, Failure<E>> {
    let start = clock.now_ns();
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
        let deadline = start.checked_add(planned.delay_ns).ok_or_else(|| Failure {
            report: report.clone(),
            cause: Cause::Source(invalid(0, "playback deadline exceeds clock range")),
        })?;
        let Some(lateness) = report
            .wait(clock, deadline, cancel, |c, d, token| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::DeliveryOutcome;

    #[test]
    fn recovery_outcomes_exclude_unconfirmed_events_from_lateness() {
        let mut report = Report::default();
        let mut histogram = Some(crate::metrics::Histogram::default());
        for outcome in [
            DeliveryOutcome::Buffered,
            DeliveryOutcome::Dropped,
            DeliveryOutcome::Uncertain,
        ] {
            report.delivery(outcome, 100, &mut histogram).unwrap();
        }
        assert_eq!(report.sent_events, 0);
        assert_eq!(report.buffered_events, 1);
        assert_eq!(report.dropped_events, 1);
        assert_eq!(report.uncertain_events, 1);
        assert_eq!(report.max_lateness_ns, 0);
        assert_eq!(histogram.as_ref().unwrap().snapshot().count(), 0);

        report
            .delivery(DeliveryOutcome::Sent, 10, &mut histogram)
            .unwrap();
        assert_eq!(report.sent_events, 1);
        assert_eq!(report.max_lateness_ns, 10);
        assert_eq!(report.lateness.unwrap().count(), 1);
    }
}
