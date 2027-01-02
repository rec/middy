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
    static FIRST_DEQUEUE: Cell<Option<ThreadTime>> = const { Cell::new(None) };
    static SUBMIT: Cell<Option<ThreadTime>> = const { Cell::new(None) };
}

/// Prepare a single process-wide capture before starting the trial.
pub fn start(count: usize) -> bool {
    start_with_thread_cpu(count, false)
}

/// Prepare a capture with optional routing-thread CPU samples.
#[doc(hidden)]
pub fn start_with_thread_cpu(count: usize, thread_cpu: bool) -> bool {
    (1..=MAX_SAMPLES).contains(&count)
        && TRACE.get().is_none()
        && TRACE.set(Trace::new(count, thread_cpu)).is_ok()
}

/// Return callback, decode, queue, dequeue, dispatch, submit and native send
/// columns in host nanoseconds after all deliveries have drained.
pub fn finish() -> Option<Vec<Vec<u64>>> {
    let trace = TRACE.get()?;
    if !trace.active.swap(false, Ordering::AcqRel) {
        return None;
    }
    trace.samples(&Timebase::current()?)
}

/// Return the completed routing dispatch intervals in host nanoseconds.
#[doc(hidden)]
pub fn send_intervals() -> Option<Vec<(u64, u64)>> {
    let trace = TRACE.get()?;
    if trace.active.load(Ordering::Acquire) {
        return None;
    }
    trace.send_intervals(&Timebase::current()?)
}

/// Return dequeue, dispatch, submit and send-end wall and thread CPU times.
#[doc(hidden)]
pub fn thread_cpu_samples() -> Option<Vec<[u64; 8]>> {
    let trace = TRACE.get()?;
    if trace.active.load(Ordering::Acquire) {
        return None;
    }
    trace.thread_cpu_samples(&Timebase::current()?)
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
    if let Some(trace) = active() {
        let tick = now();
        if trace.thread_cpu.is_some() && FIRST_DEQUEUE.get().is_none() {
            FIRST_DEQUEUE.set(Some(ThreadTime::capture(tick)));
        }
        trace.columns[3].record(tick, 1);
    }
}

pub(crate) struct Dispatch {
    tick: u64,
    interval: &'static (AtomicU64, AtomicU64),
    thread_cpu: Option<DispatchCpu>,
}

struct DispatchCpu {
    slot: &'static OnceLock<[ThreadTime; 4]>,
    first_dequeue: Option<ThreadTime>,
    dispatch: ThreadTime,
}

impl Drop for Dispatch {
    fn drop(&mut self) {
        let end = now();
        if let Some(cpu) = &self.thread_cpu {
            let send_end = ThreadTime::capture(end);
            if let (Some(first), Some(submit)) = (cpu.first_dequeue, SUBMIT.take()) {
                let _ = cpu.slot.set([first, cpu.dispatch, submit, send_end]);
            }
        }
        self.interval.0.store(self.tick, Ordering::Release);
        self.interval.1.store(end, Ordering::Release);
    }
}

pub(crate) fn dispatch(count: usize) -> Option<Dispatch> {
    let trace = active()?;
    let tick = now();
    let cpu_time = trace
        .thread_cpu
        .as_ref()
        .map(|slots| (slots, ThreadTime::capture(tick)));
    trace.columns[4].record(tick, count);
    let index = trace.next_dispatch.fetch_add(1, Ordering::Relaxed);
    let interval = trace.dispatches.get(index)?;
    let thread_cpu = cpu_time.and_then(|(slots, dispatch)| {
        SUBMIT.set(None);
        Some(DispatchCpu {
            slot: slots.get(index)?,
            first_dequeue: FIRST_DEQUEUE.take(),
            dispatch,
        })
    });
    Some(Dispatch {
        tick: now(),
        interval,
        thread_cpu,
    })
}

pub(crate) fn submit(count: usize) {
    if count != 0 {
        if let Some(trace) = active() {
            let tick = now();
            if trace.thread_cpu.is_some() && SUBMIT.get().is_none() {
                SUBMIT.set(Some(ThreadTime::capture(tick)));
            }
            trace.columns[5].record(tick, count);
        }
    }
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

#[derive(Clone, Copy)]
struct ThreadTime {
    wall_ticks: u64,
    cpu_ns: u64,
}

impl ThreadTime {
    fn capture(wall_ticks: u64) -> Self {
        // Darwin's time.h defines CLOCK_THREAD_CPUTIME_ID as clockid_t value 16.
        const CLOCK_THREAD_CPUTIME_ID: u32 = 16;
        // SAFETY: this clock ID reads the calling thread's accumulated CPU time.
        let cpu_ns = unsafe { clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) };
        Self { wall_ticks, cpu_ns }
    }
}

struct Trace {
    active: AtomicBool,
    direct: AtomicUsize,
    columns: [Column; STAGES],
    next_dispatch: AtomicUsize,
    dispatches: Box<[(AtomicU64, AtomicU64)]>,
    thread_cpu: Option<Box<[OnceLock<[ThreadTime; 4]>]>>,
    count: usize,
}

