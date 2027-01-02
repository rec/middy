use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

#[path = "routing_qos.rs"]
pub(crate) mod qos;

const STAGES: usize = 7;
const MAX_SAMPLES: usize = 16_384;
static TRACE: OnceLock<Trace> = OnceLock::new();

thread_local! {
    static CALLBACK_TICK: Cell<u64> = const { Cell::new(0) };
}

/// Prepare a single process-wide capture before starting the trial.
pub fn start(count: usize) -> bool {
    (1..=MAX_SAMPLES).contains(&count)
        && TRACE.get().is_none()
        && TRACE.set(Trace::new(count)).is_ok()
}

/// Return callback, decode, queue, dequeue, dispatch, submit and native send
/// columns in host nanoseconds after all deliveries have drained.
pub fn finish() -> Option<Vec<Vec<u64>>> {
    let trace = TRACE.get()?;
    if !trace.active.swap(false, Ordering::AcqRel) {
        return None;
    }
    let mut timebase = Timebase { numer: 0, denom: 0 };
    // SAFETY: the OS writes to an initialized two-field structure.
    if unsafe { mach_timebase_info(&mut timebase) } != 0
        || timebase.numer == 0
        || timebase.denom == 0
    {
        return None;
    }
    trace.samples(&timebase)
}

pub(crate) struct Callback(u64);

impl Drop for Callback {
    fn drop(&mut self) {
        CALLBACK_TICK.set(self.0);
    }
}

pub(crate) fn callback() -> Option<Callback> {
    active().map(|_| Callback(CALLBACK_TICK.replace(now())))
}

/// Associate the raw callback time and decode completion with its messages.
pub fn decoded(count: usize) {
    if let Some(trace) = active() {
        let tick = now();
        trace.columns[0].record(CALLBACK_TICK.get(), count);
        trace.columns[1].record(tick, count);
    }
}

pub(crate) fn queued(count: usize) {
    record(2, count);
}

pub(crate) fn dequeued() {
    record(3, 1);
}

pub(crate) fn dispatch(count: usize) {
    record(4, count);
}

pub(crate) fn submit(count: usize) {
    record(5, count);
}

pub(crate) fn native() {
    record(6, 1);
}

pub(crate) fn native_direct() {
    if let Some(trace) = active() {
        trace.direct.fetch_add(1, Ordering::Relaxed);
        trace.columns[6].record(now(), 1);
    }
}

#[doc(hidden)]
pub fn direct_count() -> usize {
    TRACE
        .get()
        .map_or(0, |trace| trace.direct.load(Ordering::Acquire))
}

fn record(stage: usize, count: usize) {
    if count != 0 {
        if let Some(trace) = active() {
            trace.columns[stage].record(now(), count);
        }
    }
}

#[doc(hidden)]
pub fn tracing() -> bool {
    active().is_some()
}

fn active() -> Option<&'static Trace> {
    TRACE.get().filter(|t| t.active.load(Ordering::Acquire))
}

fn now() -> u64 {
    // SAFETY: the host clock takes no arguments.
    unsafe { mach_absolute_time() }
}

struct Trace {
    active: AtomicBool,
    direct: AtomicUsize,
    columns: [Column; STAGES],
    count: usize,
}

impl Trace {
    fn new(count: usize) -> Self {
        Self {
            active: AtomicBool::new(true),
            direct: AtomicUsize::new(0),
            columns: std::array::from_fn(|_| Column {
                next: AtomicUsize::new(0),
                ticks: (0..count).map(|_| AtomicU64::new(0)).collect(),
            }),
            count,
        }
    }

    fn samples(&self, timebase: &Timebase) -> Option<Vec<Vec<u64>>> {
        if self
            .columns
            .iter()
            .any(|c| c.next.load(Ordering::Acquire) != self.count)
        {
            return None;
        }
        let mut previous = vec![0; self.count];
        self.columns
            .iter()
            .map(|column| {
                column
                    .ticks
                    .iter()
                    .zip(&mut previous)
                    .map(|(slot, previous)| {
                        let ticks = slot.load(Ordering::Acquire);
                        if ticks == 0 || ticks < *previous {
                            return None;
                        }
                        *previous = ticks;
                        let ns = u128::from(ticks) * u128::from(timebase.numer)
                            / u128::from(timebase.denom);
                        ns.try_into().ok()
                    })
                    .collect()
            })
            .collect()
    }
}

struct Column {
    next: AtomicUsize,
    ticks: Box<[AtomicU64]>,
}

impl Column {
    fn record(&self, tick: u64, count: usize) {
        let start = self.next.fetch_add(count, Ordering::Relaxed);
        let end = start.saturating_add(count).min(self.ticks.len());
        if let Some(slots) = self.ticks.get(start..end) {
            for slot in slots {
                slot.store(tick, Ordering::Release);
            }
        }
    }
}

#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}

extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMEBASE: Timebase = Timebase { numer: 5, denom: 2 };

    #[test]
    fn packed_callback_and_batch_submission_preserve_per_message_native_times() {
        let trace = Trace::new(16);
        for (stage, column) in trace.columns[..6].iter().enumerate() {
            column.record(2 * (stage as u64 + 1), 16);
        }
        for index in 0..16 {
            trace.columns[6].record(14 + 2 * index, 1);
        }
        let mut columns: Vec<Vec<u64>> = (1..=6).map(|stage| vec![5 * stage; 16]).collect();
        columns.push((0..16).map(|index| 35 + 5 * index).collect());
        assert_eq!(trace.samples(&TIMEBASE), Some(columns));
    }

    #[test]
    fn missing_extra_and_out_of_order_stages_invalidate_the_capture() {
        let trace = Trace::new(1);
        assert_eq!(trace.samples(&TIMEBASE), None);
        for column in &trace.columns {
            column.record(2, 1);
        }
        trace.columns[0].ticks[0].store(3, Ordering::Relaxed);
        assert_eq!(trace.samples(&TIMEBASE), None);
        trace.columns[0].ticks[0].store(2, Ordering::Relaxed);
        assert!(trace.samples(&TIMEBASE).is_some());
        trace.columns[0].record(4, 1);
        assert_eq!(trace.samples(&TIMEBASE), None);
    }
}
