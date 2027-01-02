use crate::messages::{AnyMessage, Message, PrimitiveMessage};
use crate::{archive, events, transport::Encoding, ump};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, Read};
use std::time::Duration;

#[path = "routing_recovery.rs"]
mod recovery;
use recovery::OfflineOutputs;
#[doc(hidden)]
pub use recovery::{Dispatch, RouteGenerations};
mod held;
#[cfg(test)]
mod held_tests;
pub(crate) mod notes;
mod transform;
use held::Held;
pub use transform::ForwardMessages;
use transform::Pairs;
pub(crate) use transform::Transform;
#[cfg(any(target_os = "macos", feature = "inline-forward"))]
pub(crate) mod inline;
#[cfg(any(target_os = "macos", feature = "inline-forward"))]
#[doc(hidden)]
pub type InlineSend = Box<dyn FnMut(&Delivery) -> Option<crate::midi::Result<()>> + Send>;

const RECONNECT_WINDOW: Duration = Duration::from_millis(500);
const ROUTING_POLL: Duration = Duration::from_millis(50);

/// Selection, address changes and stopping conditions for a single forwarding route.
#[derive(Clone, Copy)]
pub struct ForwardOptions<'a> {
    /// With a transform, remember the emitted notes and release them in press order.
    /// Set false to send every key release through the transform instead.
    pub pair_notes: bool,
    /// Only forward messages on this channel (1 through 16).
    pub channel: Option<u8>,
    /// Only forward messages in this UMP group (1 through 16).
    pub group: Option<u8>,
    /// Change the channel after selection.
    pub to_channel: Option<u8>,
    /// Change the UMP group after selection.
    pub to_group: Option<u8>,
    /// Include messages without a channel. By default include them unless filtering by channel.
    pub include_system: Option<bool>,
    /// Stop after this much time, or run indefinitely if absent.
    pub duration: Option<Duration>,
    /// Allow the caller to stop forwarding between deliveries.
    pub cancel: Option<&'a events::Cancellation>,
    /// Keep channel voice deliveries this long while a followed output is absent.
    /// The default is 500 ms. Zero disables replay.
    pub reconnect_window: Option<Duration>,
}

impl Default for ForwardOptions<'_> {
    fn default() -> Self {
        Self {
            pair_notes: true,
            channel: None,
            group: None,
            to_channel: None,
            to_group: None,
            include_system: None,
            duration: None,
            cancel: None,
            reconnect_window: None,
        }
    }
}

#[derive(Debug)]
#[doc = routing_doc!(RoutingError)]
pub struct RoutingError {
    /// Cumulative progress across all destinations, including recovery.
    pub report: Box<Report>,
    /// The original failure.
    pub cause: crate::midi::Error,
}

impl std::fmt::Display for RoutingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.cause.fmt(f)
    }
}

impl std::error::Error for RoutingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

pub(crate) fn forward_to(
    input: &mut impl crate::drivers::Receiver,
    stream: String,
    encoding: Encoding,
    output: &mut impl crate::midi::PlaybackOutput,
    options: ForwardOptions<'_>,
    transform: Option<&mut Transform<'_>>,
) -> Result<Report, RoutingError> {
    use crate::drivers::Sender;
    let mut router = (|| -> crate::midi::Result<Router> {
        let route = Route::new("forward", stream, "output")?
            .with_encoding(encoding)?
            .with_channel(options.channel)?
            .with_group(options.group)?
            .with_to_channel(options.to_channel)?
            .with_to_group(options.to_group)?
            .with_include_system(options.include_system);
        Ok(Router::new(vec![route])?
            .with_reconnect_window(options.reconnect_window.unwrap_or(RECONNECT_WINDOW)))
    })()
    .map_err(|cause| RoutingError {
        report: Box::default(),
        cause,
    })?;
    if encoding != output.encoding() {
        return Err(RoutingError {
            report: Box::new(router.snapshot()),
            cause: crate::drivers::invalid(
                "forwarding requires matching input and output encodings",
            ),
        });
    }
    let limit = if transform.is_some() {
        1
    } else {
        batch_limit(&router, input, options.cancel).min(output.routing_limit().max(1))
    };
    if transform.is_some() && options.pair_notes {
        router.pairs = Some(Pairs::new(output.channel()));
    }
    let held =
        (input.follows_ports() || transform.is_some()).then(|| Held::new([("output", &*output)]));
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    let inline = (transform.is_none() && inline::enabled())
        .then(|| crate::midi::PlaybackOutput::inline_send(output))
        .flatten();
    let result = drive(
        &mut router,
        input,
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        inline,
        |items, dispatch| output.send_routed_stamped(items, dispatch),
        &mut events::MonotonicClock::default(),
        DriveOptions {
            duration: options.duration,
            transform,
            cancel: options.cancel.unwrap_or(&events::Cancellation::default()),
            limit,
            held,
            recover_output: true,
        },
    );
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    output.finish_inline();
    result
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
) -> Result<Report, RoutingError> {
    run_routes(router, receiver, outputs, duration, cancel, None)
}

