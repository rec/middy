# routing

Match incoming messages to named destinations. A queued delivery stays
pending until the caller confirms it or reports failure.

- `run` Forward input in arrival order. Loss, overload or a failed send stops all routes. The caller retains the connections and handles cleanup.
- `Route` Select input by source, channel and group and optionally remap the destination address.
- `Router` Apply routes in order and queue deliveries within an event and byte budget.
- `Delivery` One outgoing message with the route, destination and identifier needed for confirmation.
- `RouteReport` Admission and confirmed delivery counts for one route.
- `Report` Queue state and delivery counts across all routes, including any uncertain send.
- `Preview` Routing results and sample deliveries obtained without sending to devices.
- `preview_file` Apply routes to recorded input and keep a bounded set of example deliveries.
- `name` Identifier used to attribute deliveries to this route.
- `source` Input stream selected by the route.
- `destination` Name of the output that should receive the message.
- `include_nonchannel` Whether to route messages with no channel.
- `remap_channel` Replacement channel to apply after matching, when configured.
- `remap_group` Replacement UMP group to apply after matching, when configured.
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
- `capacity_rejections` Rejections caused by the event or byte limit.
- `filtered` Input excluded by route filters.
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

## Rust API

- `Route.new` Validate the route addresses and destination encoding.
- `Router.new` Install the routes and bound pending deliveries by count and size.
- `PreviewOptions` Queue, payload and sample limits for a file preview.
- `event_limit` Maximum queued deliveries.
