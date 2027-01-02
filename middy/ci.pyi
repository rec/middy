"""Discover MIDI-CI peers and exchange management messages. A MUID identifies
one participant during a session. This module covers discovery and
endpoint management in MIDI-CI 1.2.1. Profiles and Property Exchange
are outside its scope.
"""

from typing import ClassVar

from . import events, midi, testing
from .messages import Message, SysEx

BROADCAST_MUID: int
MAX_MUID: int

class Address:
    """Select one channel, a group or the entire function block."""

    GROUP: ClassVar[Address]
    FUNCTION_BLOCK: ClassVar[Address]
    @staticmethod
    def channel(*, channel: int) -> Address:
        """Construct an address for one MIDI channel from 1 to 16.

        Keyword arguments

            channel
                Channel number from 1 to 16.
        """
    @property
    def channel_number(self) -> int | None:
        """Selected channel, absent for group and function block addresses."""

class Header:
    """Source and destination MUIDs, protocol version and address shared by
    MIDI-CI messages.

    Keyword arguments

        source_muid
            Identifier of the participant sending this message.
        destination_muid
            Identifier of the recipient or the broadcast address.
        version
            MIDI-CI message format version.
        address
            Channel, group or function block addressed by the message.
    """
    def __init__(
        self,
        *,
        source_muid: int,
        destination_muid: int,
        version: int = 2,
        address: Address | None = None,
    ) -> None: ...
    @property
    def source_muid(self) -> int:
        """Identifier of the participant sending this message."""
    @property
    def destination_muid(self) -> int:
        """Identifier of the recipient or the broadcast address."""
    @property
    def version(self) -> int:
        """MIDI-CI message format version."""
    @property
    def address(self) -> Address:
        """Channel, group or function block addressed by the message."""
    def replace(self, **changes: object) -> Header:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Identity:
    """Manufacturer, family, model and revision used for discovery.

    Keyword arguments

        manufacturer
            Manufacturer identifier as one or three MIDI data bytes.
        family
            Manufacturer's device family number.
        model
            Model number within the family.
        revision
            Four revision bytes supplied by the device.
    """
    def __init__(
        self,
        *,
        manufacturer: bytes | bytearray | memoryview,
        family: int,
        model: int,
        revision: bytes | bytearray | memoryview,
    ) -> None: ...
    @property
    def manufacturer(self) -> bytes:
        """Manufacturer identifier as one or three MIDI data bytes."""
    @property
    def family(self) -> int:
        """Manufacturer's device family number."""
    @property
    def model(self) -> int:
        """Model number within the family."""
    @property
    def revision(self) -> bytes:
        """Four revision bytes supplied by the device."""
    def replace(self, **changes: object) -> Identity:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class DiscoveryInfo:
    """Identity and communication limits advertised by a participant.

    Keyword arguments

        identity
            Device identification supplied during discovery.
        capabilities
            Advertised MIDI-CI capability bits.
        max_sysex
            Maximum SysEx size the participant advertises, in bytes.
        output_path
            Output path identifier supplied by the sender, if present.
    """
    def __init__(
        self,
        *,
        identity: Identity,
        capabilities: int,
        max_sysex: int | str,
        output_path: int | None = None,
    ) -> None: ...
    @property
    def identity(self) -> Identity:
        """Device identification supplied during discovery."""
    @property
    def capabilities(self) -> int:
        """Advertised MIDI-CI capability bits."""
    @property
    def max_sysex(self) -> int:
        """Maximum SysEx size the participant advertises, in bytes."""
    @property
    def output_path(self) -> int | None:
        """Output path identifier supplied by the sender, if present."""
    def replace(self, **changes: object) -> DiscoveryInfo:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Notice:
    """Details of a positive or negative acknowledgment.

    Keyword arguments

        original
            Message type being acknowledged.
        status
            Status code describing the acknowledgment.
        status_data
            Additional data associated with the status code.
        details
            Five detail bytes accompanying the status.
        message_text
            Raw seven-bit message text, including uninterpreted escapes.
    """
    def __init__(
        self,
        *,
        original: int,
        status: int,
        status_data: int,
        details: bytes | bytearray | memoryview,
        message_text: bytes | bytearray | memoryview,
    ) -> None: ...
    @property
    def original(self) -> int:
        """Message type being acknowledged."""
    @property
    def status(self) -> int:
        """Status code describing the acknowledgment."""
    @property
    def status_data(self) -> int:
        """Additional data associated with the status code."""
    @property
    def details(self) -> bytes:
        """Five detail bytes accompanying the status."""
    @property
    def message_text(self) -> bytes:
        """Raw seven-bit message text, including uninterpreted escapes."""
    def replace(self, **changes: object) -> Notice:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Discovery(Message):
    """Announce the sender and request replies from peers.

    Keyword arguments

        header
            Common MIDI-CI addressing information.
        info
            Identity and capabilities from discovery.
        extensions
            Additional bytes retained from the management message.
    """
    def __init__(
        self,
        *,
        header: Header,
        info: DiscoveryInfo,
        extensions: bytes | bytearray | memoryview | None = None,
    ) -> None: ...
    @property
    def header(self) -> Header:
        """Common MIDI-CI addressing information."""
    @property
    def info(self) -> DiscoveryInfo:
        """Identity and capabilities from discovery."""
    @property
    def extensions(self) -> bytes:
        """Additional bytes retained from the management message."""
    def replace(self, **changes: object) -> Discovery:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class DiscoveryReply(Message):
    """Advertise the responding participant's identity and capabilities.

    Keyword arguments

        header
            Common MIDI-CI addressing information.
        info
            Identity and capabilities from discovery.
        function_block
            Function block identified by the reply, or None. Format version
            2 accepts 0 to 31 and later versions accept 0 to 126. Version 1
            omits the field.
        extensions
            Additional bytes retained from the management message.
    """
    def __init__(
        self,
        *,
        header: Header,
        info: DiscoveryInfo,
        function_block: int | None = None,
        extensions: bytes | bytearray | memoryview | None = None,
    ) -> None: ...
    @property
    def header(self) -> Header:
        """Common MIDI-CI addressing information."""
    @property
    def info(self) -> DiscoveryInfo:
        """Identity and capabilities from discovery."""
    @property
    def function_block(self) -> int | None:
        """Function block identified by the reply, if supplied."""
    @property
    def extensions(self) -> bytes:
        """Additional bytes retained from the management message."""
    def replace(self, **changes: object) -> DiscoveryReply:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class EndpointInquiry(Message):
    """Request information about a particular endpoint.

    Keyword arguments

        header
            Common MIDI-CI addressing information.
        extensions
            Additional bytes retained from the management message.
    """
    def __init__(
        self,
        *,
        header: Header,
        extensions: bytes | bytearray | memoryview | None = None,
    ) -> None: ...
    @property
    def header(self) -> Header:
        """Common MIDI-CI addressing information."""
    @property
    def extensions(self) -> bytes:
        """Additional bytes retained from the management message."""
    def replace(self, **changes: object) -> EndpointInquiry:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class EndpointReply(Message):
    """Supply the requested endpoint information.

    Keyword arguments

        header
            Common MIDI-CI addressing information.
        product_instance_id
            Product instance identifier reported by the endpoint.
        extensions
            Additional bytes retained from the management message.
    """
    def __init__(
        self,
        *,
        header: Header,
        product_instance_id: str,
        extensions: bytes | bytearray | memoryview | None = None,
    ) -> None: ...
    @property
    def header(self) -> Header:
        """Common MIDI-CI addressing information."""
    @property
    def product_instance_id(self) -> str:
        """Product instance identifier reported by the endpoint."""
    @property
    def extensions(self) -> bytes:
        """Additional bytes retained from the management message."""
    def replace(self, **changes: object) -> EndpointReply:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class InvalidateMuid(Message):
    """Notify participants that a MUID must be retired.

    Keyword arguments

        header
            Common MIDI-CI addressing information.
        target
            MUID to invalidate.
        extensions
            Additional bytes retained from the management message.
    """
    def __init__(
        self,
        *,
        header: Header,
        target: int,
        extensions: bytes | bytearray | memoryview | None = None,
    ) -> None: ...
    @property
    def header(self) -> Header:
        """Common MIDI-CI addressing information."""
    @property
    def target(self) -> int:
        """MUID to invalidate."""
    @property
    def extensions(self) -> bytes:
        """Additional bytes retained from the management message."""
    def replace(self, **changes: object) -> InvalidateMuid:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Ack(Message):
    """Acknowledge a MIDI-CI message.

    Keyword arguments

        header
            Common MIDI-CI addressing information.
        notice
            Acknowledgment details, when present.
        extensions
            Additional bytes retained from the management message.
    """
    def __init__(
        self,
        *,
        header: Header,
        notice: Notice,
        extensions: bytes | bytearray | memoryview | None = None,
    ) -> None: ...
    @property
    def header(self) -> Header:
        """Common MIDI-CI addressing information."""
    @property
    def notice(self) -> Notice:
        """Acknowledgment details, when present."""
    @property
    def extensions(self) -> bytes:
        """Additional bytes retained from the management message."""
    def replace(self, **changes: object) -> Ack:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Nak(Message):
    """Report that a MIDI-CI message could not be handled.

    Keyword arguments

        header
            Common MIDI-CI addressing information.
        notice
            Acknowledgment details, when present.
        extensions
            Additional bytes retained from the management message.
    """
    def __init__(
        self,
        *,
        header: Header,
        notice: Notice | None = None,
        extensions: bytes | bytearray | memoryview | None = None,
    ) -> None: ...
    @property
    def header(self) -> Header:
        """Common MIDI-CI addressing information."""
    @property
    def notice(self) -> Notice | None:
        """Acknowledgment details, when present."""
    @property
    def extensions(self) -> bytes:
        """Additional bytes retained from the management message."""
    def replace(self, **changes: object) -> Nak:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Route:
    """Pair an input stream and output destination with an optional UMP
    group.

    Keyword arguments

        input
            Stream used for replies on this route.
        output
            Destination used for requests on this route.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
    def __init__(
        self, *, input: str, output: str, group: int | None = None
    ) -> None: ...
    @property
    def input(self) -> str:
        """Stream used for replies on this route."""
    @property
    def output(self) -> str:
        """Destination used for requests on this route."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    def replace(self, **changes: object) -> Route:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Peer:
    """Information learned about one remote MIDI-CI participant."""
    @property
    def muid(self) -> int:
        """Identifier assigned to the discovered participant."""
    @property
    def version(self) -> int:
        """MIDI-CI message format version."""
    @property
    def info(self) -> DiscoveryInfo:
        """Identity and capabilities from discovery."""
    @property
    def function_block(self) -> int | None:
        """Function block identified by the reply, if supplied."""
    @property
    def product_instance_id(self) -> str | None:
        """Product instance identifier reported by the endpoint."""

