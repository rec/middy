//! Immediate sends share the selected output and its ordering lock with replay.
//! No Python callbacks or interpreter state are needed on the recovery thread.
use super::{Destination, Group, OutputState};
use crate::output::{Output, Prepared};
use crate::routing::{Delivery, Dispatch};
use crate::transport::{self, subprocess::SubprocessOptions, Packet, PortKey};
use crate::{midi, ump};
use std::collections::{HashMap, VecDeque};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[doc = midi_doc!(RecoveryReport)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    #[doc = midi_doc!(RecoveryReport.buffered)]
    pub buffered: u64,
    #[doc = midi_doc!(RecoveryReport.pending)]
    pub pending: u64,
    #[doc = midi_doc!(RecoveryReport.replayed)]
    pub replayed: u64,
    #[doc = midi_doc!(RecoveryReport.dropped)]
    pub dropped: u64,
    #[doc = midi_doc!(RecoveryReport.uncertain)]
    pub uncertain: u64,
    #[doc = midi_doc!(RecoveryReport.disconnections)]
    pub disconnections: u64,
    #[doc = midi_doc!(RecoveryReport.reconnections)]
    pub reconnections: u64,
    #[doc = midi_doc!(RecoveryReport.recovery_sent)]
    pub recovery_sent: u64,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryOutcome {
    Sent,
    Buffered,
    Dropped,
    Uncertain,
}

pub(super) fn first_port(first: &mut Option<PortKey>, ports: &[PortKey]) -> Option<PortKey> {
    if first.is_none() {
        *first = ports.first().cloned();
        return first.clone();
    }
    let remembered = first.as_ref()?;
    let mut exact = ports.iter().filter(|p| *p == remembered);
    if let Some(port) = exact.next() {
        return exact.next().is_none().then(|| port.clone());
    }
    let mut named = ports.iter().filter(|p| p.name == remembered.name);
    let replacement = named.next()?;
    if named.next().is_some() {
        return None;
    }
    *first = Some(replacement.clone());
    first.clone()
}

fn eligible(packet: &Packet) -> bool {
    match packet {
        Packet::Bytes(bytes) => matches!(bytes.as_slice(),
            [0x80..=0xbf | 0xe0..=0xef, 0..=127, 0..=127] |
            [0xc0..=0xdf, 0..=127]),
        Packet::Ump(words) => words.first().is_some_and(|&first| {
            matches!(first >> 28, 2 | 4)
                && words.len() == ump::word_count(first)
                && ump::decode(words, false).is_ok()
        }),
    }
}

// A failed send may actually have reached the instrument. Retain the old
// holds except for releases this packet could already have delivered.
pub(super) fn forget_uncertain_release(state: &mut OutputState, packet: &Packet) {
    let mut after = state.clone();
    if after.feed_packet(packet).is_ok() {
        state.held.retain(|key, count| {
            *count = (*count).min(after.held.get(key).copied().unwrap_or_default());
            *count > 0
        });
        state.outstanding = state.held.values().sum();
        state.resets.retain(|key, _| after.resets.contains_key(key));
    }
}

// Each queued item is at most two UMP words, so this also bounds the payload
// to one KiB. Cleanup has its own budget and never competes with new attacks.
const CAPACITY: usize = 128;
pub(super) struct Recovery {
    window: Option<Duration>,
    queue: VecDeque<(Instant, Packet)>,
    releases: HashMap<PortKey, VecDeque<Packet>>,
    report: RecoveryReport,
    offline: bool,
}
impl Recovery {
    pub(super) fn new(window: Option<Duration>) -> Self {
        Self {
            window,
            queue: VecDeque::new(),
            releases: HashMap::new(),
            report: RecoveryReport::default(),
            offline: false,
        }
    }
    pub(super) fn availability(&mut self, offline: bool) {
        if self.window.is_none() || self.offline == offline {
            return;
        }
        self.offline = offline;
        if offline {
            self.report.disconnections += 1;
            super::super::report(&"MIDI output unavailable, waiting for reconnection");
        } else {
            self.report.reconnections += 1;
            super::super::report(&"MIDI output reconnected");
        }
    }

    pub(super) fn retire(&mut self, mut dest: Destination) {
        if self.window.is_some() {
            let mut state = std::mem::take(&mut dest.state);
            state
                .resets
                .retain(|(_, kind, cc), _| *kind == 0 && matches!(cc, 64 | 66));
            if !state.held.is_empty() || !state.resets.is_empty() {
                self.releases
                    .entry(dest.key.clone())
                    .or_default()
                    .extend(state.cleanup());
            }
        }
        dest.retire();
    }

    pub(super) fn restore(
        &mut self,
        endpoint: &PortKey,
        connection: &transport::OutputConnection,
        ports: &[PortKey],
    ) -> midi::Result<()> {
        if self.releases.is_empty() {
            return Ok(());
        }
        let key = if self.releases.contains_key(endpoint) {
            endpoint.clone()
        } else {
            // Both the old and the new names must identify just one device.
            let mut matching = self.releases.keys().filter(|k| k.name == endpoint.name);
            let Some(old) = matching.next() else {
                return Ok(());
            };
            if matching.next().is_some()
                || ports.iter().filter(|p| p.name == endpoint.name).count() != 1
            {
                return Ok(());
            }
            old.clone()
        };
        let mut pending = self.releases.remove(&key).unwrap();
        while let Some(packet) = pending.pop_front() {
            if let Err(error) = connection.send(&packet) {
                self.report.uncertain += 1;
                if !pending.is_empty() {
                    self.releases.insert(endpoint.clone(), pending);
                }
                return Err(midi::Error::Send(error));
            }
            self.report.recovery_sent += 1;
        }
        Ok(())
    }

    fn expire(&mut self) {
        let Some(window) = self.window else {
            return;
        };
        while self
            .queue
            .front()
            .is_some_and(|(at, _)| at.elapsed() >= window)
        {
            self.queue.pop_front();
            self.report.dropped += 1;
        }
    }
    fn enqueue(&mut self, at: Instant, packet: &Packet) -> DeliveryOutcome {
        self.expire();
        if at.elapsed() >= self.window.unwrap() {
            self.report.dropped += 1;
            return DeliveryOutcome::Dropped;
        }
        if self.queue.len() == CAPACITY {
            self.queue.pop_front();
            self.report.dropped += 1;
        }
        self.queue.push_back((at, packet.clone()));
        self.report.buffered += 1;
        DeliveryOutcome::Buffered
    }
    fn snapshot(&self) -> RecoveryReport {
        RecoveryReport {
            pending: self.queue.len() as u64,
            ..self.report
        }
    }
}

impl Group {
    // Use one membership snapshot for replay and the incoming operation.
    // A second refresh could send a new event ahead of the waiting queue.
    fn prepare(&mut self) -> midi::Result<()> {
        if let Some(error) = self.failure.get() {
            return Err(midi::Error::Shared(Arc::clone(error)));
        }
        if self.pinned {
            return Ok(());
        }
        if let Err(error) = self.refresh() {
            return Err(self.fail(error));
        }
        if self.recovery.queue.is_empty() {
            return Ok(());
        }
        loop {
            self.recovery.expire();
            if self.destinations.is_empty() {
                return Ok(());
            }
            let Some((at, packet)) = self.recovery.queue.pop_front() else {
                return Ok(());
            };
            match self.send(&packet) {
                Ok(()) => self.recovery.report.replayed += 1,
                Err(error) => match error.routing_unavailable() {
                    Some(true) => {
                        self.recovery.queue.push_front((at, packet));
                        return Ok(());
                    }
                    Some(false) => self.recovery.report.uncertain += 1,
                    None => {
                        self.recovery.report.dropped += 1;
                        return Err(error);
                    }
                },
            }
        }
    }
}

struct Shared {
    group: Mutex<Option<Group>>,
    interrupted: AtomicBool,
}
impl Shared {
    fn lock(&self) -> MutexGuard<'_, Option<Group>> {
        self.group.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn run(&self, scanner: transport::scanner::Subscription) {
        loop {
            let (ports, timeout) = {
                let mut guard = self.lock();
                let Some(group) = guard.as_mut() else {
                    return;
                };
                if group.failure.get().is_some() {
                    return;
                }
                self.interrupted.store(false, Ordering::Release);
                let snapshot = match scanner.snapshot() {
                    Ok(s) => s,
                    Err(error) => {
                        group.fail(midi::Error::Connect(error));
                        return;
                    }
                };
                if !group.pinned {
                    if let Err(error) = group.prepare() {
                        super::super::report(&error);
                        group.fail(error);
                        return;
                    }
                }
                let expiry = group
                    .recovery
                    .queue
                    .front()
                    .map(|(at, _)| group.recovery.window.unwrap().saturating_sub(at.elapsed()));
                let retry = group
                    .unavailable
                    .iter()
                    .filter_map(|u| u.backoff.retry_at)
                    .min()
                    .map(|at| at.saturating_duration_since(Instant::now()));
                (
                    snapshot.ports,
                    if group.pinned {
                        None
                    } else {
                        expiry.into_iter().chain(retry).min()
                    },
                )
            };
            scanner.wait_for_change(&ports, &self.interrupted, timeout);
        }
    }
}

#[doc(hidden)]
pub struct OutputGroup {
    failure: Arc<std::sync::OnceLock<Arc<midi::Error>>>,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    encoding: transport::Encoding,
}
impl OutputGroup {
    pub fn new(
        client: transport::Output,
        patterns: Vec<String>,
        subprocess: Option<SubprocessOptions>,
    ) -> midi::Result<Self> {
        Self::start(Group::new(client, Some(patterns), subprocess, None)?)
    }
    pub fn recovering(
        client: transport::Output,
        patterns: Option<Vec<String>>,
        subprocess: Option<SubprocessOptions>,
        window: Duration,
    ) -> midi::Result<Self> {
        Self::start(Group::new(client, patterns, subprocess, Some(window))?)
    }
    fn start(group: Group) -> midi::Result<Self> {
        let scanner = group.recovery.window.map(|_| group.scanner.clone());
        let failure = Arc::clone(&group.failure);
        let encoding = group.encoding;
        let shared = Arc::new(Shared {
            group: Mutex::new(Some(group)),
            interrupted: AtomicBool::new(false),
        });
        let worker = if let Some(scanner) = scanner {
            let owner = Arc::clone(&shared);
            Some(
                thread::Builder::new()
                    .name("middy-output-recovery".into())
                    .spawn(move || owner.run(scanner))?,
            )
        } else {
            None
        };
        Ok(Self {
            shared,
            worker,
            failure,
            encoding,
        })
    }
    fn wake(&self, group: &Group) {
        if self.worker.is_some() {
            self.shared.interrupted.store(true, Ordering::Release);
            group.scanner.wake();
        }
    }
    fn operate<T>(&self, f: impl FnOnce(&mut Group) -> midi::Result<T>) -> midi::Result<T> {
        let mut guard = self.shared.lock();
        let group = guard.as_mut().ok_or(midi::Error::Closed)?;
        let result = group.prepare().and_then(|_| f(group));
        if result.is_err() {
            self.wake(group);
        }
        result
    }
    pub fn failure(&self) -> Option<Arc<midi::Error>> {
        self.failure.get().cloned()
    }
    pub fn failure_monitor(&self) -> Arc<std::sync::OnceLock<Arc<midi::Error>>> {
        Arc::clone(&self.failure)
    }
    pub fn recovery(&self) -> RecoveryReport {
        self.shared.lock().as_ref().unwrap().recovery.snapshot()
    }
    pub fn pin(&mut self) -> midi::Result<()> {
        self.operate(Group::pin)
    }
    pub fn unpin(&mut self) {
        if let Some(group) = self.shared.lock().as_mut() {
            group.unpin();
            self.wake(group);
        }
    }
    pub fn cleanup_pinned(&mut self, packets: &[Packet]) -> midi::Result<()> {
        self.shared
            .lock()
            .as_mut()
            .ok_or(midi::Error::Closed)?
            .cleanup_pinned(packets)
    }
    pub fn send(&mut self, packet: &Packet) -> midi::Result<()> {
        self.operate(|group| group.send(packet))
    }

    pub fn route(
        &mut self,
        deliveries: &[Delivery],
        channel: Option<u8>,
        byte_limit: usize,
        dispatch: Dispatch<'_>,
    ) -> Option<Result<bool, (usize, midi::Error)>> {
        let mut remaining = byte_limit;
        let mut packets = Vec::with_capacity(deliveries.len());
        for delivery in deliveries {
            let Prepared::Packet(packet) =
                Output::prepare_message_for(delivery.message.clone(), self.encoding, channel)
                    .ok()?
            else {
                return None;
            };
            let bytes = match &packet {
                Packet::Bytes(bytes) => bytes.len(),
                Packet::Ump(words) => words.len() * 4,
            };
            remaining = remaining.checked_sub(bytes)?;
            let action = if matches!(dispatch, Dispatch::Release(_)) {
                crate::routing::notes::classify(&delivery.message, channel, self.encoding)
            } else {
                None
            };
            packets.push((packet, action));
        }
        let batch = (packets.len() > 1 && matches!(dispatch, Dispatch::Routed(_)))
            .then(|| {
                packets
                    .iter()
                    .map(|(packet, _)| match packet {
                        Packet::Bytes(bytes) if eligible(packet) => Some(bytes.clone()),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .flatten();
        let mut completed = 0;
        let result = self.operate(|group| {
            if let Dispatch::Routed(generations) = dispatch {
                if group.recovery.window.is_some() {
                    let oldest = group
                        .destinations
                        .iter()
                        .map(|destination| destination.first_route)
                        .min()
                        .unwrap_or(0);
                    generations.record(group.generation, oldest);
                }
            }
            if let Some(batch) = &batch {
                if group.ready_single().is_some_and(|dest| {
                    dest.state
                        .check_packets(batch.iter().map(Vec::as_slice))
                        .is_ok()
                }) {
                    let result = group.send_byte_batch(batch, None);
                    completed = match &result {
                        Ok(()) => batch.len(),
                        Err(midi::Error::BroadcastSend(progress)) => match &*progress.cause {
                            midi::Error::Send(transport::Error::CompoundSend {
                                completed_messages,
                                ..
                            }) => completed_messages.unwrap_or(0).min(batch.len()),
                            _ => 0,
                        },
                        Err(_) => 0,
                    };
                    return result.map(|()| true);
                }
            }
            let mut sent = false;
            for (packet, action) in &packets {
                if group.recovery.window.is_some() {
                    sent |= group.send_routed(packet, dispatch, *action)?;
                } else {
                    group.send(packet)?;
                    sent = true;
                }
                completed += 1;
            }
            Ok(sent)
        });
        Some(result.map_err(|error| (completed, error)))
    }
    pub fn send_byte_batch(&mut self, packets: &[Vec<u8>]) -> midi::Result<()> {
        self.operate(|group| group.send_byte_batch(packets, None))
    }

    // Keep broadcast ordering and held-note limit errors identical to
    // individual dispatch. Only a single, fully reconciled port can batch.
    pub fn try_send_simultaneous(
        &mut self,
        packets: &[Vec<u8>],
        dispatch: &mut Option<Instant>,
    ) -> Option<midi::Result<()>> {
        let mut guard = self.shared.lock();
        let group = guard.as_mut()?;
        let dest = group.ready_single()?;
        dest.state
            .check_packets(packets.iter().map(Vec::as_slice))
            .ok()?;
        let result = group.send_byte_batch(packets, Some(dispatch));
        if result.is_err() {
            self.wake(group);
        }
        Some(result)
    }
    pub fn send_immediate(&mut self, packet: &Packet) -> midi::Result<DeliveryOutcome> {
        let at = Instant::now();
        self.operate(|group| {
            let result = group.send(packet);
            self.delivery(group, packet, at, result)
        })
    }
    fn delivery(
        &self,
        group: &mut Group,
        packet: &Packet,
        at: Instant,
        result: midi::Result<()>,
    ) -> midi::Result<DeliveryOutcome> {
        let Err(error) = result else {
            return Ok(DeliveryOutcome::Sent);
        };
        if group.recovery.window.is_none() || group.pinned || !eligible(packet) {
            return Err(error);
        }
        let Some(unsent) = error.routing_unavailable() else {
            return Err(error);
        };
        if unsent {
            if group.recovery.queue.is_empty() {
                self.wake(group);
            }
            Ok(group.recovery.enqueue(at, packet))
        } else {
            self.wake(group);
            group.recovery.report.uncertain += 1;
            Ok(DeliveryOutcome::Uncertain)
        }
    }

    // Let Python use the same bounded wait as a fixed connection. Return
    // None only before submission, so fallback cannot duplicate a send.
    pub fn try_send_immediate_with_wait(
        &mut self,
        packet: &Packet,
        wait: impl FnOnce(transport::SendReply) -> transport::Result<()>,
    ) -> Option<midi::Result<DeliveryOutcome>> {
        let Packet::Bytes(bytes) = packet else {
            return None;
        };
        let mut guard = self.shared.group.try_lock().ok()?;
        let group = guard.as_mut()?;
        let dest = group.ready_single()?;
        if !(1..=3).contains(&bytes.len()) || dest.connection.uses_direct_send() {
            return None;
        }
        if let Err(error) = dest.state.check_packet(packet) {
            return Some(Err(error.into()));
        }
        let at = Instant::now();
        let result = dest
            .transmit(packet, |connection| {
                connection.send_short_with_wait(bytes, wait)
            })
            .map_err(|error| group.handle_send_failure(0, error));
        Some(self.delivery(group, packet, at, result))
    }
    fn stop(&mut self) -> Option<Group> {
        let group = self.shared.lock().take()?;
        self.wake(&group);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        Some(group)
    }
    pub fn close_with_report(mut self) -> (midi::Result<transport::Output>, RecoveryReport) {
        let mut group = self.stop().unwrap();
        group.recovery.report.dropped += group.recovery.queue.len() as u64;
        group.recovery.queue.clear();
        let report = group.recovery.snapshot();
        (group.close(), report)
    }
    pub fn close(self) -> midi::Result<transport::Output> {
        self.close_with_report().0
    }
}
impl Drop for OutputGroup {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Group {
    fn ready_single(&mut self) -> Option<&mut Destination> {
        if self.failure.get().is_some()
            || self.pinned
            || !self.recovery.queue.is_empty()
            || self.subprocess.is_some()
            || self.encoding != transport::Encoding::Midi1Bytes
            || !Arc::ptr_eq(
                self.reconciled_ports.as_ref()?,
                &self.scanner.snapshot().ok()?.ports,
            )
        {
            return None;
        }
        let [dest] = self.destinations.as_mut_slice() else {
            return None;
        };
        Some(dest)
    }
}
