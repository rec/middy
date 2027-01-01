use crate::messages::Message;
use crate::messages::PrimitiveMessage;
use crate::{archive, events, transport::Encoding, ump};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, Read};
use std::time::Duration;

/// Selection, address changes and stopping conditions for a single forwarding route.
#[derive(Clone, Copy, Default)]
pub struct ForwardOptions<'a> {
    /// Only forward messages on this channel (1 through 16).
    pub channel: Option<u8>,
    /// Only forward messages in this UMP group (1 through 16).
    pub group: Option<u8>,
    /// Change the channel after selection.
    pub remap_channel: Option<u8>,
    /// Change the UMP group after selection.
    pub remap_group: Option<u8>,
    /// Include messages without a channel. By default include them unless filtering by channel.
    pub include_nonchannel: Option<bool>,
    /// Stop after this much time, or run indefinitely if absent.
    pub duration: Option<Duration>,
    /// Allow the caller to stop forwarding between deliveries.
    pub cancel: Option<&'a events::Cancellation>,
}

pub(crate) fn forward_to(
    input: &mut impl crate::drivers::StreamReceiver,
    encoding: Encoding,
    output: &mut impl crate::midi::PlaybackOutput,
    options: ForwardOptions<'_>,
) -> crate::midi::Result<Report> {
    use crate::drivers::Sender;
    if encoding != output.encoding() {
        return Err(crate::drivers::invalid(
            "forwarding requires matching input and output encodings",
        ));
    }
    let route = Route::new(
        "forward".into(),
        input.input_stream()?.into(),
        "output".into(),
        encoding,
        options.channel,
        options.group,
        options.remap_channel,
        options.remap_group,
        options.include_nonchannel,
    )?;
    let mut router = Router::new(vec![route], 128, 8_388_608)?;
    let limit = batch_limit(&router, input, options.cancel).min(output.routing_limit().max(1));
    drive(
        &mut router,
        input,
        |items| output.send_routed(items),
        &mut events::MonotonicClock::default(),
        options.duration,
        options.cancel.unwrap_or(&events::Cancellation::default()),
        limit,
    )
}

fn batch_limit(
    router: &Router,
    receiver: &impl crate::drivers::Receiver,
    cancel: Option<&events::Cancellation>,
) -> usize {
    if cancel.is_none()
        && receiver.supports_routing_batches()
        && router
            .routes
            .iter()
            .all(|r| r.encoding == Encoding::Midi1Bytes)
    {
        128
    } else {
        1
    }
}

#[doc = routing_doc!(run)]
pub fn run(
    router: &mut Router,
    receiver: &mut impl crate::drivers::Receiver,
    outputs: &mut BTreeMap<String, impl crate::drivers::Sender>,
    duration: Option<Duration>,
    cancel: Option<&events::Cancellation>,
) -> crate::midi::Result<Report> {
    let mut limit = batch_limit(router, receiver, cancel);
    for destination in router.destinations() {
        let output = outputs.get(destination).ok_or_else(|| {
            crate::drivers::invalid(&format!(
                "routing destination {destination:?} has no output"
            ))
        })?;
        limit = limit.min(output.routing_limit().max(1));
    }
    drive(
        router,
        receiver,
        |deliveries| {
            outputs
                .get_mut(&deliveries[0].destination)
                .expect("validated routing destination")
                .send_routed(deliveries)
        },
        &mut events::MonotonicClock::default(),
        duration,
        cancel.unwrap_or(&events::Cancellation::default()),
        limit,
    )
}

#[doc = routing_doc!(run_with)]
pub fn run_with(
    router: &mut Router,
    receiver: &mut impl crate::drivers::Receiver,
    mut send: impl FnMut(&Delivery) -> crate::midi::Result<()>,
    clock: &mut impl events::PlaybackClock,
    duration: Option<Duration>,
    cancel: &events::Cancellation,
) -> crate::midi::Result<Report> {
    drive(
        router,
        receiver,
        |items| send(&items[0]).map_err(|e| (0, e)),
        clock,
        duration,
        cancel,
        1,
    )
}

