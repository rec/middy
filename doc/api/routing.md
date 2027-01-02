# routing

Match incoming messages to named destinations. A queued delivery stays
pending until the caller confirms it or reports failure.

- `RoutingError` Routing failed. The report counts progress across the whole run, including earlier batches and recovery. Inspect the original cause before retrying.

- `run` Forward input in arrival order per destination. The caller retains the connections and handles cleanup.

On failure during routing, inspect RoutingError.report for cumulative progress.

If a followed input disconnects, release its held notes and pedals where
possible and keep listening for its return. Track confirmed deliveries,
including replays, at their outgoing addresses. Defer a note release
while another source holds the same outgoing pitch. Release sustain or
sostenuto only when the lost source held that pedal exclusively.

When a followed output has no available ports, other routes continue. Buffer
unsent channel messages for up to 500 ms by default. Each destination
has its own queue with the router's event and byte limits. Discard the
oldest messages first. On reconnection, send the remaining messages in
order without waiting between them. Ending the run discards the backlog.
Recovery messages known to be unsent share those limits. Send them
before the ordinary backlog so an old Note Off cannot cut off a new note.

Never replay SysEx, system messages or a send that might have reached
an instrument. A destination that matches several ports is one broadcast.
If some ports receive a message, the others do not get a later copy.
Known input loss, admission overload and unrecoverable errors stop routing.

Before sending anything or reading input, run looks up every configured
destination, including those with no pending messages. If a name is missing,
correct the mapping and retry with the same router. Deliveries already
queued by Router.feed are sent before reading new input.

With built-in inputs and outputs and only MIDI 1 routes, run
takes up to 128 ready items at a time. It never waits to fill a batch.
It sends consecutive deliveries to the same destination together, within
the router and output limits. It checks for input loss before each send.
If a send fails, the router confirms the successful prefix. Check the
report for uncertain deliveries, drops and successful replays.

Messages longer than three bytes travel individually, in order.
Supplying a cancellation token keeps per-delivery checks. Custom endpoints
and UMP routes also keep individual sends.

<!-- python -->
Pass a Router, its input and a dictionary mapping each route's
destination name to an output. Use preview_file() to try the same
rules on a recording without sending anything.

Returns

    A Report with delivery counts and the reason routing stopped.
    Check for an uncertain send before retrying.

See also

    Route, Router, preview_file

- `Route` Select input by source, channel and group and optionally remap the destination address.
- `Router` Apply routes in order and queue deliveries within an event and byte budget.

```python
import middy as md

route = md.routing.Route(
    name='piano', source='keys', destination='synth',
    to_channel=2
)
backup = route.replace(name='piano-backup', destination='backup')
assert backup.to_channel == route.to_channel
router = md.routing.Router(routes=[route])
assert router.destinations() == ['synth']
router.feed(md.NoteOn('C4', channel=1).replace(stream='keys'))
delivery = router.peek()
assert delivery.message.channel == 2
with md.testing.Output() as synth:
    synth.send(delivery.message)
    router.confirm(delivery.id)
assert router.snapshot().confirmed == 1
```

