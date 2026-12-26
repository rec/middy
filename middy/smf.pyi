"""Read and write Standard MIDI Files. Preserve track numbers and absolute
ticks when editing events. Use Timeline to convert ticks to elapsed time.
"""

from collections.abc import Iterator
from os import PathLike
from typing import BinaryIO

from . import events, messages, translation
from .events import Rational

class Header:
    """File format, number of tracks and exact 16-bit timing division."""
    def __init__(
        self,
        *,
        format: int,
        tracks: int,
        division: int,
        extra: bytes | bytearray | memoryview | None = None,
    ) -> None: ...
    @property
    def format(self) -> int:
        """Standard MIDI File format number, 0, 1 or 2."""
    @property
    def tracks(self) -> int:
        """Track count declared by the header."""
    @property
    def division(self) -> int:
        """Raw timing field encoding ticks per quarter note or SMPTE timing."""
    @property
    def extra(self) -> bytes:
        """Additional bytes preserved after the standard header fields."""
    def replace(self, **changes: object) -> Header:
        """Return a validated copy with the specified fields changed."""

class Meta:
    """A meta event with its type byte and payload."""
    def __init__(self, *, kind: int, data: bytes | bytearray | memoryview) -> None: ...
    @property
    def kind(self) -> int:
        """Meta event type byte."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    def replace(self, **changes: object) -> Meta:
        """Return a validated copy with the specified fields changed."""

class SysExFragment:
    """One file fragment of a System Exclusive or escape event."""
    def __init__(
        self, *, status: int, data: bytes | bytearray | memoryview
    ) -> None: ...
    @property
    def status(self) -> int:
        """Status byte identifying a SysEx start or escape fragment."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    def replace(self, **changes: object) -> SysExFragment:
        """Return a validated copy with the specified fields changed."""

class UnknownChunk:
    """Unrecognized chunk retained with its original identifier and payload."""
    def __init__(self, *, id: bytes, data: bytes | bytearray | memoryview) -> None: ...
    @property
    def id(self) -> bytes:
        """Four-byte chunk identifier."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    def replace(self, **changes: object) -> UnknownChunk:
        """Return a validated copy with the specified fields changed."""

class Event:
    """A record located at a tick on a particular track."""
    def __init__(
        self,
        *,
        track: int,
        tick: int | str,
        record: messages.Message | Meta | SysExFragment | UnknownChunk,
    ) -> None: ...
    @property
    def track(self) -> int:
        """Zero-based track number."""
    @property
    def tick(self) -> int:
        """Absolute tick within the track."""
    @property
    def record(self) -> messages.Message | Meta | SysExFragment | UnknownChunk:
        """Message or file-specific data stored at this position."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    def transpose(self, semitones: int | str) -> Event:
        """Shift note addresses while preserving the tick and track. Reject
        pitches outside MIDI numbers 0 through 127.
        """
    def replace(self, **changes: object) -> Event:
        """Return a validated copy with the specified fields changed."""

class Reader:
    """Iterate over file events in track order."""
    def __init__(
        self,
        source: str | PathLike[str] | BinaryIO,
        *,
        payload_limit: int | str = 1_048_576,
    ) -> None: ...
    @property
    def header(self) -> Header:
        """Header read from the beginning of the file."""
    def __iter__(self) -> Iterator[Event]: ...
    def __next__(self) -> Event: ...
    def __enter__(self) -> Reader: ...
    def __exit__(self, kind: object, error: object, traceback: object) -> None: ...
    def close(self) -> None:
        """Release owned resources. Borrowed streams remain open."""

class Writer:
    """Write track events using a supplied header."""
    def __init__(
        self,
        destination: str | PathLike[str] | BinaryIO,
        *,
        header: Header,
        overwrite: bool = False,
        payload_limit: int | str = 1_048_576,
    ) -> None: ...
    def write(self, event: Event) -> None:
        """Append an event to its track in tick order."""
    def finish(self) -> None:
        """Finish the stream and check for incomplete data."""

class ExportReport:
    """Conversion outcome, tick rounding error and resulting file events."""
    @property
    def status(self) -> translation.TranslationStatus:
        """Translation outcome, including any precision loss."""
    @property
    def reason(self) -> str:
        """Explanation of the reported outcome."""
    @property
    def rounding_error_ticks(self) -> Rational:
        """Exact error from rounding to a whole file tick."""
    @property
    def events(self) -> list[Event]:
        """File events produced by the conversion."""

def export_event(
    event: messages.Message,
    *,
    header: Header,
    origin: events.Timestamp,
    track: int = 0,
    tempo: float | str = 120.0,
    mapping: events.ClockMapping | None = None,
    allow_loss: bool = False,
) -> ExportReport:
    """Convert a timestamped message to file events relative to an origin.
    Allow loss explicitly for inexact conversion.
    """

class Timeline:
    """Resolve ticks against the division and tempo changes of a sequence."""
    def __init__(
        self,
        header: Header,
        *,
        stream: str,
        sequence: int | None = None,
        payload_limit: int | str = 1_048_576,
    ) -> None: ...
    @property
    def clock(self) -> events.Clock:
        """Clock that defines the origin and units of the timestamps."""
    @property
    def origin(self) -> events.Timestamp:
        """Timestamp used as the zero point for relative times."""
    def feed(self, event: Event) -> list[events.InputItem]:
        """Process one event in timeline order and return any resulting input
        items.
        """
    def finish(self) -> list[events.InputItem]:
        """Complete the timeline and return any remaining input items."""

def validate_meta(
    kind: int, data: bytes | bytearray | memoryview, *, offset: int | str = 0
) -> None:
    """Check a meta event's type and payload, reporting errors at the
    supplied offset.
    """