class Action:
    """Outgoing message with a token for reporting the send result."""
    @property
    def token(self) -> int:
        """Identifier correlating an outgoing action with its result."""
    @property
    def route(self) -> Route:
        """Input and output path for the exchange."""
    @property
    def message(self) -> Message:
        """Management message associated with this action or observation."""

class Observation:
    """Session event associated with a peer, message or pending action."""
    @property
    def kind(self) -> str:
        """Category of the session event or diagnostic."""
    @property
    def peer_muid(self) -> int | None:
        """Identifier of the remote participant, when known."""
    @property
    def token(self) -> int | None:
        """Identifier correlating an outgoing action with its result."""
    @property
    def message(self) -> Message | None:
        """Management message associated with this action or observation."""
    @property
    def reason(self) -> str:
        """Explanation of the reported outcome."""

class Session:
    """Drive MIDI-CI management explicitly by feeding input, polling
    deadlines and reporting sends.

    Keyword arguments

        local_muid
            Identifier used by the local participant.
        identity
            Device identification supplied during discovery.
        route
            Input and output path for the exchange.
        output_path
            Output path identifier supplied by the sender, if present.
        function_block
            Function block identified by the reply, if supplied.
        max_sysex
            Maximum SysEx size the participant advertises, in bytes.
        peer_limit
            Maximum number of peers to track.
        exchange_limit
            Maximum number of outstanding exchanges.
        reply_byte_limit
            Maximum number of bytes of provisional replies to retain.
    """
    def __init__(
        self,
        *,
        local_muid: int,
        identity: Identity,
        route: Route,
        output_path: int = 0,
        function_block: int | None = None,
        max_sysex: int | str = 1_048_576,
        peer_limit: int = 16,
        exchange_limit: int = 16,
        reply_byte_limit: int | str = 8_388_608,
    ) -> None: ...
    @property
    def local_muid(self) -> int:
        """Identifier used by the local participant."""
    @property
    def active(self) -> bool:
        """Whether this session can still participate in exchanges."""
    @property
    def route(self) -> Route:
        """Input and output path for the exchange."""
    @property
    def peers(self) -> list[Peer]:
        """Participants discovered so far."""
    @property
    def pending_count(self) -> int:
        """Number of outstanding requests."""
    def discover(self, *, now_ns: int | str, timeout: float | str = 3.0) -> Action:
        """Prepare a discovery request and its response window.

        Keyword arguments

            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
            timeout
                Maximum wait in seconds or a time expression such as '500 ms'.
        """
    def inquire_endpoint(
        self, *, peer_muid: int, now_ns: int | str, timeout: float | str
    ) -> Action:
        """Prepare an inquiry for a known peer's endpoint.

        Keyword arguments

            peer_muid
                Identifier of the remote participant, when known.
            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
            timeout
                Maximum wait in seconds or a time expression such as '500 ms'.
        """
    def report_send(
        self, *, token: int, sent: bool, now_ns: int | str
    ) -> list[Action | Observation]:
        """Supply the outcome of handing an action to the output.

        Keyword arguments

            token
                Identifier correlating an outgoing action with its result.
            sent
                True if the outgoing action was handed off successfully.
            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
        """
    def feed(
        self,
        message: Message,
        *,
        input: str,
        group: int | None = None,
        now_ns: int | str,
    ) -> list[Action | Observation]:
        """Supply complete SysEx from the selected route and group at the given
        time. Assemble UMP SysEx7 before feeding the session.

        Keyword arguments

            input
                Stream used for replies on this route.
            group
                UMP group from 1 to 16 when present. Ungrouped MIDI has no
                group.
            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
        """
    def poll(self, *, now_ns: int | str) -> list[Action | Observation]:
        """Process expired deadlines at the supplied time in nanoseconds.

        Keyword arguments

            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
        """
    def reset(self, *, reason: str) -> list[Action | Observation]:
        """End outstanding exchanges and record the reason.

        Keyword arguments

            reason
                Explanation of the reported outcome.
        """
    def restart(self, *, local_muid: int, now_ns: int | str) -> None:
        """Begin again with a fresh local MUID. Continue using the same monotonic
        clock, even after reset.

        Keyword arguments

            local_muid
                Identifier used by the local participant.
            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
        """
    def respond(
        self, message: Message, *, now_ns: int | str, timeout: float | str
    ) -> Action:
        """Prepare a response to an incoming management request.

        Keyword arguments

            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
            timeout
                Maximum wait in seconds or a time expression such as '500 ms'.
        """

