"""Represent pitches and exchange MIDI Tuning Standard (MTS) messages.
Device IDs, tuning banks and program numbers run from 0 to 127.
"""

from enum import Enum
from os import PathLike
from typing import TYPE_CHECKING, BinaryIO

if TYPE_CHECKING:
    from ufor.tuning import Tuning

from . import events, messages, midi, testing
from .notes import Note

class Pitch:
    """Represent a pitch by a semitone number and a fraction in units of
    1/16384 semitone. The all-ones value is reserved for NoChange.
    """
    def __init__(self, *, semitone: int, fraction: int) -> None: ...
    @property
    def semitone(self) -> int:
        """Whole semitone component of the pitch."""
    @property
    def fraction(self) -> int:
        """Fourteen-bit fraction above the whole semitone."""
    @property
    def frequency_hz(self) -> float:
        """Frequency in hertz using A4 at 440 Hz as the reference."""
    @staticmethod
    def from_frequency(*, frequency_hz: float | str) -> PitchConversion:
        """Find the representable pitch for a frequency and report the rounding
        error.
        """
    @staticmethod
    def from_cents(*, note: int | str | Note, cents: float | str) -> PitchConversion:
        """Convert cents to protocol units and report the quantization error."""
    def replace(self, *, semitone: int = ..., fraction: int = ...) -> Pitch:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class NoChange:
    """Leave the tuning of the addressed key unchanged."""
    def __init__(self) -> None: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class TuningTable:
    """One pitch or NoChange entry for each of the 128 MIDI keys."""
    def __init__(
        self, *, values: list[Pitch | NoChange] | tuple[Pitch | NoChange, ...]
    ) -> None: ...
    @property
    def values(self) -> tuple[Pitch | NoChange, ...]:
        """Ordered entries indexed by MIDI key or scale degree."""
    def replace(
        self, *, values: list[Pitch | NoChange] | tuple[Pitch | NoChange, ...] = ...
    ) -> TuningTable:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class NoteTuning:
    """Pair a MIDI key with the pitch to apply to it."""
    def __init__(self, *, note: int | str | Note, pitch: Pitch | NoChange) -> None: ...
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def pitch(self) -> Pitch | NoChange:
        """Pitch assigned to the key or obtained by conversion."""
    def replace(
        self, *, note: int | str | Note = ..., pitch: Pitch | NoChange = ...
    ) -> NoteTuning:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class ScaleOffsets:
    """Twelve offsets from C through B. Seven-bit units are cents.
    Fourteen-bit units are 100/8192 cents, with a positive limit just
    below 100 cents.
    """
    def __init__(
        self, *, resolution: int, values: list[int] | tuple[int, ...]
    ) -> None: ...
    @property
    def resolution(self) -> int:
        """Number of bits used to represent the value."""
    @property
    def values(self) -> tuple[int, ...]:
        """Ordered entries indexed by MIDI key or scale degree."""
    @staticmethod
    def from_cents(
        *, resolution: int, cents: list[float | str] | tuple[float | str, ...]
    ) -> ScaleConversion:
        """Convert cents to protocol units and report the quantization error."""
    def replace(
        self, *, resolution: int = ..., values: list[int] | tuple[int, ...] = ...
    ) -> ScaleOffsets:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class PitchConversion:
    """Quantized MTS pitch with its conversion error in cents."""
    @property
    def pitch(self) -> Pitch:
        """Pitch assigned to the key or obtained by conversion."""
    @property
    def error_cents(self) -> float:
        """Difference introduced by quantization, in cents."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class ScaleConversion:
    """Quantized scale offsets with an error for each pitch class."""
    @property
    def offsets(self) -> ScaleOffsets:
        """Tuning adjustments for the twelve pitch classes."""
    @property
    def error_cents(self) -> tuple[float, ...]:
        """Difference introduced by quantization, in cents."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class BulkDumpRequest(messages.Message):
    """Request the contents of a tuning program."""
    def __init__(
        self, *, device_id: int, program: int, bank: int | None = None
    ) -> None: ...
    @property
    def bank(self) -> int | None:
        """Tuning bank number when using banked messages."""
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def program(self) -> int:
        """Zero-based tuning program number."""
    def replace(
        self,
        *,
        device_id: int = ...,
        program: int = ...,
        bank: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> BulkDumpRequest:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class BulkDump(messages.Message):
    """Complete named tuning table for one program."""
    def __init__(
        self,
        *,
        device_id: int,
        program: int,
        name: str,
        table: TuningTable,
        bank: int | None = None,
    ) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def program(self) -> int:
        """Zero-based tuning program number."""
    @property
    def name(self) -> str:
        """Name stored in the tuning dump."""
    @property
    def table(self) -> TuningTable:
        """Complete set of key tunings."""
    @property
    def bank(self) -> int | None:
        """Tuning bank number when using banked messages."""
    def replace(
        self,
        *,
        device_id: int = ...,
        program: int = ...,
        name: str = ...,
        table: TuningTable = ...,
        bank: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> BulkDump:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class ScaleOctaveDump(messages.Message):
    """Named scale offsets for a bank and program."""
    def __init__(
        self,
        *,
        device_id: int,
        bank: int,
        program: int,
        name: str,
        offsets: ScaleOffsets,
    ) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def bank(self) -> int:
        """Tuning bank number when using banked messages."""
    @property
    def program(self) -> int:
        """Zero-based tuning program number."""
    @property
    def name(self) -> str:
        """Name stored in the tuning dump."""
    @property
    def offsets(self) -> ScaleOffsets:
        """Tuning adjustments for the twelve pitch classes."""
    def replace(
        self,
        *,
        device_id: int = ...,
        bank: int = ...,
        program: int = ...,
        name: str = ...,
        offsets: ScaleOffsets = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ScaleOctaveDump:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class NoteChange(messages.Message):
    """Retune selected keys in a program."""
    def __init__(
        self,
        *,
        device_id: int,
        program: int,
        changes: list[NoteTuning] | tuple[NoteTuning, ...],
        bank: int | None = None,
        realtime: bool = True,
    ) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def program(self) -> int:
        """Zero-based tuning program number."""
    @property
    def changes(self) -> tuple[NoteTuning, ...]:
        """Key and pitch assignments in message order."""
    @property
    def bank(self) -> int | None:
        """Tuning bank number when using banked messages."""
    @property
    def realtime(self) -> bool:
        """Whether the message uses the real-time variant of MTS."""
    def replace(
        self,
        *,
        device_id: int = ...,
        program: int = ...,
        changes: list[NoteTuning] | tuple[NoteTuning, ...] = ...,
        bank: int | None = ...,
        realtime: bool = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> NoteChange:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class ScaleOctaveChange(messages.Message):
    """Apply octave-repeating pitch offsets to selected channels."""
    def __init__(
        self,
        *,
        device_id: int,
        realtime: bool,
        channels: list[int] | tuple[int, ...],
        offsets: ScaleOffsets,
    ) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def realtime(self) -> bool:
        """Whether the message uses the real-time variant of MTS."""
    @property
    def channels(self) -> tuple[int, ...]:
        """Channels selected for the scale adjustment."""
    @property
    def offsets(self) -> ScaleOffsets:
        """Tuning adjustments for the twelve pitch classes."""
    def replace(
        self,
        *,
        device_id: int = ...,
        realtime: bool = ...,
        channels: list[int] | tuple[int, ...] = ...,
        offsets: ScaleOffsets = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ScaleOctaveChange:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class ChecksumStatus(Enum):
    """Distinguish verified, invalid and inapplicable checksums."""

    NotPresent = ...
    Matches = ...
    LegacyMismatch = ...

class Decoded:
    """Decoded MTS message with its checksum result."""
    @property
    def message(
        self,
    ) -> BulkDumpRequest | BulkDump | ScaleOctaveDump | NoteChange | ScaleOctaveChange:
        """Structured tuning value recovered from SysEx."""
    @property
    def checksum(self) -> ChecksumStatus:
        """Verification result for this message's checksum."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

def decode(message: messages.SysEx) -> Decoded | None:
    """Return no result for unknown forms and report malformed recognized
    messages as errors. Preserve structurally valid legacy dumps even if
    the checksum differs.
    """

class RequestStatus(Enum):
    """Progress or outcome of waiting for a tuning reply."""

    Pending = ...
    Completed = ...
    TimedOut = ...
    Cancelled = ...

class ReplyTracker:
    """Match replies to one outstanding unicast request using monotonic time.
    An identical late or unsolicited reply is indistinguishable from a
    response.
    """
    def __init__(
        self,
        *,
        request: BulkDumpRequest,
        now_ns: int | str,
        timeout: float | str,
    ) -> None: ...
    @property
    def status(self) -> RequestStatus:
        """Current stage or terminal outcome of the request."""
    @property
    def deadline_ns(self) -> int:
        """Reply deadline in nanoseconds on the caller's clock."""
    def poll(self, *, now_ns: int | str) -> RequestStatus:
        """Check for expiry at the supplied time in nanoseconds."""
    def cancel(self) -> RequestStatus:
        """Request cancellation of the current operation."""
    def observe(
        self,
        message: BulkDumpRequest
        | BulkDump
        | ScaleOctaveDump
        | NoteChange
        | ScaleOctaveChange,
        *,
        now_ns: int | str,
    ) -> bool:
        """Check whether the supplied message answers the outstanding request."""

class Decoder:
    """Observe tuning messages from live input or assembled SysEx data."""
    def __init__(self, *, group: int | None = None) -> None: ...
    def feed(self, item: events.InputItem) -> list[events.Observation]:
        """Process the next input in arrival order and return its observations."""
    def feed_assembled(
        self, observation: events.Observation
    ) -> list[events.Observation]:
        """Interpret a complete payload produced by a UMP assembler."""
    def reset(self) -> None:
        """Discard accumulated state before processing a new stream."""

class QueryReport:
    """Request progress, received reply and final status."""
    @property
    def status(self) -> str:
        """Current stage or terminal outcome of the request."""
    @property
    def request_sent(self) -> bool:
        """Whether the sender confirmed the request."""
    @property
    def uncertain_send(self) -> bool:
        """Whether a send may have reached the device without confirmation."""
    @property
    def ignored_events(self) -> int:
        """Input events that did not contribute to the reply."""
    @property
    def deadline_ns(self) -> int | None:
        """Reply deadline in nanoseconds on the caller's clock."""
    @property
    def reply(self) -> messages.SysEx | None:
        """Matching SysEx response, if received."""
    @property
    def decoded(self) -> Decoded | None:
        """Parsed response and checksum status, when available."""
    @property
    def reason(self) -> str | None:
        """Explanation of the reported outcome."""

class Query:
    """Manage a single request, send confirmation, deadline and matching
    reply.
    """
    def __init__(
        self,
        *,
        request: BulkDumpRequest,
        stream: str,
        timeout: float | str,
    ) -> None: ...
    def prepare(self, now_ns: int | str) -> messages.SysEx:
        """Build the outgoing SysEx request before sending it."""
    def confirm(self, now_ns: int | str) -> None:
        """Record successful transmission at the supplied time."""
    def poll(self, now_ns: int | str) -> None:
        """Check for expiry at the supplied time in nanoseconds."""
    def feed(self, item: events.InputItem, now_ns: int | str) -> None:
        """Check the next input item for a matching reply at the supplied time."""
    def fail(self, reason: str) -> None:
        """Terminate the query with the supplied failure reason."""
    def cancel(self, reason: str) -> None:
        """Request cancellation of the current operation."""
    def snapshot(self) -> QueryReport:
        """Return the current observations without clearing them."""
    def write(self, destination: str | PathLike[str] | BinaryIO) -> None:
        """Save the captured reply to a file or binary stream."""

def convert(source: Tuning, note: int | str | Note) -> NoteTuning:
    """Convert one uFor tuning key to MTS. Keys outside finite coverage raise
    KeyError.
    """

def bulk_dump[T: int | str | Note](
    source: Tuning,
    *,
    notes: list[T],
    device_id: int,
    program: int = 0,
    name: str,
    bank: int | None = None,
) -> BulkDump:
    """Build a 128-key tuning dump without opening ports. Omitted keys retain
    their tuning.

    Unmapped uFor keys also keep their tuning. Invalid frequencies and
    evaluation errors propagate.
    """

def note_changes(
    result: list[NoteTuning],
    *,
    device_id: int,
    program: int,
    realtime: bool,
    bank: int | None = None,
) -> list[NoteChange]:
    """Split changes into ordered batches of at most 127 keys. Unbanked
    changes require real-time mode. Omitted keys stay unchanged and
    explicit NoChange entries are retained.
    """

def query(
    query: Query,
    receiver: midi.Input | testing.Input,
    output: midi.Output | testing.Output,
    *,
    cancel: events.Cancellation | None = None,
) -> QueryReport:
    """Send once and receive until the query ends. The caller retains both MIDI 1
    connections. The queued receiver's stream must match the query's stream
    or be a slash-delimited ancestor or descendant. A stream mismatch leaves
    the query ready to use.

    Previously queued input is eligible. MTS has no transaction ID to
    distinguish an identical old dump from a new reply.
    """

def _ufor_tuning_type() -> type[Tuning]: ...