- `Delivery` One outgoing message with the route, destination and identifier needed for confirmation.
- `RouteReport` Admission and confirmed delivery counts for one route.
- `Report` Queue state and delivery counts across all routes, including any uncertain send.
- `Preview` Routing results and sample deliveries obtained without sending to devices.
- `preview_file` Apply routes to recorded input and keep a bounded set of example deliveries. As in live routing, a source matches its own stream and slash-delimited descendants.
- `Route.replace` Copy the route with the supplied fields changed. Pass None to clear a filter, a remapping or the override for including system messages.
- `name` Identifier used to attribute deliveries to this route.
- `source` Input stream selected by the route.
- `destination` Name of the output that should receive the message.
- `include_system` Forward messages without a channel, including MIDI Clock and SysEx. The default is true unless a channel filter is set. Remapping alone leaves them enabled. A group filter still applies.
- `to_channel` Replacement channel to apply after matching, when configured.
- `to_group` Replacement UMP group to apply after matching, when configured.
- `feed` Queue all matching deliveries for one input together. If they cannot all fit, queue none of them.
- `peek` Inspect the oldest pending delivery without removing it.
- `confirm` Acknowledge a successful send using the pending delivery identifier.
- `fail` Report a failed send and mark the delivery uncertain.
- `stop` Stop routing without clearing pending progress, retrying or sending cleanup messages.
- `id` Delivery identifier used to confirm or report a failed send.
- `route` Name of the route that produced this delivery.
- `message` Outgoing message after address remapping.
- `admitted` Deliveries accepted into the queue.
- `confirmed` Deliveries acknowledged by the sender.
- `dropped` Deliveries discarded during recovery, including uncertain sends.
- `replayed` Buffered deliveries confirmed after reconnecting. Included in confirmed.
- `disconnections` Disconnections of followed input ports observed while routing.
- `recovery_sent` Synthesized note and pedal releases confirmed by the sender.
- `recovery_dropped` Synthesized note and pedal releases discarded without delivery.
- `recovery_uncertain` Synthesized note and pedal releases whose delivery could not be confirmed or ruled out.
- `capacity_rejections` Rejections caused by the event or byte limit.
- `filtered` Input messages excluded by route filters or producing no messages after transformation.
- `received` Number of input items received.
- `pending` Deliveries waiting for confirmation.
- `queued_bytes` Wire size of the pending deliveries in bytes.
- `stopped` Whether the router has stopped.
- `uncertain_delivery` Identifier of a send whose outcome is unknown.
- `uncertain_route` Route associated with the uncertain send.
- `uncertain_destination` Output associated with the uncertain send.
- `routes` Delivery counts indexed by route name.
- `Preview.routing` Router report at the end of the preview.
- `examples` Sample outgoing deliveries in routing order.
- `omitted_examples` Deliveries beyond the preview detail limit.

## run_with

Use this low-level Rust entry point for a custom clock and delivery callback.
The callback owns output selection and recovery. Use run or forward_to for
automatic reconnection, replay and release of held notes.

Forward one delivery at a time through a callback. The supplied clock
measures the duration. Use a clock that advances while waiting for input
if you set a time limit.

The callback handles destination lookup. If every destination must be
available before forwarding starts, check [Router::destinations] first
or use [run]. Return `Ok(())` only after accepting the delivery. The
router confirms it automatically. An error ends the run.

Collect the first routed message in memory.

```rust
use middy::{events, routing, testing, Packet};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let route = routing::Route::new("piano", "keys", "synth")?;
    let remapped = route.clone().with_to_channel(2)?;
    assert_eq!(remapped.to_channel(), Some(2));
    let mut router = routing::Router::new(vec![remapped])?;
    assert_eq!(router.destinations().collect::<Vec<_>>(), ["synth"]);
    let mut input = testing::Input::new("keys")?;
    let source = events::Clock::new("keys".into(), 1, 1_000_000_000, "manual".into(), None)?;
    input.inject(Packet::Bytes(vec![0x90, 60, 100]), source, None)?;
    let cancel = events::Cancellation::default();
    let mut deliveries = Vec::new();
    let report = routing::run_with(
        &mut router,
        &mut input,
        |delivery| {
            deliveries.push(delivery.clone());
            cancel.cancel();
            Ok(())
        },
        &mut testing::ManualClock::new(0),
        None,
        &cancel,
    )?;
    assert_eq!(report.confirmed, 1);
    assert_eq!(deliveries[0].destination, "synth");
    Ok(())
}
```

## Rust API

- `Route.new` Create a route for MIDI 1 bytes that matches all channels and includes system messages.
- `Router.new` Install the routes with limits of 128 deliveries and 8 MiB.
- `Router.destinations` Iterate over the distinct destination names in the order they first appear in the routes. This includes destinations with no pending deliveries.
- `PreviewOptions` Queue, payload and sample limits for a file preview.
- `event_limit` Maximum queued deliveries.

## Python arguments

- `argument.routes` Ordered rules for matching and forwarding messages.
