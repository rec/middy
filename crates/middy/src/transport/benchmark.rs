//! Experimental one-to-one relay restricted to paired benchmark ports.
mod execution;
mod route;

use super::{native, Encoding, Error, Input, InputOptions, Output, OutputOptions, Port, Result};
use crate::routing::{Report, Route, RouteReport};
use execution::Execution;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

fn endpoint(ports: Vec<Port>, name: &str) -> Result<Port> {
    let mut matching = ports.into_iter().filter(|p| p.name() == name);
    match (matching.next(), matching.next()) {
        (Some(port), None) => Ok(port),
        _ => Err(Error::Invalid(format!(
            "Expected one benchmark port named {name}"
        ))),
    }
}

fn pair(source: &str, destination: &str) -> bool {
    source
        .strip_prefix("middy-bench-")
        .and_then(|s| s.strip_suffix("-source"))
        .and_then(|s| s.split_once('-'))
        .is_some_and(|(pid, tick)| {
            pid.parse::<u32>().is_ok()
                && tick.parse::<u64>().is_ok()
                && destination == format!("middy-bench-{pid}-{tick}-destination")
        })
}

#[derive(Default)]
struct State {
    output: Mutex<crate::output::OutputState>,
    active: AtomicBool,
    received: AtomicU64,
    filtered: AtomicU64,
    attempts: AtomicU64,
    confirmed: AtomicU64,
    capacity_rejections: AtomicU64,
    rejection: OnceLock<Error>,
    failure: OnceLock<Error>,
}

impl State {
    // Stop taking input but let the worker finish the prefix already queued.
    fn reject(&self, cause: Error) {
        self.active.store(false, Ordering::Release);
        if cause == Error::Busy {
            self.capacity_rejections.fetch_add(1, Ordering::Relaxed);
        }
        let _ = self.rejection.set(cause);
    }

    fn fail(&self, cause: Error) {
        let _ = self.failure.set(cause);
    }

    fn send(&self, bytes: &[u8], send: impl FnOnce(&[u8]) -> Option<Result<()>>) {
        // Only the consumer accesses tracking until it has drained and joined.
        let Ok(mut output) = self.output.try_lock() else {
            self.fail(Error::Worker("Relay output state unavailable".into()));
            return;
        };
        if let Err(e) = output.check_packets(std::iter::once(bytes)) {
            self.fail(Error::Invalid(e.to_string()));
            return;
        }
        // There is one consumer. A failed native call can have delivered its
        // message, so keep its zero-based ID and never retry it.
        self.attempts.fetch_add(1, Ordering::Relaxed);
        match native::relay_send(|| send(bytes)) {
            Some(Ok(())) => {
                self.confirmed.fetch_add(1, Ordering::Relaxed);
                if let Err(e) = output.feed(bytes) {
                    self.fail(Error::Invalid(e.to_string()));
                }
            }
            Some(Err(e)) => self.fail(e),
            None => {
                self.attempts.fetch_sub(1, Ordering::Relaxed);
                self.capacity_rejections.fetch_add(1, Ordering::Relaxed);
                self.fail(Error::Busy);
            }
        }
    }

    fn report(&self, destination: String) -> Report {
        let received = self.received.load(Ordering::Relaxed);
        let filtered = self.filtered.load(Ordering::Relaxed);
        let admitted = self.attempts.load(Ordering::Relaxed);
        let confirmed = self.confirmed.load(Ordering::Relaxed);
        let uncertain = admitted > confirmed;
        let capacity_rejections = self.capacity_rejections.load(Ordering::Relaxed);
        let dropped = received - filtered - confirmed - capacity_rejections;
        let mut report = Report {
            received,
            filtered,
            admitted,
            confirmed,
            dropped,
            capacity_rejections,
            stopped: true,
            reason: self
                .failure
                .get()
                .or_else(|| self.rejection.get())
                .map(Error::to_string),
            uncertain_delivery: uncertain.then_some(confirmed),
            uncertain_route: uncertain.then(|| "relay".into()),
            uncertain_destination: uncertain.then_some(destination),
            batch_stats: (
                admitted,
                usize::from(admitted > 0),
                usize::from(admitted > 0),
            ),
            ..Default::default()
        };
        report.routes.insert(
            "relay".into(),
            RouteReport {
                admitted,
                confirmed,
                capacity_rejections,
                dropped,
                replayed: 0,
            },
        );
        report
    }
}