/// Bridge for Python's single-route forward_to callback.
#[doc(hidden)]
pub fn run_transformed(
    router: &mut Router,
    receiver: &mut impl crate::drivers::Receiver,
    outputs: &mut BTreeMap<String, impl crate::drivers::Sender>,
    duration: Option<Duration>,
    cancel: Option<&events::Cancellation>,
    pair_notes: bool,
    transform: &mut Transform<'_>,
) -> Result<Report, RoutingError> {
    if router.routes.len() != 1 {
        return Err(RoutingError {
            report: Box::new(router.snapshot()),
            cause: crate::drivers::invalid("forwarding requires one route"),
        });
    }
    router.pairs = pair_notes.then(|| {
        Pairs::new(
            outputs
                .get(&router.routes[0].destination)
                .and_then(crate::drivers::Sender::routing_channel),
        )
    });
    let result = run_routes(router, receiver, outputs, duration, cancel, Some(transform));
    router.pairs = None;
    result
}

fn run_routes(
    router: &mut Router,
    receiver: &mut impl crate::drivers::Receiver,
    outputs: &mut BTreeMap<String, impl crate::drivers::Sender>,
    duration: Option<Duration>,
    cancel: Option<&events::Cancellation>,
    transform: Option<&mut Transform<'_>>,
) -> Result<Report, RoutingError> {
    let mut limit = if transform.is_some() {
        1
    } else {
        batch_limit(router, receiver, cancel)
    };
    for destination in router.destinations() {
        let output = outputs.get(destination).ok_or_else(|| RoutingError {
            report: Box::new(router.snapshot()),
            cause: crate::drivers::invalid(&format!(
                "routing destination {destination:?} has no output"
            )),
        })?;
        limit = limit.min(output.routing_limit().max(1));
    }
    let held = (receiver.follows_ports() || transform.is_some())
        .then(|| Held::new(router.destinations().map(|name| (name, &outputs[name]))));
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    let inline = if transform.is_none() && outputs.len() == 1 && inline::enabled() {
        outputs
            .values_mut()
            .next()
            .and_then(crate::drivers::Sender::inline_send)
    } else {
        None
    };
    drive(
        router,
        receiver,
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        inline,
        |deliveries, dispatch| {
            outputs
                .get_mut(&deliveries[0].destination)
                .expect("validated routing destination")
                .send_routed_stamped(deliveries, dispatch)
        },
        &mut events::MonotonicClock::default(),
        DriveOptions {
            duration,
            cancel: cancel.unwrap_or(&events::Cancellation::default()),
            transform,
            limit,
            held,
            recover_output: true,
        },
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
) -> Result<Report, RoutingError> {
    drive(
        router,
        receiver,
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        None,
        |items, _| send(&items[0]).map(|_| true).map_err(|e| (0, e)),
        clock,
        DriveOptions {
            duration,
            cancel,
            limit: 1,
            transform: None,
            held: None,
            recover_output: false,
        },
    )
}

struct DriveOptions<'a, 'callback> {
    transform: Option<&'a mut Transform<'callback>>,
    duration: Option<Duration>,
    cancel: &'a events::Cancellation,
    limit: usize,
    held: Option<Held>,
    recover_output: bool,
}

// Restore the decoder and unread input even if a custom sender unwinds.
struct RoutingSession<'a, R: crate::drivers::Receiver>(&'a mut R);

impl<R: crate::drivers::Receiver> Drop for RoutingSession<'_, R> {
    fn drop(&mut self) {
        self.0.end_routing();
    }
}

