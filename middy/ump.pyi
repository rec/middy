"""Encode and decode Universal MIDI Packets as sequences of 32-bit words.
Use a Decoder for chunks that may split packets and an Assembler for
data carried by multiple packets.
Choose byte order explicitly when converting words for a transport or file.
"""

from enum import Enum
from typing import Final

from . import events, messages
from .messages import Message

DEFAULT_SYSEX_PAYLOAD_LIMIT: Final[int]

class Noop(Message):
    """Utility packet with no musical effect."""
    def __init__(self) -> None: ...
    def replace(self, **changes: object) -> Noop:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class JrClock(Message):
    """Jitter reduction clock value sent by the transmitter.

    Keyword arguments

        ticks
            Clock count in the units of this utility message.
    """
    def __init__(self, *, ticks: int | str) -> None: ...
    @property
    def ticks(self) -> int:
        """Clock count in the units of this utility message."""
    def replace(self, **changes: object) -> JrClock:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class JrTimestamp(Message):
    """Jitter reduction timestamp for subsequent traffic.

    Keyword arguments

        ticks
            Clock count in the units of this utility message.
    """
    def __init__(self, *, ticks: int | str) -> None: ...
    @property
    def ticks(self) -> int:
        """Clock count in the units of this utility message."""
    def replace(self, **changes: object) -> JrTimestamp:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class DeltaClockstampTicksPerQuarter(Message):
    """Set the number of delta clockstamp ticks per quarter note.

    Keyword arguments

        ticks
            Clock count in the units of this utility message.
    """
    def __init__(self, *, ticks: int | str) -> None: ...
    @property
    def ticks(self) -> int:
        """Clock count in the units of this utility message."""
    def replace(self, **changes: object) -> DeltaClockstampTicksPerQuarter:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class DeltaClockstamp(Message):
    """Advance the sequence by a count of delta clockstamp ticks.

    Keyword arguments

        ticks
            Clock count in the units of this utility message.
    """
    def __init__(self, *, ticks: int | str) -> None: ...
    @property
    def ticks(self) -> int:
        """Clock count in the units of this utility message."""
    def replace(self, **changes: object) -> DeltaClockstamp:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class SysEx7Packet(Message):
    """A complete seven-bit SysEx payload or one fragment of it.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        format
            Packet position within a complete or multipart message.
        data
            Payload bytes in transmission order.
    """
    def __init__(
        self, *, group: int, format: int, data: bytes | bytearray | memoryview
    ) -> None: ...
    @property
    def group(self) -> int:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def format(self) -> int:
        """Packet position within a complete or multipart message."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    def replace(self, **changes: object) -> SysEx7Packet:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class SysEx8Packet(Message):
    """Eight-bit SysEx data addressed by group and stream identifier.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        format
            Packet position within a complete or multipart message.
        stream_id
            SysEx8 stream identifier within the group.
        data
            Payload bytes in transmission order.
        aborted
            Whether the sender terminated the SysEx8 transfer early.
    """
    def __init__(
        self,
        *,
        group: int,
        format: int,
        stream_id: int,
        data: bytes | bytearray | memoryview,
        aborted: bool = False,
    ) -> None: ...
    @property
    def group(self) -> int:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def format(self) -> int:
        """Packet position within a complete or multipart message."""
    @property
    def stream_id(self) -> int:
        """SysEx8 stream identifier within the group."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    @property
    def aborted(self) -> bool:
        """Whether the sender terminated the SysEx8 transfer early."""
    def replace(self, **changes: object) -> SysEx8Packet:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class MixedDataSet(Message):
    """Preserve the fourteen bytes after the data set identifier. One packet
    implies no acknowledgment of the transfer.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        header
            Whether this packet begins a Mixed Data Set chunk.
        mds_id
            Identifier linking a Mixed Data Set header and its payload.
        data
            Payload bytes in transmission order.
    """
    def __init__(
        self,
        *,
        group: int,
        header: bool,
        mds_id: int,
        data: bytes | bytearray | memoryview,
    ) -> None: ...
    @property
    def group(self) -> int:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def header(self) -> bool:
        """Whether this packet begins a Mixed Data Set chunk."""
    @property
    def mds_id(self) -> int:
        """Identifier linking a Mixed Data Set header and its payload."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    def replace(self, **changes: object) -> MixedDataSet:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class FlexData(Message):
    """Flexible data packet carrying timing, musical metadata or text.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        format
            Packet position within a complete or multipart message.
        channel
            MIDI channel from 1 to 16 when assigned.
        status_bank
            Bank defining how to interpret the Flex Data status.
        status
            Message subtype within its packet family.
        data
            Three 32-bit data words.
    """
    def __init__(
        self,
        *,
        group: int,
        format: int,
        channel: int | None,
        status_bank: int,
        status: int,
        data: list[int] | tuple[int, ...],
    ) -> None: ...
    @property
    def group(self) -> int:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def format(self) -> int:
        """Packet position within a complete or multipart message."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def status_bank(self) -> int:
        """Bank defining how to interpret the Flex Data status."""
    @property
    def status(self) -> int:
        """Message subtype within its packet family."""
    @property
    def data(self) -> tuple[int, ...]:
        """Payload bytes in transmission order."""
    def replace(self, **changes: object) -> FlexData:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class StreamMessage(Message):
    """Stream-level endpoint, configuration or clip message.

    Keyword arguments

        format
            Packet position within a complete or multipart message.
        status
            Message subtype within its packet family.
        data
            Payload bytes in transmission order.
    """
    def __init__(
        self, *, format: int, status: int, data: bytes | bytearray | memoryview
    ) -> None: ...
    @property
    def format(self) -> int:
        """Packet position within a complete or multipart message."""
    @property
    def status(self) -> int:
        """Message subtype within its packet family."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    def replace(self, **changes: object) -> StreamMessage:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class OpaquePacket(Message):
    """Uninterpreted words retained for an unknown packet.

    Keyword arguments

        words
            Original 32-bit words in packet order.
    """
    def __init__(self, *, words: list[int] | tuple[int, ...]) -> None: ...
    @property
    def words(self) -> tuple[int, ...]:
        """Original 32-bit words in packet order."""
    def replace(self, **changes: object) -> OpaquePacket:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class DecodeDiagnostic:
    """Location and cause of a packet decoding error."""
    @property
    def word_offset(self) -> int:
        """Position of the problem in the input word stream."""
    @property
    def reason(self) -> str:
        """Explanation of the reported outcome."""

class Decoder:
    """Retain incomplete packets between successive chunks of words.

    Keyword arguments

        preserve_undecodable
            Keep complete packets with unknown types or malformed contents
            as opaque data.
    """
    def __init__(self, *, preserve_undecodable: bool = False) -> None: ...
    def feed(
        self, words: list[int] | tuple[int, ...]
    ) -> list[Message | DecodeDiagnostic]:
        """Decode the next words and return messages and diagnostics in order."""
    def finish(self) -> list[Message | DecodeDiagnostic]:
        """Finish the stream and check for incomplete data."""
    def reset(self) -> None:
        """Discard accumulated state before processing a new stream."""

class DataKind(Enum):
    """Family of the assembled payload, such as SysEx7 or SysEx8."""

    SysEx7 = ...
    SysEx8 = ...
    FlexData = ...
    StreamText = ...

class AssemblyDiagnostic(Enum):
    """Cause of a failed or incomplete multipart transfer."""

    Interrupted = ...
    UnexpectedContinuation = ...
    Aborted = ...
    PayloadLimit = ...
    StreamLimit = ...
    MalformedText = ...
    TooManyPackets = ...
    Truncated = ...

class AssembledData:
    """Payload and addressing information recovered from one or more packets."""
    @property
    def kind(self) -> DataKind:
        """Protocol family of the reconstructed data."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def stream_id(self) -> int | None:
        """SysEx8 stream identifier within the group."""
    @property
    def function_block(self) -> int | None:
        """Function block associated with the assembled data, if present."""
    @property
    def status_bank(self) -> int | None:
        """Bank defining how to interpret the Flex Data status."""
    @property
    def status(self) -> int | None:
        """Message subtype within its packet family."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    @property
    def text(self) -> str | None:
        """Decoded text for payloads carrying a string."""

class Capabilities:
    """Protocol support and SysEx8 capacity of an endpoint.

    Keyword arguments

        midi1
            Whether the endpoint supports MIDI 1.
        midi2
            Whether the endpoint supports MIDI 2.
        sysex8_streams
            Number of supported SysEx8 streams.
    """
    def __init__(self, *, midi1: bool, midi2: bool, sysex8_streams: int) -> None: ...
    @property
    def midi1(self) -> bool:
        """Whether the endpoint supports MIDI 1."""
    @property
    def midi2(self) -> bool:
        """Whether the endpoint supports MIDI 2."""
    @property
    def sysex8_streams(self) -> int:
        """Number of supported SysEx8 streams."""
    def supports(self, message: Message) -> bool | None:
        """Check declared capabilities. An absent answer means these declarations
        cannot establish support.
        """
    def replace(self, **changes: object) -> Capabilities:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

def encode(message: Message) -> tuple[int, ...]:
    """Encode one message as a sequence of UMP words.

    >>> import middy as md

    >>> attack = md.NoteOn('C4', 90, channel=1, group=2)
    >>> words = md.ump.encode(attack)
    >>> assert md.ump.decode(words) == attack
    """

def decode(
    words: list[int] | tuple[int, ...], *, preserve_undecodable: bool = False
) -> Message:
    """Decode a complete packet from its words.

    Keyword arguments

        preserve_undecodable
            Keep complete packets with unknown types or malformed contents
            as opaque data.
    """

def bytes_to_words(
    data: bytes | bytearray | memoryview, *, byteorder: str
) -> tuple[int, ...]:
    """Interpret groups of four bytes using the selected byte order.

    >>> import middy as md

    >>> data = bytes.fromhex('20 90 3C 5A')
    >>> assert md.ump.bytes_to_words(data, byteorder='big') == (0x20903C5A,)

    Keyword arguments

        byteorder
            Choose 'big' or 'little' for the byte order within each word.
    """

def words_to_bytes(words: list[int] | tuple[int, ...], *, byteorder: str) -> bytes:
    """Serialize packet words using the selected byte order.

    Keyword arguments

        byteorder
            Choose 'big' or 'little' for the byte order within each word.
    """

def packetize_sysex7(
    message: messages.SysEx,
    *,
    payload_limit: int | str = DEFAULT_SYSEX_PAYLOAD_LIMIT,
) -> list[SysEx7Packet]:
    """Split seven-bit data into ordered SysEx7 packets for one group. The
    default payload limit is 1 MiB.

    Keyword arguments

        payload_limit
            Maximum size of one payload in bytes.
    """

def packetize_sysex8(
    *,
    group: int,
    stream_id: int,
    data: bytes | bytearray | memoryview,
    payload_limit: int | str = DEFAULT_SYSEX_PAYLOAD_LIMIT,
) -> list[SysEx8Packet]:
    """Split bytes into SysEx8 packets for a group and stream. The default
    payload limit is 1 MiB.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        stream_id
            SysEx8 stream identifier within the group.
        data
            Payload bytes in transmission order.
        payload_limit
            Maximum size of one payload in bytes.
    """

def packetize_flex_text(
    *, group: int, channel: int | None, status_bank: int, status: int, text: str
) -> list[FlexData]:
    """Encode text as one or more Flex Data packets.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        channel
            MIDI channel from 1 to 16 when assigned.
        status_bank
            Bank defining how to interpret the Flex Data status.
        status
            Message subtype within its packet family.
        text
            Text to encode across one or more packets.
    """

def packetize_stream_text(
    *, status: int, function_block: int | None, text: str
) -> list[StreamMessage]:
    """Encode text as one or more stream packets.

    Keyword arguments

        status
            Message subtype within its packet family.
        function_block
            Function block associated with the assembled data, if present.
        text
            Text to encode across one or more packets.
    """

def tempo(*, group: int, bpm: float | str) -> FlexData:
    """Build a Flex Data tempo message from quarter notes per minute. The
    period must be an exact multiple of 10 nanoseconds.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        bpm
            Quarter notes per minute or a tempo expression such as '120
            bpm'.
    """

def time_signature(
    *,
    group: int,
    numerator: int,
    denominator_power: int,
    thirtyseconds_per_quarter: int,
) -> FlexData:
    """Build a Flex Data time signature message.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        numerator
            Number of beats per bar, from 1 to 256.
        denominator_power
            Power of two for the beat unit. Use 2 for a quarter note or 3
            for an eighth.
        thirtyseconds_per_quarter
            Number of notated thirty-second notes per MIDI quarter note.
    """

def metronome(
    *,
    group: int,
    clocks_per_primary: int,
    accent1: int,
    accent2: int,
    accent3: int,
    subdivision1: int,
    subdivision2: int,
) -> FlexData:
    """Specify metronome clicks and accents in a Flex Data message.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        clocks_per_primary
            MIDI clocks between primary metronome clicks.
        accent1
            First metronome accent pattern.
        accent2
            Second metronome accent pattern.
        accent3
            Third metronome accent pattern.
        subdivision1
            First level of metronome subdivision.
        subdivision2
            Second level of metronome subdivision.
    """

def key_signature(
    *, group: int, channel: int | None, sharps_flats: int, tonic: int
) -> FlexData:
    """Specify a key signature for a group in a Flex Data message.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        channel
            MIDI channel from 1 to 16 when assigned.
        sharps_flats
            Signed key signature value, negative for flats and positive for
            sharps.
        tonic
            Encoded tonic from 0 to 7.
    """

def endpoint_discovery(*, major: int, minor: int, filter: int) -> StreamMessage:
    """Request selected endpoint information using a version and filter.

    Keyword arguments

        major
            Major UMP version number.
        minor
            Minor UMP version number.
        filter
            Bit mask selecting the information to request.
    """

def endpoint_info(
    *,
    major: int,
    minor: int,
    static_blocks: bool,
    function_blocks: int,
    midi1: bool,
    midi2: bool,
    rx_jr: bool,
    tx_jr: bool,
) -> StreamMessage:
    """Advertise endpoint protocol and function block information.

    Keyword arguments

        major
            Major UMP version number.
        minor
            Minor UMP version number.
        static_blocks
            Whether the function block configuration is fixed.
        function_blocks
            Number of function blocks on the endpoint.
        midi1
            Whether the endpoint supports MIDI 1.
        midi2
            Whether the endpoint supports MIDI 2.
        rx_jr
            Receive support for jitter reduction timestamps.
        tx_jr
            Transmit support for jitter reduction timestamps.
    """

def device_identity(
    *,
    manufacturer: bytes | bytearray | memoryview,
    family: int,
    model: int,
    revision: bytes | bytearray | memoryview,
) -> StreamMessage:
    """Build a stream notification carrying the device identity.

    Keyword arguments

        manufacturer
            Manufacturer identifier as one or three MIDI data bytes.
        family
            Device family code.
        model
            Model code within the device family.
        revision
            Four revision bytes supplied by the device.
    """

def stream_configuration(
    *, request: bool, protocol: int, rx_jr: bool, tx_jr: bool
) -> StreamMessage:
    """Build a stream configuration message for a selected protocol.

    Keyword arguments

        request
            True for a configuration request, False for a notification.
        protocol
            MIDI protocol selected for the stream.
        rx_jr
            Receive support for jitter reduction timestamps.
        tx_jr
            Transmit support for jitter reduction timestamps.
    """

def function_block_discovery(*, block: int, filter: int) -> StreamMessage:
    """Request information about a function block.

    Keyword arguments

        block
            Function block number.
        filter
            Bit mask selecting the information to request.
    """

def function_block_info(
    *,
    active: bool,
    block: int,
    ui_hint: int,
    midi1_port: int,
    direction: int,
    first_group: int,
    groups: int,
    midi_ci_version: int,
    sysex8_streams: int,
) -> StreamMessage:
    """Describe a function block and the groups it covers.

    Keyword arguments

        active
            Whether the function block is currently active.
        block
            Function block number.
        ui_hint
            Direction hint for displaying the block to a user.
        midi1_port
            MIDI 1 port compatibility code.
        direction
            Direction of MIDI traffic through the block.
        first_group
            First UMP group assigned to the block.
        groups
            Number of consecutive groups assigned to the block.
        midi_ci_version
            MIDI-CI version supported by this block.
        sysex8_streams
            Number of supported SysEx8 streams.
    """

def start_of_clip() -> StreamMessage:
    """Mark the start of the clip sequence."""

def end_of_clip() -> StreamMessage:
    """Mark the end of the clip sequence."""

class Assembler:
    """Reconstruct multipart payloads within configured stream and byte
    limits.

    Keyword arguments

        payload_limit
            Maximum size of one payload in bytes.
        byte_limit
            Byte budget for the operation.
        stream_limit
            Maximum number of simultaneous assembly streams.
    """
    def __init__(
        self,
        *,
        payload_limit: int | str = DEFAULT_SYSEX_PAYLOAD_LIMIT,
        byte_limit: int | str = 8_388_608,
        stream_limit: int = 64,
    ) -> None: ...
    def feed(self, item: events.InputItem) -> list[events.Observation]:
        """Process the next input in arrival order and return its observations."""
    def reset(self) -> None:
        """Discard accumulated state before processing a new stream."""
    @property
    def retained_bytes(self) -> int:
        """Bytes currently buffered across partial transfers."""
    @property
    def active_streams(self) -> int:
        """Number of partial transfers awaiting more packets."""
    def finish(self) -> list[events.Observation]:
        """Finish the stream and check for incomplete data."""

def word_count(first: int) -> int:
    """Determine packet length in words from the first word."""