impl Trace {
    fn new(count: usize, thread_cpu: bool) -> Self {
        Self {
            active: AtomicBool::new(true),
            direct: AtomicUsize::new(0),
            columns: std::array::from_fn(|_| Column {
                next: AtomicUsize::new(0),
                ticks: (0..count).map(|_| AtomicU64::new(0)).collect(),
            }),
            next_dispatch: AtomicUsize::new(0),
            dispatches: (0..count)
                .map(|_| (AtomicU64::new(0), AtomicU64::new(0)))
                .collect(),
            thread_cpu: thread_cpu.then(|| (0..count).map(|_| OnceLock::new()).collect()),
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
                        timebase.ns(ticks)
                    })
                    .collect()
            })
            .collect()
    }

    fn send_intervals(&self, timebase: &Timebase) -> Option<Vec<(u64, u64)>> {
        let count = self.next_dispatch.load(Ordering::Acquire);
        let mut previous_end = 0;
        self.dispatches
            .get(..count)?
            .iter()
            .map(|(start, end)| {
                let start = start.load(Ordering::Acquire);
                let end = end.load(Ordering::Acquire);
                if start == 0 || start < previous_end || end < start {
                    return None;
                }
                previous_end = end;
                Some((timebase.ns(start)?, timebase.ns(end)?))
            })
            .collect()
    }

    fn thread_cpu_samples(&self, timebase: &Timebase) -> Option<Vec<[u64; 8]>> {
        let count = self.next_dispatch.load(Ordering::Acquire);
        self.thread_cpu
            .as_ref()?
            .get(..count)?
            .iter()
            .map(|slot| {
                let stages = slot.get()?;
                let mut sample = [0; 8];
                for (i, stage) in stages.iter().enumerate() {
                    if stage.wall_ticks == 0
                        || (i > 0
                            && (stage.wall_ticks < stages[i - 1].wall_ticks
                                || stage.cpu_ns < stages[i - 1].cpu_ns))
                    {
                        return None;
                    }
                    sample[2 * i] = timebase.ns(stage.wall_ticks)?;
                    sample[2 * i + 1] = stage.cpu_ns;
                }
                (stages[3].cpu_ns != 0).then_some(sample)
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

impl Timebase {
    fn current() -> Option<Self> {
        let mut timebase = Self { numer: 0, denom: 0 };
        // SAFETY: the OS writes to an initialized two-field structure.
        let status = unsafe { mach_timebase_info(&mut timebase) };
        (status == 0 && timebase.numer != 0 && timebase.denom != 0).then_some(timebase)
    }

    fn ns(&self, ticks: u64) -> Option<u64> {
        let ns = u128::from(ticks) * u128::from(self.numer) / u128::from(self.denom);
        ns.try_into().ok()
    }
}

extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
    fn clock_gettime_nsec_np(clock_id: u32) -> u64;
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMEBASE: Timebase = Timebase { numer: 5, denom: 2 };

    #[test]
    fn packed_callback_and_batch_submission_preserve_per_message_native_times() {
        let trace = Trace::new(16, false);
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
        let trace = Trace::new(1, false);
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

    #[test]
    fn dispatch_intervals_require_completion_and_do_not_overlap() {
        let trace = Trace::new(4, false);
        assert_eq!(trace.send_intervals(&TIMEBASE), Some(vec![]));
        trace.next_dispatch.store(2, Ordering::Relaxed);
        trace.dispatches[0].0.store(2, Ordering::Relaxed);
        trace.dispatches[0].1.store(4, Ordering::Relaxed);
        trace.dispatches[1].0.store(4, Ordering::Relaxed);
        assert_eq!(trace.send_intervals(&TIMEBASE), None);
        trace.dispatches[1].1.store(8, Ordering::Relaxed);
        assert_eq!(
            trace.send_intervals(&TIMEBASE),
            Some(vec![(5, 10), (10, 20)])
        );
        trace.dispatches[1].0.store(3, Ordering::Relaxed);
        assert_eq!(trace.send_intervals(&TIMEBASE), None);
        trace.next_dispatch.store(5, Ordering::Relaxed);
        assert_eq!(trace.send_intervals(&TIMEBASE), None);
    }

    #[test]
    fn thread_cpu_samples_require_opt_in_and_completed_ordered_stages() {
        assert_eq!(Trace::new(1, false).thread_cpu_samples(&TIMEBASE), None);
        let trace = Trace::new(16, true);
        trace.next_dispatch.store(1, Ordering::Relaxed);
        assert_eq!(trace.thread_cpu_samples(&TIMEBASE), None);
        let stages = std::array::from_fn(|i| ThreadTime {
            wall_ticks: 2 * (i as u64 + 1),
            cpu_ns: 7 + i as u64,
        });
        let slots = trace.thread_cpu.as_ref().unwrap();
        assert!(slots[0].set(stages).is_ok());
        assert_eq!(
            trace.thread_cpu_samples(&TIMEBASE),
            Some(vec![[5, 7, 10, 8, 15, 9, 20, 10]])
        );
        trace.next_dispatch.store(2, Ordering::Relaxed);
        let mut unordered = stages;
        unordered[3].cpu_ns = 8;
        assert!(slots[1].set(unordered).is_ok());
        assert_eq!(trace.thread_cpu_samples(&TIMEBASE), None);
    }

    #[test]
    fn thread_cpu_samples_match_the_wall_stages_for_each_batch() {
        assert!(start_with_thread_cpu(4, true));
        assert_eq!(thread_cpu_samples(), None);
        for _ in 0..2 {
            {
                let _callback = callback().unwrap();
                decoded(2);
                queued(2);
            }
            dequeued();
            dequeued();
            let dispatch = dispatch(2);
            submit(2);
            native();
            native();
            drop(dispatch);
        }
        let wall = finish().unwrap();
        let cpu = thread_cpu_samples().unwrap();
        let intervals = send_intervals().unwrap();
        assert_eq!(wall.len(), 7);
        assert_eq!(cpu.len(), 2);
        for (i, sample) in cpu.iter().enumerate() {
            assert_eq!(sample[0], wall[3][2 * i]);
            assert_eq!(sample[2], wall[4][2 * i]);
            assert_eq!(sample[4], wall[5][2 * i]);
            assert_eq!(sample[6], intervals[i].1);
            assert!(sample[7] != 0 && sample[7] >= sample[5]);
        }
    }
}
