//! Shared selected-output ownership, per-device cleanup and broadcast progress.
use super::OutputState;
use crate::transport::subprocess::RestartBackoff;
use crate::{events::PortInfo, midi, transport};
use std::sync::Arc;
use std::time::Instant;

#[path = "output_recovery.rs"]
mod recovery;
use recovery::Recovery;
pub use recovery::{DeliveryOutcome, OutputGroup, RecoveryReport};

const NO_MATCHING_OUTPUTS: &str = "no matching MIDI outputs";

impl midi::Error {
    /// An unavailable followed output and whether this operation sent nothing.
    #[doc(hidden)]
    pub fn routing_unavailable(&self) -> Option<bool> {
        match self {
            Self::Connect(transport::Error::Invalid(reason)) if reason == NO_MATCHING_OUTPUTS => {
                Some(true)
            }
            Self::BroadcastSend(progress) => match &*progress.cause {
                Self::Shared(_) => Some(progress.completed_ports.is_empty()),
                Self::Send(error) if destination_failed(error) => Some(false),
                _ => None,
            },
            Self::Shared(error) => error.routing_unavailable(),
            _ => None,
        }
    }
}

fn destination_failed(error: &transport::Error) -> bool {
    match error {
        transport::Error::Native(_)
        | transport::Error::Worker(_)
        | transport::Error::Timeout(_)
        | transport::Error::Closed => true,
        transport::Error::CompoundSend { cause, .. } => destination_failed(cause),
        _ => false,
    }
}

struct UnavailableDestination {
    key: transport::PortKey,
    port: PortInfo,
    error: Arc<midi::Error>,
    backoff: RestartBackoff,
}
impl UnavailableDestination {
    fn new(
        key: transport::PortKey,
        port: PortInfo,
        error: Arc<midi::Error>,
        mut backoff: RestartBackoff,
    ) -> Self {
        backoff.failed();
        Self {
            key,
            port,
            error,
            backoff,
        }
    }
}

struct Destination {
    key: transport::PortKey,
    port: PortInfo,
    connection: transport::OutputConnection,
    state: OutputState,
    mpe_touched: bool,
    backoff: RestartBackoff,
    first_route: u64,
}
impl Destination {
    fn transmit(
        &mut self,
        packet: &transport::Packet,
        send: impl FnOnce(&transport::OutputConnection) -> transport::Result<()>,
    ) -> midi::Result<()> {
        if let Err(error) = send(&self.connection) {
            if destination_failed(&error) {
                recovery::forget_uncertain_release(&mut self.state, packet);
            }
            return Err(midi::Error::Send(error));
        }
        self.state.feed_packet(packet)?;
        self.backoff = RestartBackoff::default();
        Ok(())
    }

    fn retire(self) {
        if self.connection.worker_failure().is_none() {
            if let Err(error) = self.close() {
                super::report(&error);
            }
        }
    }

    fn close(mut self) -> midi::Result<()> {
        let mut result = Ok(());
        for packet in std::mem::take(&mut self.state).cleanup() {
            if let Err(error) = self.connection.send(&packet) {
                if result.is_ok() {
                    result = Err(midi::Error::Send(error));
                }
                if self.connection.worker_failure().is_some() {
                    break;
                }
            }
        }
        let closed = self
            .connection
            .close()
            .map(drop)
            .map_err(midi::Error::Transport);
        result.and(closed)
    }
}

