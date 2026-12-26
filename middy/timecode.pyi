"""Decode MIDI Time Code positions from full-frame messages or a sequence
of quarter frames.
"""

from enum import Enum

from . import events, messages

class FrameRate(Enum):
    """SMPTE frame numbering convention, including drop-frame timecode."""

    Fps24 = ...
    Fps25 = ...
    DropFrame30 = ...
    Fps30 = ...

class FullFrame(messages.Message):
    """Universal SysEx message carrying a complete timecode position."""
    def __init__(
        self,
        *,
        device_id: int,
        rate: FrameRate,
        hours: int | str,
        minutes: int | str,
        seconds: int | str,
        frames: int | str,
    ) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def rate(self) -> FrameRate:
        """Frame rate and drop-frame convention."""
    @property
    def hours(self) -> int:
        """Hour of the timecode day."""
    @property
    def minutes(self) -> int:
        """Minute within the hour."""
    @property
    def seconds(self) -> int:
        """Second within the minute."""
    @property
    def frames(self) -> int:
        """Frame number within the second."""
    def replace(
        self,
        *,
        device_id: int = ...,
        rate: FrameRate = ...,
        hours: int | str = ...,
        minutes: int | str = ...,
        seconds: int | str = ...,
        frames: int | str = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> FullFrame:
        """Return a validated copy with the specified fields changed."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

def decode(message: messages.SysEx) -> FullFrame | None:
    """Recognize a full-frame timecode message in a SysEx payload."""

class Position:
    """Hours, minutes, seconds and frame number at a specified frame rate."""
    def __init__(
        self,
        *,
        rate: FrameRate,
        hours: int | str,
        minutes: int | str,
        seconds: int | str,
        frames: int | str,
    ) -> None: ...
    @property
    def rate(self) -> FrameRate:
        """Frame rate and drop-frame convention."""
    @property
    def hours(self) -> int:
        """Hour of the timecode day."""
    @property
    def minutes(self) -> int:
        """Minute within the hour."""
    @property
    def seconds(self) -> int:
        """Second within the minute."""
    @property
    def frames(self) -> int:
        """Frame number within the second."""
    def advance(self, *, frames: int | str) -> Position:
        """Move by a frame count using the position's frame numbering convention."""
    def replace(self, **changes: object) -> Position:
        """Return a validated copy with the specified fields changed."""

class AssemblyDiagnostic(Enum):
    """Reason that quarter-frame assembly was disrupted."""

    Discontinuity = ...
    Malformed = ...
    Timeout = ...
    Relocated = ...
    Reset = ...

class TimecodeObservation:
    """Encoded position and the position corrected for assembly delay."""
    @property
    def encoded(self) -> Position:
        """Position carried by the received message pieces."""
    @property
    def compensated(self) -> Position:
        """Position adjusted for the time spent transmitting quarter frames."""
    @property
    def direction(self) -> int:
        """Direction of travel inferred from the quarter-frame order."""
    @property
    def locked(self) -> bool:
        """Whether the assembler has synchronized with the timecode stream."""

class AssemblyResult:
    """Result of processing timecode, including any diagnostic."""
    @property
    def observation(self) -> TimecodeObservation | None:
        """Reconstructed position, when available."""
    @property
    def diagnostic(self) -> AssemblyDiagnostic | None:
        """Assembly problem, if any."""

class Assembler:
    """Collect quarter-frame pieces in either direction and detect loss of
    lock.
    """
    @property
    def locked(self) -> bool:
        """Whether the assembler has synchronized with the timecode stream."""
    def __init__(self, *, timeout: float | str, group: int | None = None) -> None: ...
    def feed(
        self, item: events.InputItem, *, now_ns: int | str
    ) -> list[events.Observation]:
        """Process the next input in arrival order and return its observations."""
    def poll(self, *, now_ns: int | str) -> list[events.Observation]:
        """Check for timecode timeout using the supplied time in nanoseconds."""
    def reset(self) -> None:
        """Discard accumulated state before processing a new stream."""
