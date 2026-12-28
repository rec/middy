//! Bounded receive forwarding, including the packet currently being delivered.
use super::*;
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, AtomicU64},
    Condvar,
};

struct Event {
    sequence: u64,
    timestamp: Option<i64>,
    packet: Packet,
    reservation: Option<super::super::ingress::Reservation>,
}
struct State {
    pending: VecDeque<Event>,
    bytes: usize,
    count: usize,
}
pub(super) struct Delivery {
    pub generation: u64,
    state: Mutex<State>,
    changed: Condvar,
    limits: ReceiveLimits,
    retired: AtomicBool,
    local: AtomicU64,
    remote: AtomicU64,
    receiver: Option<Arc<Receiver>>,
    thread: Mutex<Option<thread::JoinHandle<()>>>,
}
impl Delivery {
    pub fn parent(
        receiver: Arc<Receiver>,
        limits: ReceiveLimits,
        generation: u64,
    ) -> Result<Arc<Self>> {
        let delivered = Arc::clone(&receiver);
        Self::start(limits, generation, Some(receiver), move |event, _| {
            if let Some(event) = event {
                delivered.deliver(
                    event.sequence,
                    event.timestamp,
                    event.packet,
                    event.reservation.expect("forwarded packet reservation"),
                );
            }
            Ok(())
        })
    }
    pub fn child(
        sender: Arc<Mutex<Box<dyn Write + Send>>>,
        limits: ReceiveLimits,
        generation: u64,
        diagnostics: Arc<Mutex<Option<super::super::InputDiagnostics>>>,
    ) -> Result<Arc<Self>> {
        let weak: Arc<Mutex<Weak<Self>>> = Arc::new(Mutex::new(Weak::new()));
        let own = Arc::clone(&weak);
        let mut reported = None;
        let delivery = Self::start(limits, generation, None, move |event, dropped| {
            let diagnostics = diagnostics
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            let native = diagnostics
                .as_ref()
                .map_or(0, super::super::InputDiagnostics::dropped_packets);
            let dropped = dropped.saturating_add(native);
            if let Some(error) = diagnostics
                .as_ref()
                .and_then(super::super::InputDiagnostics::worker_failure)
            {
                let mut stream = sender.lock().unwrap_or_else(|p| p.into_inner());
                let value = Value::Tuple(vec![
                    text("error"),
                    Value::Tuple(vec![
                        error_value(&error),
                        Value::Bool(true),
                        integer(dropped),
                    ]),
                ]);
                wire::write(&mut *stream, &value)
                    .and_then(|_| stream.flush())
                    .map_err(worker_error)?;
                return Err(error);
            }
            if event.is_none() && reported == Some(dropped) {
                return Ok(());
            }
            reported = Some(dropped);
            let value = if let Some(event) = event {
                Value::Tuple(vec![
                    text("message"),
                    Value::Tuple(vec![
                        integer(generation),
                        integer(event.sequence),
                        event.timestamp.map_or(Value::Null, integer),
                        packet_value(&event.packet),
                        integer(dropped),
                    ]),
                ])
            } else {
                Value::Tuple(vec![
                    text("dropped"),
                    Value::Tuple(vec![integer(generation), integer(dropped)]),
                ])
            };
            let mut stream = sender.lock().unwrap_or_else(|p| p.into_inner());
            let result = wire::write(&mut *stream, &value)
                .and_then(|_| stream.flush())
                .map_err(worker_error);
            if result.is_err() {
                if let Some(delivery) = own.lock().unwrap_or_else(|p| p.into_inner()).upgrade() {
                    delivery.retire();
                }
            }
            result
        })?;
        *weak.lock().unwrap_or_else(|p| p.into_inner()) = Arc::downgrade(&delivery);
        Ok(delivery)
    }
    fn start(
        limits: ReceiveLimits,
        generation: u64,
        receiver: Option<Arc<Receiver>>,
        mut send: impl FnMut(Option<Event>, u64) -> Result<()> + Send + 'static,
    ) -> Result<Arc<Self>> {
        let delivery = Arc::new(Self {
            generation,
            state: Mutex::new(State {
                pending: VecDeque::new(),
                bytes: 0,
                count: 0,
            }),
            changed: Condvar::new(),
            limits,
            retired: AtomicBool::new(false),
            local: AtomicU64::new(0),
            remote: AtomicU64::new(0),
            receiver,
            thread: Mutex::new(None),
        });
        let own = Arc::clone(&delivery);
        let thread = thread::Builder::new()
            .name("middy worker delivery".into())
            .spawn(move || loop {
                let mut state = own.state.lock().unwrap_or_else(|p| p.into_inner());
                if state.pending.is_empty() && !own.retired.load(Ordering::Acquire) {
                    state = own
                        .changed
                        .wait_timeout(state, Duration::from_millis(100))
                        .unwrap_or_else(|p| p.into_inner())
                        .0;
                }
                if own.retired.load(Ordering::Acquire) {
                    return;
                }
                let event = state.pending.pop_front();
                drop(state);
                let size = event.as_ref().map(|e| packet_size(&e.packet));
                if send(event, own.dropped()).is_err() {
                    own.retire();
                    return;
                }
                if let Some(size) = size {
                    let mut state = own.state.lock().unwrap_or_else(|p| p.into_inner());
                    state.bytes -= size;
                    state.count -= 1;
                }
            })
            .map_err(worker_error)?;
        *delivery.thread.lock().unwrap_or_else(|p| p.into_inner()) = Some(thread);
        Ok(delivery)
    }
    pub fn push(&self, sequence: u64, timestamp: Option<i64>, packet: Packet, dropped: u64) {
        if let Some(receiver) = &self.receiver {
            receiver.observe_forwarded_packet();
        }
        let size = packet_size(&packet);
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        // A forwarded packet and its loss update belong to the same cutoff.
        let lost = dropped.saturating_sub(self.remote.fetch_max(dropped, Ordering::Relaxed));
        if self.retired.load(Ordering::Acquire)
            || state.count >= self.limits.packets
            || size > self.limits.bytes.saturating_sub(state.bytes)
        {
            self.local.fetch_add(1, Ordering::Relaxed);
            if let Some(receiver) = &self.receiver {
                receiver.ingress.lose(lost.saturating_add(1));
            }
            drop(state);
            self.report();
            return;
        }
        state.bytes += size;
        state.count += 1;
        state.pending.push_back(Event {
            sequence,
            timestamp,
            packet,
            reservation: self
                .receiver
                .as_ref()
                .map(|r| r.ingress.reserve_with_loss(lost)),
        });
        self.report();
        self.changed.notify_one();
    }
    pub fn update(&self, dropped: u64) {
        let previous = self.remote.fetch_max(dropped, Ordering::Relaxed);
        if let Some(receiver) = &self.receiver {
            receiver.ingress.lose(dropped.saturating_sub(previous));
        }
        self.report();
    }
    fn report(&self) {
        if let Some(receiver) = &self.receiver {
            receiver
                .transport_dropped
                .store(self.dropped(), Ordering::Relaxed);
        }
    }
    pub fn dropped(&self) -> u64 {
        self.local
            .load(Ordering::Relaxed)
            .saturating_add(self.remote.load(Ordering::Relaxed))
    }
    pub fn retire(&self) {
        self.retired.store(true, Ordering::Release);
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        self.local
            .fetch_add(state.pending.len() as u64, Ordering::Relaxed);
        let abandoned = std::mem::take(&mut state.pending);
        for event in &abandoned {
            state.bytes -= packet_size(&event.packet);
            state.count -= 1;
        }
        self.changed.notify_all();
        drop(state);
        self.report();
        drop(abandoned);
    }
    pub fn drain(&self) {
        if let Some(thread) = self.thread.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = thread.join();
        }
    }
}