// Rust and Python Output share port discovery and per-device cleanup here.
// Pinning the destinations for a phrase is internal to playback.
#[doc(hidden)]
struct Group {
    encoding: transport::Encoding,
    client: Option<transport::Output>,
    patterns: Option<Vec<String>>,
    first: Option<transport::PortKey>,
    recovery: Recovery,
    subprocess: Option<transport::subprocess::SubprocessOptions>,
    scanner: transport::scanner::Subscription,
    revision: Option<u64>,
    reconciled_ports: Option<Arc<Vec<transport::PortKey>>>,
    backend: transport::Backend,
    destinations: Vec<Destination>,
    unavailable: Vec<UnavailableDestination>,
    selected_count: usize,
    pinned: bool,
    failure: Arc<std::sync::OnceLock<Arc<midi::Error>>>,
    generation: u64,
}
impl Group {
    pub fn new(
        client: transport::Output,
        patterns: Option<Vec<String>>,
        subprocess: Option<transport::subprocess::SubprocessOptions>,
        window: Option<std::time::Duration>,
    ) -> midi::Result<Self> {
        if patterns.iter().flatten().any(String::is_empty) {
            return Err(midi::Error::Connect(transport::Error::Invalid(
                "port pattern must not be empty".into(),
            )));
        }
        let backend = client.backend;
        let scanner = transport::scanner::Subscription::new(backend, false, subprocess.clone())
            .map_err(midi::Error::Connect)?;
        let mut group = Self {
            encoding: client.encoding,
            client: Some(client),
            patterns,
            first: None,
            recovery: Recovery::new(window),
            subprocess,
            scanner,
            revision: None,
            reconciled_ports: None,
            backend,
            destinations: Vec::new(),
            unavailable: Vec::new(),
            selected_count: 0,
            pinned: false,
            failure: Arc::default(),
            generation: 0,
        };
        group.refresh()?;
        Ok(group)
    }

    /// Snapshot the complete destination set before the first MPE setup write.
    pub fn pin(&mut self) -> midi::Result<()> {
        if !self.pinned {
            if let Some(destination) = self.unavailable.first() {
                return Err(self.broadcast_error(
                    0,
                    &destination.port,
                    midi::Error::Shared(Arc::clone(&destination.error)),
                ));
            }
            if self.destinations.is_empty() {
                return Err(midi::Error::Connect(transport::Error::Invalid(
                    NO_MATCHING_OUTPUTS.into(),
                )));
            }
            self.pinned = true;
        }
        for destination in &mut self.destinations {
            destination.mpe_touched = false;
        }
        Ok(())
    }

    pub fn unpin(&mut self) {
        if self.pinned {
            for destination in self.destinations.extract_if(.., |destination| {
                self.unavailable.iter().any(|d| d.key == destination.key)
            }) {
                self.recovery.retire(destination);
            }
            for destination in &mut self.destinations {
                destination.mpe_touched = false;
            }
        }
        self.pinned = false;
    }