def decode(
    message: SysEx,
) -> (
    Discovery
    | DiscoveryReply
    | EndpointInquiry
    | EndpointReply
    | InvalidateMuid
    | Ack
    | Nak
    | None
):
    """Return no result for non-CI data and unsupported families or
    selectors. Malformed supported messages fail. Keep the original SysEx
    for recovery.
    """

class Browser:
    """Coordinate discovery and endpoint inquiries over one route.

    Drive discovery manually with start(), report_send(), feed() and poll(),
    or let browse() handle the exchange on open connections.

    >>> import middy as md

    >>> identity = md.ci.Identity(
    ...     manufacturer=bytes([125, 0, 0]), family=1, model=1, revision=bytes(4)
    ... )
    >>> browser = md.ci.Browser(
    ...     local_muid=1, identity=identity,
    ...     route=md.ci.Route(input='keys', output='synth')
    ... )
    >>> assert len(browser.start(0)) == 1

    Keyword arguments

        local_muid
            Identifier used by the local participant.
        identity
            Device identification supplied during discovery.
        route
            Input and output path for the exchange.
        output_path
            Output path identifier supplied by the sender, if present.
        function_block
            Function block identified by the reply, if supplied.
        max_sysex
            Maximum SysEx size the participant advertises, in bytes.
        peer_limit
            Maximum number of peers to track.
        exchange_limit
            Maximum number of outstanding exchanges.
        reply_byte_limit
            Maximum number of bytes of provisional replies to retain.
        discovery_timeout
            How long to collect discovery replies, in seconds or as a time
            expression.
        endpoint_timeout
            How long to wait for each endpoint reply, in seconds or as a
            time expression.
        timeout
            Maximum wait in seconds or a time expression such as '500 ms'.
        detail_limit
            Maximum number of detailed entries to retain.
    """
    @property
    def route(self) -> Route:
        """Input and output path for the exchange."""
    def __init__(
        self,
        *,
        local_muid: int,
        identity: Identity,
        route: Route,
        output_path: int = 0,
        function_block: int | None = None,
        max_sysex: int | str = 1_048_576,
        peer_limit: int = 16,
        exchange_limit: int = 16,
        reply_byte_limit: int | str = 8_388_608,
        discovery_timeout: float | str = 3.0,
        endpoint_timeout: float | str = 1.0,
        timeout: float | str = 30.0,
        detail_limit: int = 128,
    ) -> None: ...
    def start(self, now_ns: int | str) -> list[Action]:
        """Begin browsing and return the first outgoing actions."""
    def poll(self, now_ns: int | str) -> list[Action]:
        """Process expired deadlines at the supplied time in nanoseconds."""
    def feed(
        self,
        message: Message,
        *,
        input: str,
        group: int | None = None,
        now_ns: int | str,
    ) -> list[Action]:
        """Supply complete SysEx from the selected route and group at the given
        time. Assemble UMP SysEx7 before feeding the session.

        Keyword arguments

            input
                Stream used for replies on this route.
            group
                UMP group from 1 to 16 when present. Ungrouped MIDI has no
                group.
            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
        """
    def report_send(self, *, token: int, sent: bool, now_ns: int | str) -> list[Action]:
        """Supply the outcome of handing an action to the output.

        Keyword arguments

            token
                Identifier correlating an outgoing action with its result.
            sent
                True if the outgoing action was handed off successfully.
            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
        """
    def stop(self, reason: str) -> None:
        """End browsing with the supplied reason."""
    def snapshot(self) -> BrowseReport:
        """Return the current observations without clearing them."""