/// Open the private benchmark relay. Finishing seals input at the native
/// recording boundary, drains accepted work and closes the dedicated output.
pub fn callback_relay(
    source: &str,
    destination: &str,
    limit: usize,
    force_worker: bool,
    channel: Option<u8>,
    target: Option<u8>,
    include_system: bool,
) -> Result<impl FnOnce() -> Result<Report>> {
    if !pair(source, destination) || limit == 0 {
        return Err(Error::Invalid(
            "Expected paired benchmark endpoints and a positive message limit".into(),
        ));
    }
    let route = Route::new("relay", source, destination)
        .and_then(|route| route.with_channel(channel))
        .and_then(|route| route.with_to_channel(target))
        .map(|route| route.with_include_system(Some(include_system)))
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let backend = super::default_backend(Encoding::Midi1Bytes);
    let input = Input::new(InputOptions::default())?;
    let output = Output::new(OutputOptions::default())?;
    let src = endpoint(input.ports()?, source)?;
    let dst = endpoint(output.ports()?, destination)?;
    let destination = destination.to_owned();
    let output = output.open(Some(dst), "", true)?;
    let sender = output
        .direct
        .clone()
        .ok_or_else(|| Error::Capability("No direct sender".into()))?;
    let state = Arc::new(State::default());
    let consumer = state.clone();
    let execution = Execution::new(backend, force_worker, move |item| {
        if consumer.failure.get().is_some() {
            return;
        }
        match route.encode_relay(item) {
            Ok(Some(bytes)) => consumer.send(&bytes, |b| sender.try_send(b)),
            Ok(None) => {
                consumer.filtered.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => consumer.fail(e),
        }
    })?;
    let execution = Arc::new(Mutex::new(Some(execution)));
    let callback = execution.clone();
    let ingress = state.clone();
    let input = input.connect_typed(&src, source.into(), 1 << 20, move |item| {
        if !ingress.active.load(Ordering::Acquire) || ingress.failure.get().is_some() {
            return;
        }
        // A finite input budget bounds even asynchronous feedback loops.
        if ingress.received.fetch_add(1, Ordering::Relaxed) >= limit as u64 {
            ingress.reject(Error::Invalid("Benchmark message limit exceeded".into()));
            return;
        }
        let Ok(mut slot) = callback.try_lock() else {
            ingress.reject(Error::Busy);
            return;
        };
        if let Some(execution) = slot.as_mut() {
            if let Err(e) = execution.submit(item) {
                ingress.reject(e);
            }
        }
    })?;
    input.receiver.enable_benchmark_relay();
    state.active.store(true, Ordering::Release);
    let diagnostics = input.diagnostics();
    Ok(move || {
        let (seal, sealed) = mpsc::channel();
        let boundary = state.clone();
        diagnostics.recording_cutoff(move |lost| {
            boundary.active.store(false, Ordering::Release);
            let _ = seal.send(lost);
        });
        let lost = sealed.recv().map_err(|_| Error::Closed)?;
        let closed = input.close();
        let task = execution
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
            .expect("single finish");
        if let Err(e) = task.finish() {
            state.fail(e);
        }
        if diagnostics.callback_panicked() {
            state.fail(Error::Worker("Relay callback panicked".into()));
        }
        if lost != 0 || diagnostics.dropped_packets() != 0 {
            state.fail(Error::Native("Lost relay input".into()));
        }
        if let Err(e) = closed {
            state.fail(e);
        }
        let tracked = std::mem::take(&mut *state.output.lock().unwrap_or_else(|p| p.into_inner()));
        for packet in tracked.cleanup() {
            if let Err(e) = output.send(&packet) {
                state.fail(e);
                if output.worker_failure().is_some() {
                    break;
                }
            }
        }
        if let Err(e) = output.close() {
            state.fail(e);
        }
        Ok(state.report(destination))
    })
}

#[test]
fn contention_never_retries_or_marks_delivery_uncertain() {
    let state = State::default();
    state.received.store(1, Ordering::Relaxed);
    state.send(&[0xf8], |_| None);
    let report = state.report("test".into());
    assert_eq!(report.capacity_rejections, 1);
    assert_eq!(report.uncertain_delivery, None);
    assert_eq!(report.batch_stats.0, 0);
}

#[test]
fn only_matching_instrument_endpoints_are_allowed() {
    let source = "middy-bench-15-123-source";
    assert!(pair(source, "middy-bench-15-123-destination"));
    assert!(!pair(source, "middy-bench-16-123-destination"));
    assert!(!pair(source, source));
    assert!(!pair("device-source", "device-destination"));
}