    /// Attempt cleanup on every original destination, even after a broadcast fails.
    pub fn cleanup_pinned(&mut self, packets: &[transport::Packet]) -> midi::Result<()> {
        let mut failure = None;
        for destination in self.destinations.iter_mut().filter(|d| d.mpe_touched) {
            for packet in packets {
                let result = destination.transmit(packet, |connection| connection.send(packet));
                if let Err(error) = result {
                    failure.get_or_insert(error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
    fn refresh(&mut self) -> midi::Result<()> {
        let snapshot = self.scanner.snapshot().map_err(midi::Error::Connect)?;
        if self
            .reconciled_ports
            .as_ref()
            .is_some_and(|ports| Arc::ptr_eq(ports, &snapshot.ports))
        {
            return Ok(());
        }
        let now = Instant::now();
        if self.revision == Some(snapshot.revision)
            && self
                .unavailable
                .iter()
                .all(|d| d.backoff.retry_at.is_some_and(|retry_at| retry_at > now))
        {
            return Ok(());
        }
        let initial = self.patterns.is_none() && self.first.is_none();
        let visible = match &self.patterns {
            Some(patterns) => snapshot
                .selected(Some(patterns))
                .map_err(midi::Error::Connect)?,
            None if self
                .destinations
                .first()
                .is_some_and(|dest| snapshot.ports.contains(&dest.key)) =>
            {
                vec![self.destinations[0].key.clone()]
            }
            None => recovery::first_port(&mut self.first, &snapshot.ports)
                .into_iter()
                .collect(),
        };
        let visible_keys: std::collections::HashSet<_> = visible.iter().collect();
        for removed in self
            .destinations
            .extract_if(.., |dest| !visible_keys.contains(&dest.key))
        {
            self.recovery.retire(removed);
        }
        let total_ports = visible.len();
        let mut unavailable = std::mem::take(&mut self.unavailable);
        self.selected_count = total_ports;
        let connected: std::collections::HashSet<_> = self
            .destinations
            .iter()
            .map(|dest| dest.key.clone())
            .collect();
        for key in visible {
            if connected.contains(&key) {
                continue;
            }
            let backoff = if let Some(index) = unavailable.iter().position(|d| d.key == key) {
                let destination = unavailable.swap_remove(index);
                if destination.backoff.retry_at.is_some_and(|t| t > now) {
                    self.unavailable.push(destination);
                    continue;
                }
                destination.backoff
            } else {
                RestartBackoff::default()
            };
            let info = PortInfo::new(key.name.clone(), self.backend, key.id)?;
            let options = transport::OutputOptions {
                backend: Some(self.backend),
                encoding: self.encoding,
            };
            let opened = (|| {
                let child = if let Some(options_worker) = &self.subprocess {
                    transport::Output::new_subprocess(options, options_worker.clone())
                } else {
                    transport::Output::new(options)
                }
                .map_err(midi::Error::Init)?;
                let snapshots = child.ports().map_err(midi::Error::Connect)?;
                let selected = if initial {
                    snapshots
                        .first()
                        .filter(|port| port.name() == key.name && port.backend_id() == key.id)
                } else {
                    key.resolve(&snapshots).map_err(midi::Error::Connect)?
                }
                .ok_or_else(|| {
                    midi::Error::Connect(transport::Error::Invalid(
                        "selected MIDI output disappeared before connection".into(),
                    ))
                })?;
                let connection = child.connect(selected).map_err(midi::Error::Connect)?;
                self.recovery.restore(&key, &connection, &snapshot.ports)?;
                Ok::<_, midi::Error>(connection)
            })();
            match opened {
                Ok(connection) => {
                    self.generation += 1;
                    self.destinations.push(Destination {
                        key,
                        port: info,
                        connection,
                        state: OutputState::default(),
                        mpe_touched: false,
                        backoff,
                        first_route: self.generation,
                    });
                }
                Err(error) => {
                    self.unavailable.push(UnavailableDestination::new(
                        key,
                        info,
                        Arc::new(error),
                        backoff,
                    ));
                }
            }
        }
        self.reconciled_ports = (self.destinations.len() == total_ports).then_some(snapshot.ports);
        self.revision = Some(snapshot.revision);
        self.recovery
            .availability(self.destinations.is_empty() || !self.unavailable.is_empty());
        Ok(())
    }
    fn broadcast(
        &mut self,
        check: impl Fn(&OutputState) -> std::io::Result<()>,
        mut send: impl FnMut(&mut Destination) -> midi::Result<()>,
    ) -> midi::Result<()> {
        for destination in &self.destinations {
            check(&destination.state)?;
        }
        for i in 0..self.destinations.len() {
            self.destinations[i].mpe_touched |= self.pinned;
            if let Err(cause) = send(&mut self.destinations[i]) {
                return Err(self.handle_send_failure(i, cause));
            }
        }
        if let Some(destination) = self.unavailable.first() {
            return Err(self.broadcast_error(
                self.destinations.len(),
                &destination.port,
                midi::Error::Shared(Arc::clone(&destination.error)),
            ));
        }
        if self.destinations.is_empty() {
            return Err(midi::Error::Connect(transport::Error::Invalid(
                NO_MATCHING_OUTPUTS.into(),
            )));
        }
        Ok(())
    }

    fn handle_send_failure(&mut self, index: usize, cause: midi::Error) -> midi::Error {
        let recoverable = match &cause {
            midi::Error::Send(error) if destination_failed(error) => {
                Some(Arc::new(midi::Error::Send(error.clone())))
            }
            _ => None,
        };
        let error = self.broadcast_error(index, &self.destinations[index].port, cause);
        let Some(recoverable) = recoverable else {
            return self.fail(error);
        };
        let destination = &mut self.destinations[index];
        self.unavailable.push(UnavailableDestination::new(
            destination.key.clone(),
            destination.port.clone(),
            recoverable,
            std::mem::take(&mut destination.backoff),
        ));
        self.reconciled_ports = None;
        if !self.pinned {
            self.recovery.retire(self.destinations.remove(index));
            self.recovery.availability(true);
        }
        error
    }

    fn fail(&mut self, error: midi::Error) -> midi::Error {
        midi::Error::Shared(Arc::clone(self.failure.get_or_init(|| Arc::new(error))))
    }

    fn broadcast_error(
        &self,
        completed: usize,
        port: &PortInfo,
        cause: midi::Error,
    ) -> midi::Error {
        midi::Error::BroadcastSend(Box::new(midi::BroadcastSendError {
            completed_ports: self.destinations[..completed]
                .iter()
                .map(|p| p.port.clone())
                .collect(),
            failed_port: port.clone(),
            total_ports: self.selected_count,
            cause: Box::new(cause),
        }))
    }
    fn send(&mut self, packet: &transport::Packet) -> midi::Result<()> {
        transport::validate_packet(self.encoding, packet).map_err(midi::Error::Send)?;
        self.broadcast(
            |state| state.check_packet(packet),
            |destination| destination.transmit(packet, |connection| connection.send(packet)),
        )
    }

    fn send_routed(
        &mut self,
        packet: &transport::Packet,
        dispatch: crate::routing::Dispatch<'_>,
        action: Option<crate::routing::notes::NoteAction>,
    ) -> midi::Result<bool> {
        use crate::routing::Dispatch;
        let stamp = match dispatch {
            Dispatch::Routed(_) => return self.send(packet).map(|()| true),
            Dispatch::Release(0) => return self.send(packet).map(|()| true),
            Dispatch::Release(stamp) => stamp,
        };
        let Some(action) = action else {
            return self.send(packet).map(|()| true);
        };
        transport::validate_packet(self.encoding, packet).map_err(midi::Error::Send)?;
        let mut sent = false;
        // Retired ports own their cleanup. A returning port starts a new
        // generation, and must never receive releases for its old holds.
        for index in 0..self.destinations.len() {
            let destination = &mut self.destinations[index];
            if destination.first_route > stamp || !destination.state.would_release(action) {
                continue;
            }
            if let Err(cause) = destination.transmit(packet, |connection| connection.send(packet)) {
                return Err(self.handle_send_failure(index, cause));
            }
            sent = true;
        }
        Ok(sent)
    }
    fn send_byte_batch(
        &mut self,
        packets: &[Vec<u8>],
        mut dispatch: Option<&mut Option<Instant>>,
    ) -> midi::Result<()> {
        self.broadcast(
            |state| state.check_packets(packets.iter().map(Vec::as_slice)),
            |destination| {
                let result = destination.connection.send_byte_batch_with_timing(
                    packets,
                    transport::SendReply::recv,
                    dispatch.as_deref_mut(),
                );
                let completed = match &result {
                    Ok(()) => packets.len(),
                    Err(transport::Error::CompoundSend {
                        completed_messages, ..
                    }) => completed_messages.unwrap_or(0),
                    Err(_) => 0,
                };
                for bytes in packets.iter().take(completed) {
                    destination.state.feed(bytes)?;
                }
                if result.is_ok() {
                    destination.backoff = RestartBackoff::default();
                } else if let Some(bytes) = packets.get(completed) {
                    recovery::forget_uncertain_release(
                        &mut destination.state,
                        &transport::Packet::Bytes(bytes.clone()),
                    );
                }
                result.map_err(midi::Error::Send)
            },
        )
    }
    fn close_destinations(&mut self) -> midi::Result<()> {
        let mut failure = None;
        for destination in self.destinations.drain(..) {
            if let Err(error) = destination.close() {
                if failure.is_none() {
                    failure = Some(error);
                } else {
                    super::report(&error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
    pub fn close(mut self) -> midi::Result<transport::Output> {
        let result = self.close_destinations();
        let client = self.client.take().ok_or(midi::Error::Closed)?;
        result.map(|_| client)
    }
}
impl Drop for Group {
    fn drop(&mut self) {
        if let Err(error) = self.close_destinations() {
            super::report(&error);
        }
    }
}
