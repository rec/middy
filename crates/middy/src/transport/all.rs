use super::subprocess::{restartable, RestartBackoff};
use super::*;
use crate::{events, live};
use std::collections::HashMap;
use std::sync::{atomic::AtomicBool, mpsc};
use std::thread::{self, JoinHandle};

const PROBE_INTERVAL: Duration = Duration::from_secs(1);
const STABLE_SOURCE: Duration = Duration::from_secs(10);

#[doc = transport_doc!(AllItem)]
pub enum AllItem {
    #[doc = transport_doc!(AllItem.Decoded)]
    Decoded(live::Item),
    #[doc = transport_doc!(AllItem.Raw)]
    Raw(live::Item<ReceivedPacket>, events::Clock),
}
type ReadyHandler = dyn FnMut(&mut dyn Iterator<Item = AllItem>) + Send;
type Delivery = Arc<Mutex<Box<ReadyHandler>>>;

fn deliver_one(delivery: &Delivery, item: AllItem) {
    (delivery.lock().unwrap_or_else(|p| p.into_inner()))(&mut std::iter::once(item));
}

struct Topology<C> {
    sources: Vec<(PortKey, C)>,
}
impl<C> Topology<C> {
    fn single_source(&self, selected_count: usize) -> Option<&C> {
        match (selected_count, self.sources.as_slice()) {
            (1, [(_, source)]) => Some(source),
            _ => None,
        }
    }

    fn update(
        &mut self,
        visible: Vec<PortKey>,
        mut retire: impl FnMut(C) -> Result<()>,
        mut open: impl FnMut(&PortKey) -> Result<Option<C>>,
    ) -> Result<Option<Error>> {
        use std::collections::HashSet;
        let selected: HashSet<_> = visible.iter().collect();
        let mut retirement = Ok(());
        for (_, source) in self
            .sources
            .extract_if(.., |(key, _)| !selected.contains(key))
        {
            retirement = retirement.and(retire(source));
        }
        retirement?;
        let existing: HashSet<_> = self.sources.iter().map(|(key, _)| key.clone()).collect();
        let mut failure = None;
        for key in &visible {
            if !existing.contains(key) {
                match open(key) {
                    Ok(Some(source)) => self.sources.push((key.clone(), source)),
                    Ok(None) => (),
                    Err(error @ Error::Invalid(_)) => return Err(error),
                    Err(error) => {
                        failure.get_or_insert(error);
                    }
                }
            }
        }
        Ok(failure)
    }
}
struct Source {
    pending: Arc<std::sync::atomic::AtomicUsize>,
    connection: InputConnection,
    decoder: Arc<Mutex<SourceDecoder>>,
    stream: String,
    clock: events::Clock,
    raw: bool,
    delivery: Delivery,
    ingress: Arc<super::ingress::Ingress>,
    opened: Instant,
    probe_after: Instant,
    probe: Option<mpsc::Receiver<Result<()>>>,
}
struct SourceDecoder {
    decoder: live::Decoder,
    expected: u64,
    reported_loss: u64,
}

enum Retirement {
    Close,
    PortDisconnected,
    WorkerDisconnected,
}

impl Source {
    fn check_health(&mut self, isolated: bool, now: Instant) -> Result<()> {
        if !isolated {
            return self.connection.check_health();
        }
        if let Some(error) = self.connection.worker_failure() {
            return Err(error);
        }
        if let Some(reply) = self.probe.as_ref() {
            match reply.try_recv() {
                Ok(result) => {
                    self.probe = None;
                    result?;
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::TryRecvError::Disconnected) => return Err(Error::Closed),
            }
        }
        if now >= self.probe_after {
            match self.connection.probe_health() {
                Ok(probe) => self.probe = Some(probe),
                Err(Error::Busy) => return Ok(()),
                Err(error) => return Err(error),
            }
            self.probe_after = now + PROBE_INTERVAL;
        }
        Ok(())
    }

