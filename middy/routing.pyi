"""Match incoming messages to named destinations. A queued delivery stays
pending until the caller confirms it or reports failure.
"""

from collections.abc import Mapping
from os import PathLike
from typing import BinaryIO

from . import events, messages, midi, testing

class RoutingError(midi.MidiError):
    """Routing failed. The report counts progress across the whole run,
    including earlier batches and recovery. Inspect the original cause
    before retrying.
    """

    report: Report

def run(
    router: Router,
    receiver: midi.Input | testing.Input,
    outputs: Mapping[str, midi.PlaybackOutput],
    *,
    duration: float | str | None = None,
    cancel: events.Cancellation | None = None,
) -> Report:
    """Forward input in arrival order per destination. The caller retains the
    connections and handles cleanup.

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

    Pass a Router, its input and a dictionary mapping each route's
    destination name to an output. Use preview_file() to try the same
    rules on a recording without sending anything.

    Keyword arguments

        duration
            How long to run, in seconds or as a time expression. Omit to run
            until stopped.
        cancel
            Pass a Cancellation object. Call its cancel() method to stop the
            operation.

    Returns

        A Report with delivery counts and the reason routing stopped.
        Check for an uncertain send before retrying.

    See also

        Route, Router, preview_file
    """

class Route:
    """Select input by source, channel and group and optionally remap the
    destination address.

    Keyword arguments

        name
            Identifier used to attribute deliveries to this route.
        source
            Input stream selected by the route.
        destination
            Name of the output that should receive the message.
        encoding
            Wire representation, either MIDI 1 bytes or UMP words.
        channel
            MIDI channel from 1 to 16 when assigned.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        to_channel
            Replacement channel to apply after matching, when configured.
        to_group
            Replacement UMP group to apply after matching, when configured.
        include_system
            Forward messages without a channel, including MIDI Clock and
            SysEx. The default is true unless a channel filter is set.
            Remapping alone leaves them enabled. A group filter still
            applies.
    """
    def __init__(
        self,
        *,
        name: str,
        source: str,
        destination: str,
        encoding: midi.Encoding = midi.Encoding.Midi1Bytes,
        channel: int | None = None,
        group: int | None = None,
        to_channel: int | None = None,
        to_group: int | None = None,
        include_system: bool | None = None,
    ) -> None: ...
    def replace(
        self,
        *,
        name: str = ...,
        source: str = ...,
        destination: str = ...,
        encoding: midi.Encoding = ...,
        channel: int | None = ...,
        group: int | None = ...,
        to_channel: int | None = ...,
        to_group: int | None = ...,
        include_system: bool | None = ...,
    ) -> Route:
        """Copy the route with the supplied fields changed. Pass None to clear a
        filter, a remapping or the override for including system messages.
        """
    @property
    def name(self) -> str:
        """Identifier used to attribute deliveries to this route."""
    @property
    def source(self) -> str:
        """Input stream selected by the route."""
    @property
    def destination(self) -> str:
        """Name of the output that should receive the message."""
    @property
    def encoding(self) -> midi.Encoding:
        """Wire representation, either MIDI 1 bytes or UMP words."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def to_channel(self) -> int | None:
        """Replacement channel to apply after matching, when configured."""
    @property
    def to_group(self) -> int | None:
        """Replacement UMP group to apply after matching, when configured."""
    @property
    def include_system(self) -> bool:
        """Forward messages without a channel, including MIDI Clock and SysEx.
        The default is true unless a channel filter is set. Remapping alone
        leaves them enabled. A group filter still applies.
        """

class Router:
    """Apply routes in order and queue deliveries within an event and byte
    budget.

    >>> import middy as md

    >>> route = md.routing.Route(
    ...     name='piano', source='keys', destination='synth',
    ...     to_channel=2
    ... )
    >>> backup = route.replace(name='piano-backup', destination='backup')
    >>> assert backup.to_channel == route.to_channel
    >>> router = md.routing.Router(routes=[route])
    >>> assert router.destinations() == ['synth']
    >>> router.feed(md.NoteOn('C4', channel=1).replace(stream='keys'))
    >>> delivery = router.peek()
    >>> assert delivery.message.channel == 2
    >>> with md.testing.Output() as synth:
    ...     synth.send(delivery.message)
    ...     router.confirm(delivery.id)
    >>> assert router.snapshot().confirmed == 1

    Keyword arguments

        routes
            Ordered rules for matching and forwarding messages.
        event_limit
            Maximum queued deliveries.
        byte_limit
            Byte budget for the operation.
        reconnect_window
            How long to keep unsent channel messages for a followed output.
            Defaults to 0.5 seconds. Use zero to drop them immediately.
    """
    def __init__(
        self,
        *,
        routes: list[Route],
        event_limit: int = 128,
        byte_limit: int | str = 8_388_608,
        reconnect_window: float | str = 0.5,
    ) -> None: ...
    def destinations(self) -> list[str]:
        """Iterate over the distinct destination names in the order they first
        appear in the routes. This includes destinations with no pending
        deliveries.
        """
    def feed(self, item: events.InputItem) -> None:
        """Queue all matching deliveries for one input together. If they cannot
        all fit, queue none of them.
        """
    def peek(self) -> Delivery | None:
        """Inspect the oldest pending delivery without removing it."""
    def confirm(self, id: int) -> None:
        """Acknowledge a successful send using the pending delivery identifier."""
    def fail(self, id: int, reason: str) -> None:
        """Report a failed send and mark the delivery uncertain."""
    def stop(self, reason: str) -> None:
        """Stop routing without clearing pending progress, retrying or sending
        cleanup messages.
        """
    def snapshot(self) -> Report:
        """Return the current observations without clearing them."""

class Delivery:
    """One outgoing message with the route, destination and identifier needed
    for confirmation.
    """
    @property
    def id(self) -> int:
        """Delivery identifier used to confirm or report a failed send."""
    @property
    def route(self) -> str:
        """Name of the route that produced this delivery."""
    @property
    def destination(self) -> str:
        """Name of the output that should receive the message."""
    @property
    def message(self) -> messages.Message:
        """Outgoing message after address remapping."""
    @property
    def wire_bytes(self) -> int:
        """Total size of the encoded messages in bytes."""

class RouteReport:
    """Admission and confirmed delivery counts for one route."""
    @property
    def admitted(self) -> int:
        """Deliveries accepted into the queue."""
    @property
    def confirmed(self) -> int:
        """Deliveries acknowledged by the sender."""
    @property
    def dropped(self) -> int:
        """Deliveries discarded during recovery, including uncertain sends."""
    @property
    def replayed(self) -> int:
        """Buffered deliveries confirmed after reconnecting. Included in
        confirmed.
        """
    @property
    def capacity_rejections(self) -> int:
        """Rejections caused by the event or byte limit."""

class Report:
    """Queue state and delivery counts across all routes, including any
    uncertain send.
    """
    @property
    def received(self) -> int:
        """Number of input items received."""
    @property
    def filtered(self) -> int:
        """Input messages excluded by route filters or producing no messages
        after transformation.
        """
    @property
    def admitted(self) -> int:
        """Deliveries accepted into the queue."""
    @property
    def confirmed(self) -> int:
        """Deliveries acknowledged by the sender."""
    @property
    def dropped(self) -> int:
        """Deliveries discarded during recovery, including uncertain sends."""
    @property
    def replayed(self) -> int:
        """Buffered deliveries confirmed after reconnecting. Included in
        confirmed.
        """
    @property
    def disconnections(self) -> int:
        """Disconnections of followed input ports observed while routing."""
    @property
    def recovery_sent(self) -> int:
        """Synthesized note and pedal releases confirmed by the sender."""
    @property
    def recovery_dropped(self) -> int:
        """Synthesized note and pedal releases discarded without delivery."""
    @property
    def recovery_uncertain(self) -> int:
        """Synthesized note and pedal releases whose delivery could not be
        confirmed or ruled out.
        """
    @property
    def capacity_rejections(self) -> int:
        """Rejections caused by the event or byte limit."""
    @property
    def pending(self) -> int:
        """Deliveries waiting for confirmation."""
    @property
    def _batch_stats(self) -> tuple[int, int, int]: ...
    @property
    def _inline_count(self) -> int: ...
    @property
    def queued_bytes(self) -> int:
        """Wire size of the pending deliveries in bytes."""
    @property
    def stopped(self) -> bool:
        """Whether the router has stopped."""
    @property
    def reason(self) -> str | None:
        """Explanation of the reported outcome."""
    @property
    def uncertain_delivery(self) -> int | None:
        """Identifier of a send whose outcome is unknown."""
    @property
    def uncertain_route(self) -> str | None:
        """Route associated with the uncertain send."""
    @property
    def uncertain_destination(self) -> str | None:
        """Output associated with the uncertain send."""
    @property
    def routes(self) -> dict[str, RouteReport]:
        """Delivery counts indexed by route name."""

class Preview:
    """Routing results and sample deliveries obtained without sending to
    devices.
    """
    @property
    def complete(self) -> bool:
        """Whether processing reached a successful end."""
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""
    @property
    def records(self) -> int:
        """Number of records processed."""
    @property
    def routing(self) -> Report:
        """Router report at the end of the preview."""
    @property
    def examples(self) -> list[Delivery]:
        """Sample outgoing deliveries in routing order."""
    @property
    def omitted_examples(self) -> int:
        """Deliveries beyond the preview detail limit."""

def preview_file(
    source: str | PathLike[str] | BinaryIO,
    *,
    routes: list[Route],
    event_limit: int = 128,
    byte_limit: int | str = 8_388_608,
    payload_limit: int | str = 1_048_576,
    detail_limit: int = 128,
) -> Preview:
    """Apply routes to recorded input and keep a bounded set of example
    deliveries. As in live routing, a source matches its own stream and
    slash-delimited descendants.

    Keyword arguments

        routes
            Ordered rules for matching and forwarding messages.
        event_limit
            Maximum queued deliveries.
        byte_limit
            Byte budget for the operation.
        payload_limit
            Maximum size of one payload in bytes.
        detail_limit
            Maximum number of detailed entries to retain.
    """