fn drive(
    router: &mut Router,
    receiver: &mut impl crate::drivers::Receiver,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))] inline: Option<InlineSend>,
    send: impl FnMut(&[Delivery], Dispatch<'_>) -> Result<bool, (usize, crate::midi::Error)>,
    clock: &mut impl events::PlaybackClock,
    options: DriveOptions<'_, '_>,
) -> Result<Report, RoutingError> {
    drive_on_platform(
        router,
        receiver,
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        inline,
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        cfg!(target_os = "windows"),
        send,
        clock,
        options,
    )
    .map_err(|cause| RoutingError {
        report: Box::new(router.snapshot()),
        cause,
    })
}

fn drive_on_platform(
    router: &mut Router,
    receiver: &mut impl crate::drivers::Receiver,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))] inline: Option<InlineSend>,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))] inline_on_worker: bool,
    mut send: impl FnMut(&[Delivery], Dispatch<'_>) -> Result<bool, (usize, crate::midi::Error)>,
    clock: &mut impl events::PlaybackClock,
    mut options: DriveOptions<'_, '_>,
) -> crate::midi::Result<Report> {
    let DriveOptions {
        duration,
        cancel,
        limit,
        held: _,
        transform: _,
        recover_output,
    } = options;
    let start = clock.now_ns();
    let mut elapsed = || Duration::from_nanos(clock.now_ns().saturating_sub(start));
    if duration.is_some_and(|d| elapsed() >= d) {
        return Ok(router.snapshot());
    }
    let mut offline = OfflineOutputs::new(options.held.take());
    let mut transform = options.transform.take();
    let mut transform_failed = false;
    if router.report.stopped {
        return Ok(router.snapshot());
    }
    if cancel.cancelled() {
        router.stop("cancelled by caller");
        return Ok(router.snapshot());
    }
    #[cfg(all(feature = "routing-trace", target_os = "macos"))]
    let _priority = crate::routing_trace::qos::Role::Router.enter()?;
    receiver.begin_routing();
    let session = RoutingSession(receiver);
    let receiver = &mut *session.0;
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    let (mut submitted, mut worker) = if inline_on_worker {
        // WinMM forbids multimedia calls on the input callback. The existing
        // routing thread already provides the necessary handoff.
        (
            None,
            inline.filter(|_| !receiver.follows_ports() && receiver.inline_inbox().is_some()),
        )
    } else {
        (
            inline::prefix(
                router,
                receiver,
                inline,
                duration.map(|d| d.saturating_sub(elapsed())),
                cancel,
            )?,
            None,
        )
    };
    let result = (|| -> crate::midi::Result<()> {
        let mut diagnostic: Option<events::InputItem> = None;
        while !router.report.stopped {
            if diagnostic.is_none()
                && !offline.replay(router, receiver, &mut send, &mut elapsed, &options)?
            {
                break;
            }
            while router.peek().is_some() {
                #[cfg(any(target_os = "macos", feature = "inline-forward"))]
                let already_sent = submitted.is_some();
                #[cfg(not(any(target_os = "macos", feature = "inline-forward")))]
                let already_sent = false;
                if !already_sent
                    && (duration.is_some_and(|d| elapsed() >= d)
                        || !routing_ready(router, receiver, cancel)?)
                {
                    return Ok(());
                }
                if router.is_suppressed(&router.queue[0]) {
                    let delivery = router.take_pending();
                    router.record_drop(&delivery);
                    continue;
                }
                if offline.defer_if_waiting(router, &mut elapsed) {
                    continue;
                }
                // Finish a deferred release before a later attack in the same batch.
                let limit = if offline.held.as_ref().is_some_and(|h| h.sharing) {
                    1
                } else {
                    limit
                };
                let generation = RouteGenerations::default();
                let route_dispatch = router
                    .paired_release(router.queue[0].id)
                    .map_or(Dispatch::Routed(&generation), Dispatch::Release);
                let pending = router.queue.make_contiguous();
                let count = pending
                    .iter()
                    .take(limit)
                    .take_while(|d| d.destination == pending[0].destination && d.wire_bytes <= 3)
                    .count()
                    .max(1);
                let dispatch_at = recover_output.then(&mut elapsed);
                let stats = &mut router.report.batch_stats;
                stats.0 += 1;
                stats.1 = stats.1.max(count);
                stats.2 = stats.2.max(pending.len());
                #[cfg(all(feature = "routing-trace", target_os = "macos"))]
                let dispatch = crate::routing_trace::dispatch(count);
                #[cfg(any(target_os = "macos", feature = "inline-forward"))]
                let result = if let Some(error) = submitted.take() {
                    Err((0, error))
                } else if let Some(attempt) = worker.as_mut() {
                    match (count == 1).then(|| attempt(&pending[0])).flatten() {
                        Some(result) => result.map(|_| true).map_err(|e| (0, e)),
                        None => {
                            worker = None;
                            send(&pending[..count], route_dispatch)
                        }
                    }
                } else {
                    send(&pending[..count], route_dispatch)
                };
                #[cfg(not(any(target_os = "macos", feature = "inline-forward")))]
                let result = send(&pending[..count], route_dispatch);
                #[cfg(all(feature = "routing-trace", target_os = "macos"))]
                drop(dispatch);
                let completed = result
                    .as_ref()
                    .map_or_else(|(n, _)| (*n).min(count), |_| count);
                for _ in 0..completed {
                    if let Some(held) = &mut offline.held {
                        held.observe(&router.queue[0], true, route_dispatch);
                    }
                    let sent = router.take_pending();
                    if matches!(result, Ok(false)) {
                        router.record_drop(&sent);
                    } else {
                        router.record_confirmation(&sent, false, route_dispatch.stamp());
                    }
                }
                offline.release(router, &mut send, &mut elapsed, &options)?;
                if let Err((_, error)) = result {
                    if let Some(started) = dispatch_at {
                        match error.routing_unavailable() {
                            Some(true) => {
                                offline.defer_failed(router, count - completed, started, elapsed());
                                continue;
                            }
                            Some(false) => {
                                if completed < count {
                                    let delivery = router.take_pending();
                                    if let Some(held) = &mut offline.held {
                                        held.observe(&delivery, false, route_dispatch);
                                        offline.release(
                                            router,
                                            &mut send,
                                            &mut elapsed,
                                            &options,
                                        )?;
                                    }
                                    router.drop_uncertain(&delivery);
                                }
                                continue;
                            }
                            None => {}
                        }
                    }
                    if completed < count && !matches!(error, crate::midi::Error::Closed) {
                        router.fail(router.queue[0].id, &error.to_string())?;
                    }
                    return Err(error);
                }
            }
            if let Some(item) = diagnostic.take() {
                if offline.held.is_some() && receiver.follows_ports() {
                    if let events::InputItem::Diagnostic(d) = &item {
                        if d.is_recoverable_disconnect() {
                            offline.discard_source(router, &d.stream);
                            if let Some(pairs) = &mut router.pairs {
                                pairs.disconnect(&d.stream);
                            }
                            if d.kind == events::StreamDiagnosticKind::ClockChange {
                                if router.routes_source(&d.stream) {
                                    router.report.disconnections += 1;
                                }
                                offline.held.as_mut().unwrap().disconnect(&d.stream);
                                offline.release(router, &mut send, &mut elapsed, &options)?;
                            }
                            continue;
                        }
                    }
                }
                router.feed(&item)?;
                continue;
            }
            let now = elapsed();
            if duration.is_some_and(|d| now >= d) || !routing_ready(router, receiver, cancel)? {
                break;
            }
            let wait = duration
                .map(|d| d.saturating_sub(now))
                .unwrap_or(ROUTING_POLL)
                .min(ROUTING_POLL);
            receiver.receive_routed(wait, limit, &mut |item| {
                // Handle a disconnect or other diagnostic after the messages
                // that preceded it on the wire.
                if matches!(item, events::InputItem::Diagnostic(_)) {
                    diagnostic = Some(item);
                    return Ok(false);
                }
                if let Some(callback) = transform.as_deref_mut() {
                    let events::InputItem::Message(event) = item else {
                        unreachable!()
                    };
                    let result = router.transform(*event, callback);
                    transform_failed = result.is_err();
                    return result.map(|_| false);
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
    if transform_failed {
        if let Some(held) = &mut offline.held {
            held.disconnect(&router.routes[0].source);
            // A callback error takes precedence over a failed cleanup attempt.
            let _ = offline.release(
                router,
                &mut send,
                &mut elapsed,
                &DriveOptions {
                    transform: None,
                    duration: None,
                    cancel: &events::Cancellation::default(),
                    limit: 1,
                    held: None,
                    recover_output,
                },
            );
        }
    }
    offline.discard(router);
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
    to_channel: Option<u8>,
    to_group: Option<u8>,
    include_system: Option<bool>,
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
    #[doc = routing_doc!(Route.to_channel)]
    pub fn to_channel(&self) -> Option<u8> {
        self.to_channel
    }
    #[doc = routing_doc!(Route.to_group)]
    pub fn to_group(&self) -> Option<u8> {
        self.to_group
    }
    #[doc = routing_doc!(Route.include_system)]
    pub fn include_system(&self) -> bool {
        self.include_system.unwrap_or(self.channel.is_none())
    }
    #[doc = routing_doc!(Route.new)]
    pub fn new(
        name: impl Into<String>,
        source: impl Into<String>,
        destination: impl Into<String>,
    ) -> io::Result<Self> {
        Self {
            name: name.into(),
            source: source.into(),
            destination: destination.into(),
            encoding: Encoding::Midi1Bytes,
            channel: None,
            group: None,
            to_channel: None,
            to_group: None,
            include_system: None,
        }
        .validated()
    }

    /// Change the name of this route.
    pub fn with_name(mut self, name: impl Into<String>) -> io::Result<Self> {
        self.name = name.into();
        self.validated()
    }

    /// Change the source of this route.
    pub fn with_source(mut self, source: impl Into<String>) -> io::Result<Self> {
        self.source = source.into();
        self.validated()
    }

    /// Change the destination of this route.
    pub fn with_destination(mut self, destination: impl Into<String>) -> io::Result<Self> {
        self.destination = destination.into();
        self.validated()
    }

    /// Change the wire encoding. Group settings require UMP.
    pub fn with_encoding(mut self, encoding: Encoding) -> io::Result<Self> {
        self.encoding = encoding;
        self.validated()
    }

    /// Set or clear the MIDI channel filter.
    pub fn with_channel(mut self, channel: impl Into<Option<u8>>) -> io::Result<Self> {
        self.channel = channel.into();
        self.validated()
    }

    /// Set or clear the UMP group filter.
    pub fn with_group(mut self, group: impl Into<Option<u8>>) -> io::Result<Self> {
        self.group = group.into();
        self.validated()
    }

    /// Set or clear the outgoing MIDI channel.
    pub fn with_to_channel(mut self, channel: impl Into<Option<u8>>) -> io::Result<Self> {
        self.to_channel = channel.into();
        self.validated()
    }

    /// Set or clear the outgoing UMP group.
    pub fn with_to_group(mut self, group: impl Into<Option<u8>>) -> io::Result<Self> {
        self.to_group = group.into();
        self.validated()
    }

    /// Set whether to include messages without a channel, or restore the default with None.
    pub fn with_include_system(mut self, include: impl Into<Option<bool>>) -> Self {
        self.include_system = include.into();
        self
    }

    fn validated(self) -> io::Result<Self> {
        if self.name.is_empty()
            || self.source.is_empty()
            || self.destination.is_empty()
            || [self.channel, self.group, self.to_channel, self.to_group]
                .into_iter()
                .flatten()
                .any(|v| !(1..=16).contains(&v))
            || self.encoding == Encoding::Midi1Bytes
                && (self.group.is_some() || self.to_group.is_some())
        {
            return Err(invalid(
                "nonempty route identities and valid encoding/channel/group required",
            ));
        }
        Ok(self)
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
    pub message: events::Payload,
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
    #[doc = routing_doc!(dropped)]
    pub dropped: u64,
    #[doc = routing_doc!(replayed)]
    pub replayed: u64,
}
#[derive(Clone, Debug, Default)]
#[doc = routing_doc!(Report)]
pub struct Report {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[doc(hidden)]
    pub inline_count: u64,
    /// Benchmark counters for attempted sends, largest send and peak pending at send time.
    #[doc(hidden)]
    pub batch_stats: (u64, usize, usize),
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
    #[doc = routing_doc!(dropped)]
    pub dropped: u64,
    #[doc = routing_doc!(replayed)]
    pub replayed: u64,
    #[doc = routing_doc!(disconnections)]
    pub disconnections: u64,
    #[doc = routing_doc!(Report.recovery_sent)]
    pub recovery_sent: u64,
    #[doc = routing_doc!(Report.recovery_dropped)]
    pub recovery_dropped: u64,
    #[doc = routing_doc!(Report.recovery_uncertain)]
    pub recovery_uncertain: u64,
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
#[cfg_attr(any(target_os = "macos", feature = "inline-forward"), derive(Clone))]
pub struct Router {
    pairs: Option<Box<Pairs>>,
    routes: Vec<Route>,
    queue: VecDeque<Delivery>,
    selected_routes: Vec<usize>,
    event_limit: usize,
    byte_limit: usize,
    reconnect_window: Duration,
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

    fn routes_source(&self, source: &str) -> bool {
        self.routes
            .iter()
            .any(|r| crate::events::source_matches(&r.source, Some(source)))
    }

    fn boundary(&mut self, source: &str, reason: &str) {
        if self.routes_source(source) {
            self.stop(reason);
        }
    }
    #[doc = routing_doc!(Router.new)]
    pub fn new(routes: Vec<Route>) -> io::Result<Self> {
        Self::with_limits(routes, 128, 8_388_608)
    }

    /// Install the routes with explicit event and byte limits.
    pub fn with_limits(
        routes: Vec<Route>,
        event_limit: usize,
        byte_limit: usize,
    ) -> io::Result<Self> {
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
            selected_routes: Vec::with_capacity(routes.len()),
            pairs: None,
            routes,
            queue: VecDeque::new(),
            event_limit,
            byte_limit,
            reconnect_window: RECONNECT_WINDOW,
            report,
        })
    }

    /// Keep channel voice deliveries this long while a followed output is absent.
    /// The default is 500 ms. Zero disables replay.
    pub fn with_reconnect_window(mut self, reconnect_window: Duration) -> Self {
        self.reconnect_window = reconnect_window;
        self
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
        let d = self.take_pending();
        self.record_confirmation(&d, false, 0);
        Ok(())
    }

    fn take_pending(&mut self) -> Delivery {
        let d = self.queue.pop_front().expect("pending delivery");
        self.report.pending -= 1;
        self.report.queued_bytes -= d.wire_bytes;
        d
    }

    fn record_confirmation(&mut self, delivery: &Delivery, replayed: bool, generation: u64) {
        if let Some(pairs) = &mut self.pairs {
            pairs.completed(delivery, Some(generation));
        }
        self.report.confirmed += 1;
        let route = self
            .report
            .routes
            .get_mut(&delivery.route)
            .expect("configured route");
        route.confirmed += 1;
        if replayed {
            self.report.replayed += 1;
            route.replayed += 1;
        }
    }

    fn record_drop(&mut self, delivery: &Delivery) {
        if let Some(pairs) = &mut self.pairs {
            pairs.completed(delivery, None);
        }
        self.report.dropped += 1;
        self.report
            .routes
            .get_mut(&delivery.route)
            .expect("configured route")
            .dropped += 1;
    }

    fn record_uncertainty(&mut self, id: u64, route: String, destination: String) {
        self.report.uncertain_delivery = Some(id);
        self.report.uncertain_route = Some(route);
        self.report.uncertain_destination = Some(destination);
    }

    fn drop_uncertain(&mut self, delivery: &Delivery) {
        if self.report.uncertain_delivery.is_none() {
            self.record_uncertainty(
                delivery.id,
                delivery.route.clone(),
                delivery.destination.clone(),
            );
        }
        self.record_drop(delivery);
    }
    #[doc = routing_doc!(Router.fail)]
    pub fn fail(&mut self, id: u64, reason: &str) -> io::Result<()> {
        self.check_head(id)?;
        let d = self.queue.front().expect("checked queue head");
        self.record_uncertainty(id, d.route.clone(), d.destination.clone());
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
    fn select(&mut self, event: &events::Payload) -> io::Result<Option<Info>> {
        let Some(source) = event.stream() else {
            return Err(invalid("routing requires a source identity"));
        };
        self.report.received = self
            .report
            .received
            .checked_add(1)
            .ok_or_else(|| invalid("event count exhausted"))?;
        let mut candidates = self
            .routes
            .iter()
            .enumerate()
            .filter(|(_, r)| crate::events::source_matches(&r.source, Some(source)))
            .peekable();
        if candidates.peek().is_none() {
            self.report.filtered += 1;
            return Ok(None);
        }
        let info = classify(event)?;
        let selected = &mut self.selected_routes;
        selected.clear();
        for (i, r) in candidates {
            if info.encoding != r.encoding
                || r.group.is_some_and(|g| Some(g) != info.group)
                || info
                    .channel
                    .is_some_and(|c| r.channel.is_some_and(|s| s != c))
                || info.channel.is_none() && !r.include_system()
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
            return Ok(None);
        }
        Ok(Some(info))
    }

    fn admit(&mut self, event: &events::Payload) -> io::Result<()> {
        let Some(info) = self.select(event)? else {
            return Ok(());
        };
        let selected = &self.selected_routes;
        let bytes = match event {
            events::Payload::Message(v) => message_wire_bytes(v, &info)?,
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
            for &i in selected.iter() {
                self.report
                    .routes
                    .get_mut(&self.routes[i].name)
                    .expect("configured route")
                    .capacity_rejections += 1;
            }
            return Err(invalid(
                "routing queue capacity exceeded; fan-out was not admitted",
            ));
        }
        let admitted = self
            .report
            .admitted
            .checked_add(selected.len() as u64)
            .ok_or_else(|| invalid("delivery count exhausted"))?;
        // Stage the fan-out in the queue, rolling back before changing any counters on failure.
        let pending = self.queue.len();
        for (n, &i) in selected.iter().enumerate() {
            let r = &self.routes[i];
            let outgoing = match remap(event, r, &info) {
                Ok(outgoing) => outgoing,
                Err(error) => {
                    self.queue.truncate(pending);
                    return Err(error);
                }
            };
            self.queue.push_back(Delivery {
                id: self.report.admitted + n as u64,
                route: r.name.clone(),
                destination: r.destination.clone(),
                message: outgoing,
                wire_bytes: bytes,
            });
        }
        for &i in selected.iter() {
            self.report
                .routes
                .get_mut(&self.routes[i].name)
                .expect("configured route")
                .admitted += 1;
        }
        self.report.admitted = admitted;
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
    let mut router = Router::with_limits(routes, event_limit, byte_limit)?;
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
        events::Payload::Message(v) => {
            let group = v.group();
            Ok(Info {
                encoding: if group.is_some() {
                    Encoding::Ump
                } else {
                    Encoding::Midi1Bytes
                },
                group,
                channel: v.channel(),
                forwardable: true,
                ump_bytes: 0,
            })
        }
        events::Payload::Command(_) => Err(invalid(
            "compound commands must be explicitly expanded before routing",
        )),
        events::Payload::Ump(v) => Ok(Info {
            encoding: Encoding::Ump,
            ump_bytes: v.encoded_len() * 4,
            group: v.group(),
            channel: match v {
                ump::PacketValue::FlexData(v) => v.channel(),
                ump::PacketValue::Opaque(v) => {
                    let first = v.words()[0];
                    matches!(first >> 28, 2 | 4).then_some(((first >> 16) & 15) as u8 + 1)
                }
                _ => None,
            },
            forwardable: !matches!(
                v,
                ump::PacketValue::Opaque(_)
                    | ump::PacketValue::DeltaClockstamp(_)
                    | ump::PacketValue::DeltaClockstampTicksPerQuarter(_)
            ) && !matches!(v, ump::PacketValue::Stream(v) if matches!(v.status(), 32 | 33)),
        }),
    }
}

fn message_wire_bytes(message: &AnyMessage, info: &Info) -> io::Result<usize> {
    let grouped = info.group.is_some();
    let unassigned = info.channel.is_none();
    // Keep encoder errors for unassigned channels and compound messages passed as primitives.
    let needs_encoding = match message {
        AnyMessage::ControlChange(v) => unassigned || !grouped && v.resolution() == 14,
        AnyMessage::ProgramChange(v) => unassigned || !grouped && v.bank_msb().is_some(),
        AnyMessage::NoteOn(_)
        | AnyMessage::NoteOff(_)
        | AnyMessage::PolyPressure(_)
        | AnyMessage::ChannelPressure(_)
        | AnyMessage::PitchBend(_) => unassigned,
        _ => false,
    };
    match (needs_encoding, grouped) {
        (false, false) => Ok(message.midi1_len()),
        (false, true) => Ok(message.encoded_len()),
        (true, false) => Ok(message.encode()?.len()),
        (true, true) => Ok(ump::encode(message)?.len() * 4),
    }
}

fn remap(payload: &events::Payload, route: &Route, info: &Info) -> io::Result<events::Payload> {
    match payload {
        events::Payload::Message(v) => {
            let mut v = v.clone();
            if let Some(c) = route.to_channel.filter(|_| info.channel.is_some()) {
                v = v.with_channel(c.into())?;
            }
            if let Some(g) = route.to_group.filter(|_| info.group.is_some()) {
                v = v.with_group(g.into())?;
            }
            Ok(v.into())
        }
        events::Payload::Ump(v) if route.to_group.is_some() || route.to_channel.is_some() => {
            let mut v = v.clone();
            if let Some(g) = route.to_group.filter(|_| info.group.is_some()) {
                v = v.with_group(g.into())?;
            }
            if let (Some(channel), ump::PacketValue::FlexData(flex)) =
                (route.to_channel.filter(|_| info.channel.is_some()), &mut v)
            {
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

#[cfg(all(test, any(target_os = "macos", feature = "inline-forward")))]
mod worker_tests {
    use super::*;
    use crate::{drivers::Receiver, messages::NoteOn, midi};
    use std::{
        sync::{Arc, Mutex},
        thread,
    };

    struct QueuedInput {
        inbox: inline::InlineInbox,
        items: VecDeque<events::InputItem>,
        cancel: events::Cancellation,
        ended: bool,
    }

    impl Receiver for QueuedInput {
        fn receive(&mut self, _: Duration) -> midi::Result<Option<events::InputItem>> {
            assert!(!self.inbox.active());
            let item = self.items.pop_front();
            if item.is_none() {
                self.cancel.cancel();
            }
            Ok(item)
        }

        fn check_monitor(&self) -> midi::Result<()> {
            Ok(())
        }

        fn inline_inbox(&self) -> Option<&inline::InlineInbox> {
            Some(&self.inbox)
        }

        fn end_routing(&mut self) {
            self.ended = true;
        }
    }

    #[test]
    fn winmm_routing_thread_falls_back_only_before_submission() {
        for fail in [false, true] {
            let mut reference = Vec::new();
            for fast in [false, true] {
                let cancel = events::Cancellation::default();
                let mut input = QueuedInput {
                    inbox: inline::InlineInbox::default(),
                    items: (60..63)
                        .map(|note| {
                            let message = NoteOn::new(note)
                                .unwrap()
                                .with_channel(1)
                                .unwrap()
                                .with_metadata(crate::messages::Metadata {
                                    stream: Some("input".into()),
                                    ..Default::default()
                                })
                                .unwrap();
                            events::InputItem::Message(Box::new(events::Payload::Message(
                                AnyMessage::NoteOn(message),
                            )))
                        })
                        .collect(),
                    cancel: cancel.clone(),
                    ended: false,
                };
                let route = Route::new("route", "input", "output")
                    .and_then(|route| route.with_to_channel(Some(2)))
                    .unwrap();
                let mut router = Router::with_limits(vec![route], 8, 24).unwrap();
                let sent = Arc::new(Mutex::new(Vec::new()));
                let thread = thread::current().id();
                let recorded = Arc::clone(&sent);
                let submit = move |delivery: &Delivery, worker| -> midi::Result<()> {
                    assert_eq!(thread::current().id(), thread);
                    recorded
                        .lock()
                        .unwrap()
                        .push((worker, delivery.id, delivery.message.clone()));
                    if fail && delivery.id == 1 {
                        Err(io::Error::other("uncertain send").into())
                    } else {
                        Ok(())
                    }
                };
                let inline = fast.then(|| {
                    let submit = submit.clone();
                    Box::new(move |delivery: &Delivery| {
                        if delivery.id == 1 && !fail {
                            None
                        } else {
                            Some(submit(delivery, true))
                        }
                    }) as InlineSend
                });
                let result = drive_on_platform(
                    &mut router,
                    &mut input,
                    inline,
                    true,
                    |deliveries, _| {
                        submit(&deliveries[0], false)
                            .map(|_| true)
                            .map_err(|error| (0, error))
                    },
                    &mut events::MonotonicClock::default(),
                    DriveOptions {
                        duration: None,
                        transform: None,
                        cancel: &cancel,
                        limit: 1,
                        held: None,
                        recover_output: false,
                    },
                );
                drop(submit);
                assert_eq!(result.is_err(), fail);
                assert!(input.ended);
                assert!(!input.inbox.active());
                let report = router.snapshot();
                assert_eq!(input.items.len(), usize::from(fail), "{report:?}");
                assert_eq!(report.confirmed, if fail { 1 } else { 3 });
                assert_eq!(report.uncertain_delivery, fail.then_some(1));
                assert_eq!(report.pending, usize::from(fail));
                let (paths, packets): (Vec<_>, Vec<_>) = Arc::try_unwrap(sent)
                    .unwrap()
                    .into_inner()
                    .unwrap()
                    .into_iter()
                    .map(|(worker, id, event)| (worker, (id, event)))
                    .unzip();
                if fast {
                    assert_eq!(
                        paths,
                        if fail {
                            vec![true, true]
                        } else {
                            vec![true, false, false]
                        }
                    );
                    assert_eq!(packets, reference);
                } else {
                    assert!(paths.iter().all(|worker| !worker));
                    reference = packets;
                }
            }
        }
    }
}
