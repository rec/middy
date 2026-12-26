use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;

use crate::transport::Encoding;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[doc = topology_doc!(Endpoint)]
pub struct Endpoint {
    backend: String,
    encoding: Encoding,
    direction: String,
    backend_id: u64,
    name: String,
}
impl Endpoint {
    #[doc = topology_doc!(Endpoint.from_port)]
    pub fn from_port(port: &crate::transport::Port) -> io::Result<Self> {
        Self::new(
            format!("{:?}", port.backend()),
            port.backend().encoding(),
            if port.input { "input" } else { "output" }.into(),
            port.backend_id(),
            port.name().into(),
        )
    }

    #[doc = topology_doc!(Endpoint.new)]
    pub fn new(
        backend: String,
        encoding: Encoding,
        direction: String,
        backend_id: u64,
        name: String,
    ) -> io::Result<Self> {
        if backend.is_empty() || !matches!(direction.as_str(), "input" | "output") {
            return Err(invalid(
                "nonempty backend and input/output direction required",
            ));
        }
        Ok(Self {
            backend,
            encoding,
            direction,
            backend_id,
            name,
        })
    }
    #[doc = topology_doc!(Endpoint.backend)]
    pub fn backend(&self) -> &str {
        &self.backend
    }
    #[doc = topology_doc!(Endpoint.encoding)]
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }
    #[doc = topology_doc!(Endpoint.direction)]
    pub fn direction(&self) -> &str {
        &self.direction
    }
    #[doc = topology_doc!(Endpoint.backend_id)]
    pub fn backend_id(&self) -> u64 {
        self.backend_id
    }
    #[doc = topology_doc!(Endpoint.name)]
    pub fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Clone, Debug)]
#[doc = topology_doc!(PortCount)]
pub struct PortCount {
    #[doc = topology_doc!(PortCount.endpoint)]
    pub endpoint: Endpoint,
    #[doc = topology_doc!(PortCount.count)]
    pub count: usize,
}
#[derive(Clone, Debug)]
#[doc = topology_doc!(Change)]
pub struct Change {
    #[doc = topology_doc!(Change.kind)]
    pub kind: &'static str,
    #[doc = topology_doc!(Change.endpoint)]
    pub endpoint: Endpoint,
    #[doc = topology_doc!(Change.count)]
    pub count: usize,
}
#[derive(Clone, Debug)]
#[doc = topology_doc!(Delta)]
pub struct Delta {
    #[doc = topology_doc!(Delta.generation)]
    pub generation: u64,
    #[doc = topology_doc!(Delta.added)]
    pub added: usize,
    #[doc = topology_doc!(Delta.removed)]
    pub removed: usize,
    #[doc = topology_doc!(Delta.changes)]
    pub changes: Vec<Change>,
    #[doc = topology_doc!(Delta.omitted_changes)]
    pub omitted_changes: usize,
}
#[derive(Clone, Debug)]
#[doc = topology_doc!(Report)]
pub struct Report {
    #[doc = topology_doc!(Report.generation)]
    pub generation: u64,
    #[doc = topology_doc!(Report.port_count)]
    pub port_count: usize,
    #[doc = topology_doc!(Report.ports)]
    pub ports: Vec<PortCount>,
    #[doc = topology_doc!(Report.last)]
    pub last: Option<Delta>,
    #[doc = topology_doc!(Report.history)]
    pub history: Vec<Delta>,
    #[doc = topology_doc!(Report.omitted_history)]
    pub omitted_history: u64,
    #[doc = topology_doc!(Report.stopped)]
    pub stopped: bool,
    #[doc = topology_doc!(Report.reason)]
    pub reason: Option<String>,
}

#[doc = topology_doc!(Tracker)]
pub struct Tracker {
    ports: BTreeMap<Endpoint, usize>,
    port_limit: usize,
    detail_limit: usize,
    history_limit: usize,
    generation: u64,
    last: Option<Delta>,
    history: VecDeque<Delta>,
    omitted_history: u64,
    reason: Option<String>,
}
impl Tracker {
    #[doc = topology_doc!(Tracker.new)]
    pub fn new(port_limit: usize, detail_limit: usize, history_limit: usize) -> io::Result<Self> {
        if port_limit == 0 || detail_limit == 0 || history_limit == 0 {
            return Err(invalid("positive topology limits required"));
        }
        Ok(Self {
            ports: BTreeMap::new(),
            port_limit,
            detail_limit,
            history_limit,
            generation: 0,
            last: None,
            history: VecDeque::new(),
            omitted_history: 0,
            reason: None,
        })
    }
    #[doc = topology_doc!(Tracker.observe)]
    pub fn observe(&mut self, ports: Vec<Endpoint>) -> io::Result<Report> {
        if self.reason.is_some() {
            return Err(invalid("topology tracker is stopped"));
        }
        if ports.len() > self.port_limit {
            self.stop("topology port limit exceeded; complete scan rejected");
            return Err(invalid(self.reason.as_deref().expect("stopped tracker")));
        }
        let Some(generation) = self.generation.checked_add(1) else {
            self.stop("topology generation exhausted");
            return Err(invalid("topology generation exhausted"));
        };
        let mut next = BTreeMap::new();
        for p in ports {
            *next.entry(p).or_insert(0usize) += 1;
        }
        let mut delta = Delta {
            generation,
            added: 0,
            removed: 0,
            changes: Vec::new(),
            omitted_changes: 0,
        };
        // The first complete scan establishes a baseline, not device arrivals.
        if self.generation != 0 {
            let keys: BTreeSet<_> = self.ports.keys().chain(next.keys()).collect();
            for key in keys {
                let old = self.ports.get(key).copied().unwrap_or(0);
                let new = next.get(key).copied().unwrap_or(0);
                let (kind, count) = if new > old {
                    delta.added += new - old;
                    ("added", new - old)
                } else if old > new {
                    delta.removed += old - new;
                    ("removed", old - new)
                } else {
                    continue;
                };
                if delta.changes.len() < self.detail_limit {
                    delta.changes.push(Change {
                        kind,
                        endpoint: key.clone(),
                        count,
                    });
                } else {
                    delta.omitted_changes += 1;
                }
            }
        }
        if delta.added != 0 || delta.removed != 0 {
            if self.history.len() == self.history_limit {
                self.history.pop_front();
                self.omitted_history += 1;
            }
            self.history.push_back(delta.clone());
        }
        self.generation = generation;
        self.ports = next;
        self.last = Some(delta);
        Ok(self.snapshot())
    }
    #[doc = topology_doc!(Tracker.stop)]
    pub fn stop(&mut self, reason: &str) {
        if self.reason.is_none() {
            self.reason = Some(reason.chars().take(1024).collect());
        }
    }
    #[doc = topology_doc!(Tracker.snapshot)]
    pub fn snapshot(&self) -> Report {
        Report {
            generation: self.generation,
            port_count: self.ports.values().sum(),
            ports: self
                .ports
                .iter()
                .map(|(p, c)| PortCount {
                    endpoint: p.clone(),
                    count: *c,
                })
                .collect(),
            last: self.last.clone(),
            history: self.history.iter().cloned().collect(),
            omitted_history: self.omitted_history,
            stopped: self.reason.is_some(),
            reason: self.reason.clone(),
        }
    }
}
fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}