fn drive(
    router: &mut Router,
    receiver: &mut impl crate::drivers::Receiver,
    mut send: impl FnMut(&[Delivery]) -> Result<(), (usize, crate::midi::Error)>,
    clock: &mut impl events::PlaybackClock,
    duration: Option<Duration>,
    cancel: &events::Cancellation,
    limit: usize,
) -> crate::midi::Result<Report> {
    let start = clock.now_ns();
    let mut elapsed = || Duration::from_nanos(clock.now_ns().saturating_sub(start));
    if duration.is_some_and(|d| elapsed() >= d) {
        return Ok(router.snapshot());
    }
    let result = (|| -> crate::midi::Result<()> {
        let mut diagnostic: Option<events::InputItem> = None;
        while !router.report.stopped {
            while router.peek().is_some() {
                if !routing_ready(router, receiver, cancel)? {
                    return Ok(());
                }
                let pending = router.queue.make_contiguous();
                let count = pending
                    .iter()
                    .take(limit)
                    .take_while(|d| d.destination == pending[0].destination && d.wire_bytes <= 3)
                    .count()
                    .max(1);
                let result = send(&pending[..count]);
                let completed = result
                    .as_ref()
                    .map_or_else(|(n, _)| (*n).min(count), |_| count);
                for _ in 0..completed {
                    router.confirm(router.queue[0].id)?;
                }
                if let Err((_, error)) = result {
                    if completed < count && !matches!(error, crate::midi::Error::Closed) {
                        router.fail(router.queue[0].id, &error.to_string())?;
                    }
                    return Err(error);
                }
            }
            if let Some(item) = diagnostic.take() {
                router.feed(&item)?;
                continue;
            }
            let now = elapsed();
            if duration.is_some_and(|d| now >= d) || !routing_ready(router, receiver, cancel)? {
                break;
            }
            let wait = duration
                .map(|d| d.saturating_sub(now))
                .unwrap_or(Duration::from_millis(50))
                .min(Duration::from_millis(50));
            receiver.receive_routed(wait, limit, &mut |item| {
                // A stream diagnostic stops its routes only after deliveries
                // preceding it on the wire have been sent.
                if !router.queue.is_empty() && matches!(item, events::InputItem::Diagnostic(_)) {
                    diagnostic = Some(item);
                    return Ok(false);
                }
                if let Err(error) = router.feed(&item) {
                    if router.report.stopped {
                        return Ok(false);
                    }
                    return Err(error.into());
                }
                // Never wait to fill a batch. Leave room for every possible
                // destination of the next message, even with tight limits.
                let fanout = router.routes.len();
                Ok(!router.report.stopped
                    && router.queue.back().is_none_or(|d| d.wire_bytes <= 3)
                    && router.queue.len() + fanout <= limit.min(router.event_limit)
                    && router.byte_limit - router.report.queued_bytes >= 3 * fanout
                    && !cancel.cancelled()
                    && duration.is_none_or(|d| elapsed() < d))
            })?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        if !crate::drivers::interrupted(&error) || router.report.pending != 0 {
            router.stop(&error.to_string());
        }
        return Err(error);
    }
    Ok(router.snapshot())
}
fn routing_ready(
    router: &mut Router,
    receiver: &impl crate::drivers::Receiver,
    cancel: &events::Cancellation,
) -> crate::midi::Result<bool> {
    if cancel.cancelled() {
        router.stop("cancelled by caller");
        return Ok(false);
    }
    match receiver.check() {
        Ok(()) => Ok(true),
        Err(error) if crate::drivers::input_loss(&error) => {
            router.stop(&error.to_string());
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

#[derive(Clone, Debug)]
#[doc = routing_doc!(Route)]
pub struct Route {
    name: String,
    source: String,
    destination: String,
    encoding: Encoding,
    channel: Option<u8>,
    group: Option<u8>,
    remap_channel: Option<u8>,
    remap_group: Option<u8>,
    include_nonchannel: bool,
}
impl Route {
    #[doc = routing_doc!(Route.name)]
    pub fn name(&self) -> &str {
        &self.name
    }
    #[doc = routing_doc!(Route.source)]
    pub fn source(&self) -> &str {
        &self.source
    }
    #[doc = routing_doc!(Route.destination)]
    pub fn destination(&self) -> &str {
        &self.destination
    }
    #[doc = routing_doc!(Route.encoding)]
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }
    #[doc = routing_doc!(Route.channel)]
    pub fn channel(&self) -> Option<u8> {
        self.channel
    }
    #[doc = routing_doc!(Route.group)]
    pub fn group(&self) -> Option<u8> {
        self.group
    }
    #[doc = routing_doc!(Route.remap_channel)]
    pub fn remap_channel(&self) -> Option<u8> {
        self.remap_channel
    }
    #[doc = routing_doc!(Route.remap_group)]
    pub fn remap_group(&self) -> Option<u8> {
        self.remap_group
    }
    #[doc = routing_doc!(Route.include_nonchannel)]
    pub fn include_nonchannel(&self) -> bool {
        self.include_nonchannel
    }
    #[allow(clippy::too_many_arguments)]
    #[doc = routing_doc!(Route.new)]
    pub fn new(
        name: String,
        source: String,
        destination: String,
        encoding: Encoding,
        channel: Option<u8>,
        group: Option<u8>,
        remap_channel: Option<u8>,
        remap_group: Option<u8>,
        include_nonchannel: Option<bool>,
    ) -> io::Result<Self> {
        if name.is_empty()
            || source.is_empty()
            || destination.is_empty()
            || [channel, group, remap_channel, remap_group]
                .into_iter()
                .flatten()
                .any(|v| !(1..=16).contains(&v))
            || encoding == Encoding::Midi1Bytes && (group.is_some() || remap_group.is_some())
        {
            return Err(invalid(
                "nonempty route identities and valid encoding/channel/group required",
            ));
        }
        Ok(Self {
            name,
            source,
            destination,
            encoding,
            channel,
            group,
            remap_channel,
            remap_group,
            include_nonchannel: include_nonchannel.unwrap_or(channel.is_none()),
        })
    }
}

#[derive(Clone, Debug)]
#[doc = routing_doc!(Delivery)]
pub struct Delivery {
    #[doc = routing_doc!(Delivery.id)]
    pub id: u64,
    #[doc = routing_doc!(Delivery.route)]
    pub route: String,
    #[doc = routing_doc!(Delivery.destination)]
    pub destination: String,
    /// Transformed message, with the original source, timestamp and span.
    pub event: events::Payload,
    #[doc = routing_doc!(Delivery.wire_bytes)]
    pub wire_bytes: usize,
}
#[derive(Clone, Debug, Default)]
#[doc = routing_doc!(RouteReport)]
pub struct RouteReport {
    #[doc = routing_doc!(RouteReport.admitted)]
    pub admitted: u64,
    #[doc = routing_doc!(RouteReport.confirmed)]
    pub confirmed: u64,
    #[doc = routing_doc!(RouteReport.capacity_rejections)]
    pub capacity_rejections: u64,
}
#[derive(Clone, Debug, Default)]
#[doc = routing_doc!(Report)]
pub struct Report {
    #[doc = routing_doc!(Report.received)]
    pub received: u64,
    #[doc = routing_doc!(Report.filtered)]
    pub filtered: u64,
    #[doc = routing_doc!(Report.admitted)]
    pub admitted: u64,
    #[doc = routing_doc!(Report.confirmed)]
    pub confirmed: u64,
    #[doc = routing_doc!(Report.capacity_rejections)]
    pub capacity_rejections: u64,
    #[doc = routing_doc!(Report.pending)]
    pub pending: usize,
    #[doc = routing_doc!(Report.queued_bytes)]
    pub queued_bytes: usize,
    #[doc = routing_doc!(Report.stopped)]
    pub stopped: bool,
    #[doc = routing_doc!(Report.reason)]
    pub reason: Option<String>,
    #[doc = routing_doc!(Report.uncertain_delivery)]
    pub uncertain_delivery: Option<u64>,
    #[doc = routing_doc!(Report.uncertain_route)]
    pub uncertain_route: Option<String>,
    #[doc = routing_doc!(Report.uncertain_destination)]
    pub uncertain_destination: Option<String>,
    #[doc = routing_doc!(Report.routes)]
    pub routes: BTreeMap<String, RouteReport>,
}

#[doc = routing_doc!(Router)]
pub struct Router {
    routes: Vec<Route>,
    queue: VecDeque<Delivery>,
    event_limit: usize,
    byte_limit: usize,
    report: Report,
}
impl Router {
    #[doc = routing_doc!(Router.destinations)]
    pub fn destinations(&self) -> impl Iterator<Item = &str> {
        let mut seen = BTreeSet::new();
        self.routes
            .iter()
            .map(|r| r.destination.as_str())
            .filter(move |destination| seen.insert(*destination))
    }

    fn boundary(&mut self, source: &str, reason: &str) {
        if self
            .routes
            .iter()
            .any(|r| crate::events::source_matches(&r.source, Some(source)))
        {
            self.stop(reason);
        }
    }
    #[doc = routing_doc!(Router.new)]
    pub fn new(routes: Vec<Route>, event_limit: usize, byte_limit: usize) -> io::Result<Self> {
        let mut names = BTreeSet::new();
        let mut destinations = BTreeMap::new();
        if routes.is_empty() || routes.len() > 128 || event_limit == 0 || byte_limit == 0 {
            return Err(invalid(
                "between 1 and 128 routes and positive queue limits required",
            ));
        }
        for r in &routes {
            if !names.insert(&r.name) {
                return Err(invalid("route names must be unique"));
            }
            if destinations
                .insert(&r.destination, r.encoding)
                .is_some_and(|p| p != r.encoding)
            {
                return Err(invalid("one destination cannot use multiple protocols"));
            }
        }
        let report = Report {
            routes: routes
                .iter()
                .map(|r| (r.name.clone(), RouteReport::default()))
                .collect(),
            ..Report::default()
        };
        Ok(Self {
            routes,
            queue: VecDeque::new(),
            event_limit,
            byte_limit,
            report,
        })
    }
    #[doc = routing_doc!(Router.snapshot)]
    pub fn snapshot(&self) -> Report {
        self.report.clone()
    }
    #[doc = routing_doc!(Router.peek)]
    pub fn peek(&self) -> Option<&Delivery> {
        if self.report.stopped {
            None
        } else {
            self.queue.front()
        }
    }
    #[doc = routing_doc!(Router.confirm)]
    pub fn confirm(&mut self, id: u64) -> io::Result<()> {
        self.check_head(id)?;
        let d = self.queue.pop_front().expect("checked queue head");
        self.report.pending -= 1;
        self.report.queued_bytes -= d.wire_bytes;
        self.report.confirmed += 1;
        self.report
            .routes
            .get_mut(&d.route)
            .expect("configured route")
            .confirmed += 1;
        Ok(())
    }
    #[doc = routing_doc!(Router.fail)]
    pub fn fail(&mut self, id: u64, reason: &str) -> io::Result<()> {
        self.check_head(id)?;
        let d = self.queue.front().expect("checked queue head");
        self.report.uncertain_route = Some(d.route.clone());
        self.report.uncertain_destination = Some(d.destination.clone());
        self.report.uncertain_delivery = Some(id);
        self.stop(reason);
        Ok(())
    }
    #[doc = routing_doc!(Router.stop)]
    pub fn stop(&mut self, reason: &str) {
        if !self.report.stopped {
            self.report.stopped = true;
            self.report.reason = Some(reason.chars().take(1024).collect());
        }
    }
    #[doc = routing_doc!(Router.feed)]
    pub fn feed<'a>(&mut self, item: impl Into<events::InputItemRef<'a>>) -> io::Result<()> {
        let event = match item.into() {
            events::InputItemRef::Message(event) => event,
            events::InputItemRef::Diagnostic(d) => {
                self.boundary(&d.stream, &format!("input diagnostic: {}", d.reason));
                return Ok(());
            }
        };
        if self.report.stopped {
            return Err(invalid("router is stopped"));
        }
        if let Err(e) = self.admit(event) {
            self.stop(&e.to_string());
            return Err(e);
        }
        Ok(())
    }
    fn check_head(&self, id: u64) -> io::Result<()> {
        if self.peek().is_none_or(|d| d.id != id) {
            Err(invalid("delivery is not the active queue head"))
        } else {
            Ok(())
        }
    }
    fn admit(&mut self, event: &events::Payload) -> io::Result<()> {
        if event.stream().is_none() {
            return Err(invalid("routing requires a source identity"));
        }
        self.report.received = self
            .report
            .received
            .checked_add(1)
            .ok_or_else(|| invalid("event count exhausted"))?;
        let mut candidates = self
            .routes
            .iter()
            .enumerate()
            .filter(|(_, r)| crate::events::source_matches(&r.source, event.stream()))
            .peekable();
        if candidates.peek().is_none() {
            self.report.filtered += 1;
            return Ok(());
        }
        let info = classify(event)?;
        let mut selected = Vec::new();
        for (i, r) in candidates {
            if info.encoding != r.encoding
                || r.group.is_some_and(|g| Some(g) != info.group)
                || info
                    .channel
                    .is_some_and(|c| r.channel.is_some_and(|s| s != c))
                || info.channel.is_none() && !r.include_nonchannel
            {
                continue;
            }
            if !info.forwardable {
                return Err(invalid("file-only or opaque UMP is not routable"));
            }
            selected.push(i);
        }
        if selected.is_empty() {
            self.report.filtered += 1;
            return Ok(());
        }
        let bytes = match event {
            events::Payload::Message(v) if info.group.is_some() => ump::encode(v)?.len() * 4,
            events::Payload::Message(v) => v.encode()?.len(),
            events::Payload::Ump(_) => info.ump_bytes,
            events::Payload::Command(_) => unreachable!("commands rejected during selection"),
        };
        let total = bytes
            .checked_mul(selected.len())
            .and_then(|v| self.report.queued_bytes.checked_add(v));
        if self
            .queue
            .len()
            .checked_add(selected.len())
            .is_none_or(|v| v > self.event_limit)
            || total.is_none_or(|v| v > self.byte_limit)
        {
            self.report.capacity_rejections += selected.len() as u64;
            for i in &selected {
                self.report
                    .routes
                    .get_mut(&self.routes[*i].name)
                    .expect("configured route")
                    .capacity_rejections += 1;
            }
            return Err(invalid(
                "routing queue capacity exceeded; fan-out was not admitted",
            ));
        }
        self.report
            .admitted
            .checked_add(selected.len() as u64)
            .ok_or_else(|| invalid("delivery count exhausted"))?;
        // Transform before committing any queue state. Encoded lengths do not change.
        let mut deliveries = Vec::with_capacity(selected.len());
        for (n, i) in selected.into_iter().enumerate() {
            let r = &self.routes[i];
            let outgoing = remap(event, r, &info)?
                .with_metadata(event.metadata().cloned().unwrap_or_default())?;
            deliveries.push(Delivery {
                id: self.report.admitted + n as u64,
                route: r.name.clone(),
                destination: r.destination.clone(),
                event: outgoing,
                wire_bytes: bytes,
            });
        }
        for d in deliveries {
            self.report
                .routes
                .get_mut(&d.route)
                .expect("configured route")
                .admitted += 1;
            self.queue.push_back(d);
            self.report.admitted += 1;
        }
        self.report.pending = self.queue.len();
        self.report.queued_bytes = total.expect("checked byte count");
        Ok(())
    }
}

#[derive(Clone, Debug)]
#[doc = routing_doc!(Preview)]
pub struct Preview {
    #[doc = routing_doc!(Preview.complete)]
    pub complete: bool,
    #[doc = routing_doc!(Preview.failure)]
    pub failure: Option<String>,
    #[doc = routing_doc!(Preview.records)]
    pub records: u64,
    #[doc = routing_doc!(Preview.routing)]
    pub routing: Report,
    #[doc = routing_doc!(Preview.examples)]
    pub examples: Vec<Delivery>,
    #[doc = routing_doc!(Preview.omitted_examples)]
    pub omitted_examples: u64,
}
/// Verify the entire archive, even after routing stops. Confirmation here is
/// simulated preview acceptance, never an output send or device acknowledgment.
pub fn preview<R: Read>(
    source: R,
    routes: Vec<Route>,
    event_limit: usize,
    byte_limit: usize,
    payload_limit: usize,
    detail_limit: usize,
) -> io::Result<Preview> {
    if detail_limit == 0 {
        return Err(invalid("positive detail limit required"));
    }
    let mut router = Router::new(routes, event_limit, byte_limit)?;
    let mut result = Preview {
        complete: false,
        failure: None,
        records: 0,
        routing: router.snapshot(),
        examples: Vec::new(),
        omitted_examples: 0,
    };
    let mut unmatched: BTreeSet<_> = router.routes.iter().map(|r| r.source.clone()).collect();
    let mut example_bytes = 0usize;
    let pass = (|| -> io::Result<()> {
        for record in archive::Reader::new(source, payload_limit, false)? {
            let record = record?;
            result.records += 1;
            if let archive::Record::Stream { id, .. } = &record {
                unmatched.retain(|source| !crate::events::source_matches(source, Some(id)));
            }
            if router.report.stopped {
                continue;
            }
            match record {
                archive::Record::Event(e) => {
                    let _ = router.feed(e.as_ref());
                }
                archive::Record::Gap { stream, .. }
                | archive::Record::Discontinuity { stream, .. } => {
                    router.boundary(&stream, "routed source has a gap or discontinuity");
                }
                _ => {}
            }
            while let Some(d) = router.peek() {
                let id = d.id;
                if result.examples.len() < detail_limit
                    && d.wire_bytes <= byte_limit - example_bytes
                {
                    example_bytes += d.wire_bytes;
                    result.examples.push(d.clone());
                } else {
                    result.omitted_examples += 1;
                }
                router.confirm(id)?;
            }
        }
        Ok(())
    })();
    match pass {
        Ok(()) => result.complete = true,
        Err(e)
            if e.kind() == io::ErrorKind::InvalidData
                || e.kind() == io::ErrorKind::UnexpectedEof =>
        {
            result.failure = Some(e.to_string())
        }
        Err(e) => return Err(e),
    }
    if result.complete && !unmatched.is_empty() {
        return Err(invalid("configured source is absent from the archive"));
    }
    result.routing = router.snapshot();
    Ok(result)
}

pub(crate) struct Info {
    encoding: Encoding,
    pub(crate) group: Option<u8>,
    pub(crate) channel: Option<u8>,
    forwardable: bool,
    ump_bytes: usize,
}
pub(crate) fn classify(payload: &events::Payload) -> io::Result<Info> {
    match payload {
        events::Payload::Message(v) => Ok(Info {
            encoding: if v.group().is_some() {
                Encoding::Ump
            } else {
                Encoding::Midi1Bytes
            },
            group: v.group(),
            channel: v.channel(),
            forwardable: true,
            ump_bytes: 0,
        }),
        events::Payload::Command(_) => Err(invalid(
            "compound commands must be explicitly expanded before routing",
        )),
        events::Payload::Ump(v) => {
            let words = ump::encode(v)?;
            let kind = words[0] >> 28;
            Ok(Info {
                encoding: Encoding::Ump,
                ump_bytes: words.len() * 4,
                group: matches!(kind, 1..=5 | 13).then_some(((words[0] >> 24) & 15) as u8 + 1),
                channel: match v {
                    ump::PacketValue::FlexData(v) => v.channel(),
                    _ => matches!(kind, 2 | 4).then_some(((words[0] >> 16) & 15) as u8 + 1),
                },
                forwardable: !matches!(
                    v,
                    ump::PacketValue::Opaque(_)
                        | ump::PacketValue::DeltaClockstamp(_)
                        | ump::PacketValue::DeltaClockstampTicksPerQuarter(_)
                ) && !matches!(v, ump::PacketValue::Stream(v) if matches!(v.status(), 32 | 33)),
            })
        }
    }
}
fn remap(payload: &events::Payload, route: &Route, info: &Info) -> io::Result<events::Payload> {
    match payload {
        events::Payload::Message(v) => {
            let mut v = v.clone();
            if let Some(c) = route.remap_channel.filter(|_| info.channel.is_some()) {
                v = v.with_channel(c.into())?;
            }
            if let Some(g) = route.remap_group.filter(|_| info.group.is_some()) {
                v = v.with_group(g.into())?;
            }
            Ok(v.into())
        }
        events::Payload::Ump(v) if route.remap_group.is_some() || route.remap_channel.is_some() => {
            let mut v = v.clone();
            if let Some(g) = route.remap_group.filter(|_| info.group.is_some()) {
                v = v.with_group(g.into())?;
            }
            if let (Some(channel), ump::PacketValue::FlexData(flex)) = (
                route.remap_channel.filter(|_| info.channel.is_some()),
                &mut v,
            ) {
                flex.set_channel(channel.into())?;
            }
            Ok(events::Payload::Ump(v))
        }
        _ => Ok(payload.clone()),
    }
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

#[derive(Clone, Debug)]
#[doc = routing_doc!(PreviewOptions)]
pub struct PreviewOptions {
    #[doc = routing_doc!(event_limit)]
    pub event_limit: usize,
    #[doc = fields_doc!(byte_limit)]
    pub byte_limit: usize,
    #[doc = fields_doc!(payload_limit)]
    pub payload_limit: usize,
    #[doc = fields_doc!(detail_limit)]
    pub detail_limit: usize,
}
impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            event_limit: 128,
            byte_limit: 8_388_608,
            payload_limit: 1_048_576,
            detail_limit: 128,
        }
    }
}
#[doc = routing_doc!(preview_file)]
pub fn preview_file(
    path: impl AsRef<std::path::Path>,
    routes: Vec<Route>,
    options: &PreviewOptions,
) -> io::Result<Preview> {
    preview(
        std::fs::File::open(path)?,
        routes,
        options.event_limit,
        options.byte_limit,
        options.payload_limit,
        options.detail_limit,
    )
}
