//! Shared selected-output ownership, per-device cleanup and broadcast progress.
use super::OutputState;
use crate::{events::PortInfo, messages::PrimitiveMessage, midi, transport};
use std::sync::Arc;

struct Destination {
    key: transport::PortKey,
    port: PortInfo,
    connection: transport::OutputConnection,
    state: OutputState,
    mpe_touched: bool,
}
impl Destination {
    fn close(mut self) -> midi::Result<()> {
        let mut result = Ok(());
        for message in std::mem::take(&mut self.state).cleanup() {
            if let Err(error) = self
                .connection
                .send(&transport::Packet::Bytes(message.encode()?))
            {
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

/// Internal shared sender for the Rust API and Python binding.
#[doc(hidden)]
pub struct OutputGroup {
    encoding: transport::Encoding,
    client: Option<transport::Output>,
    patterns: Vec<String>,
    subprocess: Option<transport::subprocess::SubprocessOptions>,
    scanner: transport::scanner::Subscription,
    revision: Option<u64>,
    reconciled_ports: Option<Arc<Vec<transport::PortKey>>>,
    backend: transport::Backend,
    destinations: Vec<Destination>,
    unavailable: Option<(PortInfo, Arc<midi::Error>)>,
    selected_count: usize,
    pinned: bool,
    failure: Option<Arc<midi::Error>>,
}
impl OutputGroup {
    pub fn new(
        client: transport::Output,
        patterns: Vec<String>,
        subprocess: Option<transport::subprocess::SubprocessOptions>,
    ) -> midi::Result<Self> {
        if patterns.iter().any(String::is_empty) {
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
            subprocess,
            scanner,
            revision: None,
            reconciled_ports: None,
            backend,
            destinations: Vec::new(),
            unavailable: None,
            selected_count: 0,
            pinned: false,
            failure: None,
        };
        group.refresh()?;
        Ok(group)
    }
    pub fn failure(&self) -> Option<Arc<midi::Error>> {
        self.failure.clone()
    }

    /// Snapshot the complete destination set before the first MPE setup write.
    pub fn pin(&mut self) -> midi::Result<()> {
        if let Some(error) = &self.failure {
            return Err(midi::Error::Shared(Arc::clone(error)));
        }
        if !self.pinned {
            if let Err(error) = self.refresh() {
                return Err(self.fail(error));
            }
            if let Some((port, error)) = &self.unavailable {
                return Err(self.broadcast_error(0, port, midi::Error::Shared(Arc::clone(error))));
            }
            if self.destinations.is_empty() {
                return Err(midi::Error::Connect(transport::Error::Invalid(
                    "no matching MIDI outputs".into(),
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
                let result = destination
                    .connection
                    .send(packet)
                    .map_err(midi::Error::Send)
                    .and_then(|()| {
                        if let transport::Packet::Bytes(bytes) = packet {
                            destination.state.feed(bytes)?;
                        }
                        Ok(())
                    });
                if let Err(error) = result {
                    failure.get_or_insert(error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
    fn refresh(&mut self) -> midi::Result<()> {
        let snapshot = self.scanner.snapshot().map_err(midi::Error::Connect)?;
        if self.revision == Some(snapshot.revision)
            || self
                .reconciled_ports
                .as_ref()
                .is_some_and(|ports| Arc::ptr_eq(ports, &snapshot.ports))
        {
            return Ok(());
        }
        let visible = snapshot
            .selected(Some(&self.patterns))
            .map_err(midi::Error::Connect)?;
        let visible_keys: std::collections::HashSet<_> = visible.iter().collect();
        for removed in self
            .destinations
            .extract_if(.., |dest| !visible_keys.contains(&dest.key))
        {
            if let Err(error) = removed.close() {
                super::report(&error);
            }
        }
        let total_ports = visible.len();
        self.unavailable = None;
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
                let selected = key
                    .resolve(&snapshots)
                    .map_err(midi::Error::Connect)?
                    .ok_or_else(|| {
                        midi::Error::Connect(transport::Error::Invalid(
                            "selected MIDI output disappeared before connection".into(),
                        ))
                    })?;
                child.connect(selected).map_err(midi::Error::Connect)
            })();
            match opened {
                Ok(connection) => self.destinations.push(Destination {
                    key,
                    port: info,
                    connection,
                    state: OutputState::default(),
                    mpe_touched: false,
                }),
                Err(error) => {
                    self.unavailable.get_or_insert((info, Arc::new(error)));
                }
            }
        }
        self.reconciled_ports = (self.destinations.len() == total_ports).then_some(snapshot.ports);
        self.revision = Some(snapshot.revision);
        Ok(())
    }
    fn broadcast(
        &mut self,
        check: impl Fn(&OutputState) -> std::io::Result<()>,
        mut send: impl FnMut(&mut Destination) -> midi::Result<()>,
    ) -> midi::Result<()> {
        if let Some(error) = &self.failure {
            return Err(midi::Error::Shared(Arc::clone(error)));
        }
        if !self.pinned {
            if let Err(error) = self.refresh() {
                return Err(self.fail(error));
            }
        }
        for destination in &self.destinations {
            check(&destination.state)?;
        }
        for i in 0..self.destinations.len() {
            self.destinations[i].mpe_touched |= self.pinned;
            if let Err(cause) = send(&mut self.destinations[i]) {
                let error = self.broadcast_error(i, &self.destinations[i].port, cause);
                return Err(self.fail(error));
            }
        }
        if let Some((port, error)) = &self.unavailable {
            return Err(self.broadcast_error(
                self.destinations.len(),
                port,
                midi::Error::Shared(Arc::clone(error)),
            ));
        }
        if self.destinations.is_empty() {
            return Err(midi::Error::Connect(transport::Error::Invalid(
                "no matching MIDI outputs".into(),
            )));
        }
        Ok(())
    }

    fn fail(&mut self, error: midi::Error) -> midi::Error {
        let error = Arc::new(error);
        self.failure = Some(Arc::clone(&error));
        midi::Error::Shared(error)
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
    pub fn send(&mut self, packet: &transport::Packet) -> midi::Result<()> {
        transport::validate_packet(self.encoding, packet).map_err(midi::Error::Send)?;
        self.broadcast(
            |state| match packet {
                transport::Packet::Bytes(bytes) => {
                    state.check_packets(std::iter::once(bytes.as_slice()))
                }
                _ => Ok(()),
            },
            |destination| {
                destination
                    .connection
                    .send(packet)
                    .map_err(midi::Error::Send)?;
                if let transport::Packet::Bytes(bytes) = packet {
                    destination.state.feed(bytes)?;
                }
                Ok(())
            },
        )
    }
    pub fn send_byte_batch(&mut self, packets: &[Vec<u8>]) -> midi::Result<()> {
        self.broadcast(
            |state| state.check_packets(packets.iter().map(Vec::as_slice)),
            |destination| {
                let result = destination.connection.send_byte_batch(packets);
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
impl Drop for OutputGroup {
    fn drop(&mut self) {
        if let Err(error) = self.close_destinations() {
            super::report(&error);
        }
    }
}