class BrowseReport:
    """Peers found and progress of outgoing actions during a browse."""
    @property
    def status(self) -> str:
        """Current or terminal state of the browse."""
    @property
    def local_muid(self) -> int:
        """Identifier used by the local participant."""
    @property
    def peers(self) -> list[Peer]:
        """Participants discovered so far."""
    @property
    def confirmed_actions(self) -> int:
        """Actions handed off in full."""
    @property
    def uncertain_token(self) -> int | None:
        """Token of an action whose send outcome is unknown."""
    @property
    def pending_tokens(self) -> list[int]:
        """Action tokens still awaiting confirmation."""
    @property
    def diagnostics(self) -> list[BrowseDiagnostic]:
        """Retained problems in observation order."""
    @property
    def omitted_diagnostics(self) -> int:
        """Count of diagnostics beyond the retained detail limit."""
    @property
    def problems(self) -> int:
        """Total problems, including those omitted from the diagnostic list."""
    @property
    def reason(self) -> str | None:
        """Explanation of the reported outcome."""

class BrowseDiagnostic:
    """Problem encountered during discovery or endpoint inquiry."""
    @property
    def kind(self) -> str:
        """Category of the session event or diagnostic."""
    @property
    def peer_muid(self) -> int | None:
        """Identifier of the remote participant, when known."""
    @property
    def token(self) -> int | None:
        """Identifier correlating an outgoing action with its result."""
    @property
    def reason(self) -> str:
        """Explanation of the reported outcome."""