    fn close(self, retirement: Retirement) -> Result<()> {
        let diagnostics = self.connection.diagnostics();
        let worker = self.connection.worker_diagnostics();
        let known_failure = worker.failure().as_ref().is_some_and(restartable);
        let result = self.connection.close().map(drop).or_else(|error| {
            if restartable(&error)
                && (known_failure || (self.probe.is_some() && worker.operation() == "ping"))
            {
                Ok(())
            } else {
                Err(error)
            }
        });
        let mut reservation = self.ingress.reserve();
        reservation.wait();
        reservation.delivered();
        let mut decoder = self.decoder.lock().unwrap_or_else(|p| p.into_inner());
        if decoder.decoder.pending() {
            self.pending.fetch_sub(1, Ordering::AcqRel);
        }
        let remaining = diagnostics
            .dropped_packets()
            .saturating_sub(decoder.reported_loss);
        if remaining > 0 {
            let value = decoder
                .decoder
                .loss(remaining, "native receive dropped packets".into());
            if self.raw {
                if let live::Item::Diagnostic(value) = value {
                    deliver_one(
                        &self.delivery,
                        AllItem::Raw(live::Item::Diagnostic(value), self.clock.clone()),
                    );
                }
            } else {
                deliver_one(&self.delivery, AllItem::Decoded(value));
            }
        }
        let reason = match retirement {
            Retirement::Close => None,
            Retirement::PortDisconnected => Some(live::INPUT_PORT_DISCONNECTED),
            Retirement::WorkerDisconnected => Some(live::INPUT_WORKER_DISCONNECTED),
        };
        if !self.raw {
            for mut item in decoder.decoder.finish() {
                if let (Some(reason), live::Item::Diagnostic(diagnostic)) = (reason, &mut item) {
                    diagnostic.reason = format!("{reason}: {}", diagnostic.reason);
                }
                deliver_one(&self.delivery, AllItem::Decoded(item));
            }
        }
        if let Some(reason) = reason {
            let diagnostic = live::Diagnostic {
                stream: self.stream,
                packet: 0,
                kind: live::DiagnosticKind::ClockChange,
                lost: 0,
                reason: reason.into(),
            };
            if self.raw {
                deliver_one(
                    &self.delivery,
                    AllItem::Raw(live::Item::Diagnostic(diagnostic), self.clock),
                );
            } else {
                deliver_one(
                    &self.delivery,
                    AllItem::Decoded(live::Item::Diagnostic(diagnostic)),
                );
            }
        }
        result
    }
}
struct DiscoveryGuard(Arc<FailureState>);
impl Drop for DiscoveryGuard {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0
                .error
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_or_insert_with(|| Error::Worker("input discovery thread panicked".into()));
        }
    }
}

#[doc = transport_doc!(AllInputConnection)]
pub struct AllInputConnection {
    single: SharedSource,
    pending: Arc<std::sync::atomic::AtomicUsize>,
    activity: Arc<PacketActivity>,
    stop: Arc<AtomicBool>,
    scanner: scanner::Subscription,
    thread: Option<JoinHandle<Result<Input>>>,
    failure: Arc<FailureState>,
    clock: Clock,
    dropped: Arc<AtomicU64>,
    ingress: Arc<super::ingress::Ingress>,
}
type SharedSource = Arc<Mutex<Option<(String, events::Clock)>>>;

#[derive(Clone)]
#[doc = transport_doc!(AllDiagnostics)]
pub struct AllDiagnostics {
    single: SharedSource,
    pending: Arc<std::sync::atomic::AtomicUsize>,
    failure: Arc<FailureState>,
    dropped: Arc<AtomicU64>,
    activity: Arc<PacketActivity>,
    ingress: Arc<super::ingress::Ingress>,
}
impl AllDiagnostics {
    #[doc = transport_doc!(AllDiagnostics.single_source)]
    pub fn single_source(&self) -> Option<(String, events::Clock)> {
        self.single
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    #[doc = transport_doc!(AllDiagnostics.pending)]
    pub fn pending(&self) -> bool {
        self.pending.load(Ordering::Acquire) != 0
    }
    #[doc = transport_doc!(AllDiagnostics.last_packet_time)]
    pub fn last_packet_time(&self) -> Option<std::time::Instant> {
        self.activity.last_packet_time()
    }
    #[doc = transport_doc!(AllDiagnostics.worker_failure)]
    pub fn worker_failure(&self) -> Option<Error> {
        self.failure
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    #[doc = transport_doc!(AllDiagnostics.dropped_packets)]
    pub fn dropped_packets(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    // Python recording needs the loss count and pending state at the same
    // boundary. The callback depends on the internal multi-port queue.
    #[doc(hidden)]
    pub fn recording_cutoff(&self, complete: impl FnOnce(u64, bool) + Send + 'static) {
        let pending = Arc::clone(&self.pending);
        self.ingress.cutoff(move |lost| {
            complete(lost, pending.load(Ordering::Acquire) != 0);
        });
    }
}
impl AllInputConnection {
    #[doc = transport_doc!(AllInputConnection.diagnostics)]
    pub fn diagnostics(&self) -> AllDiagnostics {
        AllDiagnostics {
            single: Arc::clone(&self.single),
            pending: Arc::clone(&self.pending),
            failure: Arc::clone(&self.failure),
            dropped: Arc::clone(&self.dropped),
            activity: Arc::clone(&self.activity),
            ingress: Arc::clone(&self.ingress),
        }
    }
    #[doc = transport_doc!(AllInputConnection.clock)]
    pub fn clock(&self) -> Clock {
        self.clock
    }
    #[doc = transport_doc!(AllDiagnostics.worker_failure)]
    pub fn worker_failure(&self) -> Option<Error> {
        self.failure
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    #[doc = transport_doc!(AllDiagnostics.dropped_packets)]
    pub fn dropped_packets(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
    #[doc = transport_doc!(AllInputConnection.close)]
    pub fn close(mut self) -> Result<Input> {
        ensure_control_thread()?;
        self.signal_stop();
        self.thread
            .take()
            .expect("active port discovery")
            .join()
            .map_err(|_| Error::Worker("input discovery thread panicked".into()))?
    }
    fn signal_stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.scanner.wake();
    }
}
impl Drop for AllInputConnection {
    fn drop(&mut self) {
        self.signal_stop();
    }
}
impl Input {
    #[doc = transport_doc!(Input.connect_all)]
    pub fn connect_all(
        self,
        stream: String,
        sysex_limit: usize,
        raw: bool,
        subprocess: Option<subprocess::SubprocessOptions>,
        patterns: Option<Vec<String>>,
        mut callback: impl FnMut(AllItem) + Send + 'static,
    ) -> Result<AllInputConnection> {
        self.connect_all_ready(
            stream,
            sysex_limit,
            raw,
            subprocess,
            patterns,
            move |items| {
                for item in items {
                    callback(item);
                }
            },
        )
    }

    // The Python binding can consume decoded items within their packet's ingress reservation.
    #[doc(hidden)]
    pub fn connect_all_ready(
        self,
        stream: String,
        sysex_limit: usize,
        raw: bool,
        subprocess: Option<subprocess::SubprocessOptions>,
        patterns: Option<Vec<String>>,
        callback: impl FnMut(&mut dyn Iterator<Item = AllItem>) + Send + 'static,
    ) -> Result<AllInputConnection> {
        ensure_control_thread()?;
        if patterns
            .as_ref()
            .is_some_and(|p| p.iter().any(String::is_empty))
        {
            return Err(Error::Invalid("port pattern must not be empty".into()));
        }
        if stream.is_empty() || sysex_limit == 0 {
            return Err(Error::Invalid(
                "source and SysEx limit must be nonempty".into(),
            ));
        }
        let options = InputOptions {
            backend: Some(self.clock.backend),
            encoding: self.clock.backend.encoding(),
            timestamps: self.clock.mode,
            packet_limit: self.limits.packets,
            receive_byte_limit: self.limits.bytes,
        };
        let clock = self.clock;
        let scanner = scanner::Subscription::new(clock.backend, true, subprocess.clone())?;
        let discovery = scanner.clone();
        let failure = Arc::new(FailureState::default());
        let thread_failure = Arc::clone(&failure);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let dropped = Arc::new(AtomicU64::new(0));
        let loss = Arc::clone(&dropped);
        let delivery: Delivery = Arc::new(Mutex::new(Box::new(callback)));
        let activity = Arc::new(PacketActivity::new());
        let pending = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let pending_sources = Arc::clone(&pending);
        let source_activity = Arc::clone(&activity);
        let ingress = Arc::new(super::ingress::Ingress::default());
        let source_ingress = Arc::clone(&ingress);
        let single = Arc::new(Mutex::new(None));
        let current_source = Arc::clone(&single);
        let (ready, started) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("middy-input-follower".into())
            .spawn(move || {
                let _guard = DiscoveryGuard(Arc::clone(&thread_failure));
                let mut topology = Topology {
                    sources: Vec::<(PortKey, Source)>::new(),
                };
                let mut reconciled_ports = None;
                let mut initialized = false;
                let mut previous_open_error = None;
                let mut retired_loss = 0u64;
                let mut restarts = HashMap::<PortKey, RestartBackoff>::new();
                let isolated = subprocess.is_some();
                let result = (|| {
                    let open = |key: &PortKey| {
                        let client = if let Some(subprocess) = &subprocess {
                            Input::new_subprocess(options, subprocess.clone())?
                        } else {
                            Input::new(options)?
                        };
                        let ports = client.ports()?;
                        let Some(port) = key.resolve(&ports)? else {
                            return Ok(None);
                        };
                        let info = events::PortInfo::new(
                            port.name().into(),
                            port.backend(),
                            port.backend_id(),
                        )
                        .map_err(|e| Error::Resource(e.to_string()))?;
                        let source_stream = format!("{stream}/{}", info.identity);
                        let enabled = options.timestamps == TimestampMode::Absolute;
                        let clock = events::Clock::new(
                            format!("{source_stream}/clock"),
                            1,
                            1_000_000_000,
                            if enabled {
                                "backend_absolute"
                            } else {
                                "disabled"
                            }
                            .into(),
                            None,
                        )
                        .map_err(|e| Error::Invalid(e.to_string()))?
                        .with_transport(clock.backend, options.timestamps);
                        let decoder = Arc::new(Mutex::new(SourceDecoder {
                            decoder: live::Decoder::new(
                                source_stream.clone(),
                                options.encoding,
                                sysex_limit,
                            )
                            .map_err(|e| Error::Invalid(e.to_string()))?
                            .with_port(info),
                            expected: 0,
                            reported_loss: 0,
                        }));
                        let decode = Arc::clone(&decoder);
                        let deliver = Arc::clone(&delivery);
                        let source_clock = clock.clone();
                        let activity = Arc::clone(&source_activity);
                        let pending = Arc::clone(&pending_sources);
                        let callback_stream = source_stream.clone();
                        let on_packet = move |packet: ReceivedPacket| {
                            let mut decoder = decode.lock().unwrap_or_else(|p| p.into_inner());
                            let gap = packet.sequence.saturating_sub(decoder.expected);
                            decoder.reported_loss = decoder.reported_loss.saturating_add(gap);
                            decoder.expected = packet.sequence.saturating_add(1);
                            if raw {
                                if gap > 0 {
                                    deliver_one(
                                        &deliver,
                                        AllItem::Raw(
                                            live::Item::Diagnostic(live::Diagnostic {
                                                stream: callback_stream.clone(),
                                                packet: packet.sequence,
                                                kind: live::DiagnosticKind::Loss,
                                                lost: gap,
                                                reason: "packet sequence gap".into(),
                                            }),
                                            source_clock.clone(),
                                        ),
                                    );
                                }
                                deliver_one(
                                    &deliver,
                                    AllItem::Raw(
                                        live::Item::Message(Box::new(packet)),
                                        source_clock.clone(),
                                    ),
                                );
                            } else {
                                let before = decoder.decoder.pending();
                                let values = decoder.decoder.feed_parts(
                                    &packet.packet,
                                    &source_clock,
                                    packet.timestamp_ns,
                                    Some(packet.sequence),
                                );
                                #[cfg(all(feature = "routing-trace", target_os = "macos"))]
                                if let Ok(items) = &values {
                                    crate::routing_trace::decoded(
                                        items
                                            .iter()
                                            .filter(|item| matches!(item, live::Item::Message(_)))
                                            .count(),
                                    );
                                }
                                let mut callback =
                                    deliver.lock().unwrap_or_else(|p| p.into_inner());
                                let after = decoder.decoder.pending();
                                if after && !before {
                                    pending.fetch_add(1, Ordering::AcqRel);
                                } else if before && !after {
                                    pending.fetch_sub(1, Ordering::AcqRel);
                                }
                                match values {
                                    Ok(values) => {
                                        callback(&mut values.into_iter().map(AllItem::Decoded));
                                    }
                                    Err(error) => callback(&mut std::iter::once(AllItem::Decoded(
                                        live::Item::Diagnostic(live::Diagnostic {
                                            stream: callback_stream.clone(),
                                            packet: packet.sequence,
                                            kind: live::DiagnosticKind::Malformed,
                                            lost: 0,
                                            reason: error.to_string(),
                                        }),
                                    ))),
                                }
                            }
                        };
                        let connection = match client.open(
                            Some(port.clone()),
                            "",
                            activity,
                            Arc::clone(&source_ingress),
                            on_packet,
                        ) {
                            Ok(connection) => connection,
                            Err(error) => {
                                let visible = if isolated {
                                    discovery.snapshot()?.ports.contains(key)
                                } else {
                                    port_keys(&self.ports()?).contains(key)
                                };
                                if visible {
                                    return Err(error);
                                }
                                return Ok(None);
                            }
                        };
                        let opened = Instant::now();
                        Ok(Some(Source {
                            pending: Arc::clone(&pending_sources),
                            connection,
                            decoder,
                            stream: source_stream,
                            clock,
                            raw,
                            delivery: Arc::clone(&delivery),
                            ingress: Arc::clone(&source_ingress),
                            opened,
                            probe_after: opened + PROBE_INTERVAL,
                            probe: None,
                        }))
                    };
                    loop {
                        if stopped.load(Ordering::Acquire) {
                            break;
                        }
                        let snapshot = discovery.snapshot()?;
                        let now = Instant::now();
                        let mut fatal = None;
                        let mut retirement = Ok(());
                        for (_, source) in topology.sources.extract_if(.., |(key, source)| {
                            let Err(error) = source.check_health(isolated, now) else {
                                return false;
                            };
                            if !isolated || !restartable(&error) {
                                fatal.get_or_insert(error);
                                return false;
                            }
                            let backoff = restarts.entry(key.clone()).or_default();
                            if now.duration_since(source.opened) >= STABLE_SOURCE {
                                *backoff = RestartBackoff::default();
                            }
                            backoff.failed();
                            true
                        }) {
                            reconciled_ports = None;
                            *current_source.lock().unwrap_or_else(|p| p.into_inner()) = None;
                            let diagnostics = source.connection.diagnostics();
                            retirement =
                                retirement.and(source.close(Retirement::WorkerDisconnected));
                            retired_loss =
                                retired_loss.saturating_add(diagnostics.dropped_packets());
                        }
                        if let Some(error) = fatal {
                            return Err(error);
                        }
                        retirement?;
                        if !reconciled_ports
                            .as_ref()
                            .is_some_and(|ports| Arc::ptr_eq(ports, &snapshot.ports))
                        {
                            let visible = snapshot.selected(patterns.as_deref())?;
                            let selected_count = visible.len();
                            restarts.retain(|key, _| visible.contains(key));
                            *current_source.lock().unwrap_or_else(|p| p.into_inner()) = None;
                            let failure = topology.update(
                                visible,
                                |source| {
                                    let diagnostics = source.connection.diagnostics();
                                    let result = source.close(Retirement::PortDisconnected);
                                    retired_loss =
                                        retired_loss.saturating_add(diagnostics.dropped_packets());
                                    result
                                },
                                |key| {
                                    if stopped.load(Ordering::Acquire)
                                        || restarts
                                            .get(key)
                                            .and_then(|b| b.retry_at)
                                            .is_some_and(|retry_at| retry_at > Instant::now())
                                    {
                                        return Ok(None);
                                    }
                                    let result = open(key);
                                    if let Err(error) = &result {
                                        if initialized
                                            && isolated
                                            && (restartable(error) || restarts.contains_key(key))
                                        {
                                            restarts.entry(key.clone()).or_default().failed();
                                        }
                                    }
                                    result
                                },
                            )?;
                            if let Some(error) = &failure {
                                if !initialized && topology.sources.is_empty() {
                                    return Err(error.clone());
                                }
                                if previous_open_error.as_ref() != Some(error) {
                                    eprintln!("middy: could not open selected MIDI input: {error}");
                                }
                            }
                            previous_open_error = failure;
                            *current_source.lock().unwrap_or_else(|p| p.into_inner()) = topology
                                .single_source(selected_count)
                                .map(|s| (s.stream.clone(), s.clock.clone()));
                            reconciled_ports = (topology.sources.len() == selected_count)
                                .then(|| Arc::clone(&snapshot.ports));
                        }
                        let mut count = retired_loss;
                        for (_, source) in &topology.sources {
                            if !initialized {
                                source.connection.check_health()?;
                            }
                            count = count.saturating_add(source.connection.dropped_packets());
                        }
                        loss.store(count, Ordering::Relaxed);
                        if !initialized {
                            let _ = ready.send(Ok(()));
                            initialized = true;
                        }
                        discovery.wait(&snapshot.ports, &stopped);
                    }
                    Ok(())
                })();
                if !initialized {
                    let _ = ready.send(result.clone());
                }
                let mut result = result;
                for (_, source) in topology.sources {
                    let diagnostics = source.connection.diagnostics();
                    if let Err(error) = source.close(Retirement::Close) {
                        if result.is_ok() {
                            result = Err(error);
                        }
                    }
                    retired_loss = retired_loss.saturating_add(diagnostics.dropped_packets());
                }
                loss.store(retired_loss, Ordering::Relaxed);
                if let Err(error) = &result {
                    *thread_failure
                        .operation
                        .lock()
                        .unwrap_or_else(|p| p.into_inner()) = "follow MIDI inputs".into();
                    thread_failure
                        .error
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .get_or_insert_with(|| error.clone());
                }
                result.map(|_| self)
            })
            .map_err(|e| Error::Worker(e.to_string()))?;
        match started
            .recv()
            .map_err(|_| Error::Worker("input discovery stopped during startup".into()))?
        {
            Ok(()) => Ok(AllInputConnection {
                single,
                pending,
                stop,
                scanner,
                thread: Some(thread),
                failure,
                clock,
                dropped,
                activity,
                ingress,
            }),
            Err(error) => {
                let _ = thread.join();
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_releases_capacity_and_failed_addition_preserves_active_inputs() {
        use std::cell::Cell;
        let key = |id| PortKey {
            name: format!("port {id}"),
            id,
        };
        let mut topology = Topology {
            sources: vec![(key(0), 0), (key(1), 1)],
        };
        let active = Cell::new(2);
        let failure = topology
            .update(
                vec![key(1), key(2), key(3)],
                |_| {
                    active.set(active.get() - 1);
                    Ok(())
                },
                |key| {
                    if active.get() == 2 {
                        return Err(Error::Busy);
                    }
                    active.set(active.get() + 1);
                    Ok(Some(key.id))
                },
            )
            .unwrap();
        assert_eq!(failure, Some(Error::Busy));
        assert_eq!(topology.sources, [(key(1), 1), (key(2), 2)]);
    }
    #[test]
    fn discovery_attaches_new_ports_and_retires_only_removed_connections() {
        let a = PortKey {
            name: "Keyboard".into(),
            id: 1,
        };
        let b = PortKey {
            name: "Keyboard".into(),
            id: 2,
        };
        let mut topology = Topology {
            sources: Vec::new(),
        };
        let mut serial = 0;
        let mut open = |_: &PortKey| {
            serial += 1;
            Ok(Some(serial))
        };
        let mut removed = Vec::new();
        let mut retire = |source| {
            removed.push(source);
            Ok(())
        };
        assert_eq!(topology.single_source(0), None);
        topology
            .update(vec![a.clone()], &mut retire, &mut open)
            .unwrap();
        assert_eq!(topology.single_source(1), Some(&1));
        assert_eq!(topology.single_source(2), None);
        topology
            .update(vec![a.clone(), b.clone()], &mut retire, &mut open)
            .unwrap();
        assert_eq!(topology.single_source(2), None);
        assert_eq!(
            topology
                .sources
                .iter()
                .map(|(_, id)| *id)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        topology
            .update(vec![b.clone()], &mut retire, &mut open)
            .unwrap();
        assert_eq!(topology.single_source(1), Some(&2));
        topology.update(vec![a, b], &mut retire, &mut open).unwrap();
        assert_eq!(removed, [1]);
        assert_eq!(
            topology
                .sources
                .iter()
                .map(|(_, id)| *id)
                .collect::<Vec<_>>(),
            [2, 3]
        );
    }
}