def browse(
    browser: Browser,
    receiver: midi.Input | testing.Input,
    output: midi.PlaybackOutput,
    *,
    cancel: events.Cancellation | None = None,
    payload_limit: int | str = 1_048_576,
    byte_limit: int | str = 8_388_608,
) -> BrowseReport:
    """Run a fresh browser. The caller owns the connections and serializes
    access. An ungrouped route uses MIDI 1 bytes. A route with an explicit
    group uses UMP SysEx7. The report counts complete action handoffs and
    identifies a partial or interrupted send as uncertain. Cancelling between
    packets sets uncertain_token for that action. Cancelling before its first
    packet leaves it unset.

    The browser stops if an incoming SysEx payload exceeds its size limit
    or UMP assembly exceeds its byte budget. These limits apply to reception.
    Outbound requests are independent of them. The session's reply_byte_limit
    controls how many bytes of provisional replies it retains.

    Pass a new Browser, its input and the output for the route. Use a
    dedicated receiver so another consumer cannot take a discovery reply.

    Keyword arguments

        cancel
            Pass a Cancellation object. Call its cancel() method to stop the
            operation.
        payload_limit
            Maximum incoming SysEx payload in bytes on MIDI 1 and UMP,
            excluding framing.
        byte_limit
            Byte budget for incoming UMP SysEx7 assembly.

    Returns

        A BrowseReport. Check status and uncertain_token before deciding
        whether to start another discovery.

    See also

        Browser, Session, Route
    """
