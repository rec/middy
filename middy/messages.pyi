"""Immutable values backed by the shared Rust MIDI toolkit."""

from enum import Enum
from typing import Literal, Self

from . import controls, events
from .notes import Note

class ControllerFamily(Enum):
    Registered = ...
    Assignable = ...

class NoteOnOff:
    """An attack and release separated by a duration, resolved during playback."""
    def __init__(
        self,
        duration: int | float | str,
        note: int | str | Note,
        velocity: int = 90,
        channel: int | None = None,
        *,
        start: int | float | str | None = None,
    ) -> None: ...
    @property
    def duration(self) -> int | float | str: ...
    @property
    def start(self) -> int | float | str: ...
    @property
    def note(self) -> Note: ...
    @property
    def velocity(self) -> int: ...
    @property
    def channel(self) -> int | None: ...
    def bend(self, at: int | float | str, semitones: float) -> NoteOnOff:
        """Return a note with a pitch change relative to its attack."""
        ...

class Chord:
    """Notes whose start offsets share a common origin."""
    def __init__(self, *notes: NoteOnOff) -> None: ...
    @property
    def notes(self) -> tuple[NoteOnOff, ...]: ...

class Rest:
    """Advance playback by a duration without sending a message."""
    def __init__(self, duration: int | float | str) -> None: ...
    @property
    def duration(self) -> int | float | str: ...

class Message:
    """Abstract native base. Direct construction is rejected."""
    def transpose(self, semitones: int | str) -> Self:
        """Shift note addresses and return other messages unchanged.

        Raise ValueError if the resulting note is outside 0 through 127.
        """
        ...
    @property
    def timestamp(self) -> events.Timestamp | None: ...
    @property
    def port(self) -> events.PortInfo | None: ...
    @property
    def stream(self) -> str | None: ...
    @property
    def span(self) -> events.SourceSpan | None: ...
    def replace(
        self,
        *,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> Self: ...

class NoteOn(Message):
    def __init__(
        self,
        note: int | str | Note,
        velocity: int | None = None,
        channel: int | None = None,
        *,
        version: Literal[1, 2] = 1,
        group: int | None = None,
        attribute_type: int | None = None,
        attribute_data: int | None = None,
    ) -> None: ...
    def transpose(self, semitones: int | str) -> NoteOn: ...
    @property
    def version(self) -> Literal[1, 2]: ...
    @property
    def group(self) -> int | None: ...
    @property
    def attribute_type(self) -> int | None: ...
    @property
    def attribute_data(self) -> int | None: ...
    @property
    def channel(self) -> int | None: ...
    @property
    def note(self) -> Note: ...
    @property
    def velocity(self) -> int: ...
    def replace(
        self,
        *,
        channel: int | None = ...,
        note: int | str | Note = ...,
        velocity: int = ...,
        version: Literal[1, 2] = ...,
        group: int | None = ...,
        attribute_type: int | None = ...,
        attribute_data: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> NoteOn: ...

class SysEx(Message):
    def __init__(
        self, data: bytes | bytearray | memoryview, *, group: int | None = None
    ) -> None: ...
    @property
    def group(self) -> int | None: ...
    @property
    def data(self) -> bytes: ...
    def replace(
        self,
        data: bytes | bytearray | memoryview = ...,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> SysEx: ...

class NoteOff(Message):
    def __init__(
        self,
        note: int | str | Note,
        velocity: int | None = None,
        channel: int | None = None,
        *,
        version: Literal[1, 2] = 1,
        group: int | None = None,
        attribute_type: int | None = None,
        attribute_data: int | None = None,
    ) -> None: ...
    def transpose(self, semitones: int | str) -> NoteOff: ...
    @property
    def version(self) -> Literal[1, 2]: ...
    @property
    def group(self) -> int | None: ...
    @property
    def attribute_type(self) -> int | None: ...
    @property
    def attribute_data(self) -> int | None: ...
    @property
    def channel(self) -> int | None: ...
    @property
    def note(self) -> Note: ...
    @property
    def velocity(self) -> int: ...
    def replace(
        self,
        *,
        channel: int | None = ...,
        note: int | str | Note = ...,
        velocity: int = ...,
        version: Literal[1, 2] = ...,
        group: int | None = ...,
        attribute_type: int | None = ...,
        attribute_data: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> NoteOff: ...

class PolyPressure(Message):
    def __init__(
        self,
        note: int | str | Note,
        pressure: int | None = None,
        channel: int | None = None,
        *,
        version: Literal[1, 2] = 1,
        group: int | None = None,
    ) -> None: ...
    @property
    def version(self) -> Literal[1, 2]: ...
    @property
    def group(self) -> int | None: ...
    @property
    def channel(self) -> int | None: ...
    @property
    def note(self) -> Note: ...
    @property
    def pressure(self) -> int: ...
    def replace(
        self,
        *,
        channel: int | None = ...,
        note: int | str | Note = ...,
        pressure: int = ...,
        version: Literal[1, 2] = ...,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> PolyPressure: ...

class ControlChange(Message):
    def __init__(
        self,
        controller: int,
        value: int,
        channel: int | None = None,
        *,
        version: Literal[1, 2] = 1,
        group: int | None = None,
        resolution: Literal[7, 14, 32] | None = None,
    ) -> None: ...
    @property
    def version(self) -> Literal[1, 2]: ...
    @property
    def group(self) -> int | None: ...
    @property
    def channel(self) -> int | None: ...
    @property
    def controller(self) -> int: ...
    @property
    def value(self) -> int: ...
    @property
    def resolution(self) -> Literal[7, 14, 32]: ...
    def replace(
        self,
        *,
        channel: int | None = ...,
        controller: int = ...,
        value: int = ...,
        version: Literal[1, 2] = ...,
        group: int | None = ...,
        resolution: Literal[7, 14, 32] = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ControlChange: ...

class ProgramChange(Message):
    def __init__(
        self,
        program: int,
        channel: int | None = None,
        *,
        version: Literal[1, 2] = 1,
        group: int | None = None,
        bank_msb: int | None = None,
        bank_lsb: int | None = None,
    ) -> None: ...
    @property
    def version(self) -> Literal[1, 2]: ...
    @property
    def group(self) -> int | None: ...
    @property
    def bank_msb(self) -> int | None: ...
    @property
    def bank_lsb(self) -> int | None: ...
    @property
    def channel(self) -> int | None: ...
    @property
    def program(self) -> int: ...
    def replace(
        self,
        *,
        channel: int | None = ...,
        program: int = ...,
        version: Literal[1, 2] = ...,
        group: int | None = ...,
        bank_msb: int | None = ...,
        bank_lsb: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ProgramChange: ...

class ChannelPressure(Message):
    def __init__(
        self,
        pressure: int | None = None,
        channel: int | None = None,
        *,
        version: Literal[1, 2] = 1,
        group: int | None = None,
    ) -> None: ...
    @property
    def version(self) -> Literal[1, 2]: ...
    @property
    def group(self) -> int | None: ...
    @property
    def channel(self) -> int | None: ...
    @property
    def pressure(self) -> int: ...
    def replace(
        self,
        *,
        channel: int | None = ...,
        pressure: int = ...,
        version: Literal[1, 2] = ...,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ChannelPressure: ...

class PitchBend(Message):
    def __init__(
        self,
        value: int | None = None,
        channel: int | None = None,
        *,
        version: Literal[1, 2] = 1,
        group: int | None = None,
    ) -> None: ...
    @property
    def version(self) -> Literal[1, 2]: ...
    @property
    def group(self) -> int | None: ...
    @property
    def channel(self) -> int | None: ...
    @property
    def value(self) -> int: ...
    def replace(
        self,
        *,
        channel: int | None = ...,
        value: int = ...,
        version: Literal[1, 2] = ...,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> PitchBend: ...

class QuarterFrame(Message):
    def __init__(
        self, message_type: int, value: int, *, group: int | None = None
    ) -> None: ...
    @property
    def group(self) -> int | None: ...
    @property
    def message_type(self) -> int: ...
    @property
    def value(self) -> int: ...
    def replace(
        self,
        message_type: int = ...,
        value: int = ...,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> QuarterFrame: ...

class SongPosition(Message):
    def __init__(self, position: int, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None: ...
    @property
    def position(self) -> int: ...
    def replace(
        self,
        position: int = ...,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> SongPosition: ...

class SongSelect(Message):
    def __init__(self, song: int, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None: ...
    @property
    def song(self) -> int: ...
    def replace(
        self,
        song: int = ...,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> SongSelect: ...

class TuneRequest(Message):
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None: ...
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> TuneRequest: ...

class TimingClock(Message):
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None: ...
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> TimingClock: ...

class Start(Message):
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None: ...
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> Start: ...

class Continue(Message):
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None: ...
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> Continue: ...

class Stop(Message):
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None: ...
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> Stop: ...

class ActiveSensing(Message):
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None: ...
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ActiveSensing: ...

class SystemReset(Message):
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None: ...
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> SystemReset: ...

class ParameterSet(Message):
    def __init__(
        self,
        parameter: int,
        value: int,
        resolution: int = 14,
        channel: int | None = None,
        *,
        family: controls.ParameterFamily = controls.ParameterFamily.Rpn,
        group: int | None = None,
    ) -> None: ...
    @property
    def channel(self) -> int | None: ...
    @property
    def parameter(self) -> int: ...
    @property
    def value(self) -> int: ...
    @property
    def resolution(self) -> int: ...
    @property
    def family(self) -> controls.ParameterFamily: ...
    @property
    def group(self) -> int | None: ...
    def replace(
        self,
        *,
        channel: int | None = ...,
        parameter: int = ...,
        value: int = ...,
        resolution: int = ...,
        family: controls.ParameterFamily = ...,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ParameterSet: ...

class ParameterStep(Message):
    def __init__(
        self,
        parameter: int,
        direction: controls.StepDirection = controls.StepDirection.Increment,
        channel: int | None = None,
        *,
        family: controls.ParameterFamily = controls.ParameterFamily.Rpn,
        group: int | None = None,
    ) -> None: ...
    @property
    def parameter(self) -> int: ...
    @property
    def direction(self) -> controls.StepDirection: ...
    @property
    def channel(self) -> int | None: ...
    @property
    def family(self) -> controls.ParameterFamily: ...
    @property
    def group(self) -> int | None: ...
    def replace(
        self,
        *,
        parameter: int = ...,
        direction: controls.StepDirection = ...,
        channel: int | None = ...,
        family: controls.ParameterFamily = ...,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ParameterStep: ...

class PerNoteController(Message):
    @property
    def version(self) -> Literal[2]: ...
    def __init__(
        self,
        *,
        group: int,
        channel: int,
        note: int | str | Note,
        controller: int,
        value: int,
        family: ControllerFamily = ControllerFamily.Registered,
    ) -> None: ...
    @property
    def group(self) -> int: ...
    @property
    def channel(self) -> int: ...
    @property
    def note(self) -> Note: ...
    @property
    def controller(self) -> int: ...
    @property
    def value(self) -> int: ...
    @property
    def family(self) -> ControllerFamily: ...
    def replace(self, **changes: object) -> PerNoteController: ...

class PerNoteManagement(Message):
    @property
    def version(self) -> Literal[2]: ...
    def __init__(
        self, *, group: int, channel: int, note: int | str | Note, flags: int
    ) -> None: ...
    @property
    def group(self) -> int: ...
    @property
    def channel(self) -> int: ...
    @property
    def note(self) -> Note: ...
    @property
    def flags(self) -> int: ...
    def replace(self, **changes: object) -> PerNoteManagement: ...

class ParameterController(Message):
    @property
    def version(self) -> Literal[2]: ...
    def __init__(
        self,
        *,
        group: int,
        channel: int,
        bank: int,
        index: int,
        value: int,
        family: ControllerFamily = ControllerFamily.Registered,
    ) -> None: ...
    @property
    def group(self) -> int: ...
    @property
    def channel(self) -> int: ...
    @property
    def bank(self) -> int: ...
    @property
    def index(self) -> int: ...
    @property
    def value(self) -> int: ...
    @property
    def family(self) -> ControllerFamily: ...
    def replace(self, **changes: object) -> ParameterController: ...

class RelativeParameterController(Message):
    @property
    def version(self) -> Literal[2]: ...
    def __init__(
        self,
        *,
        group: int,
        channel: int,
        bank: int,
        index: int,
        value: int,
        family: ControllerFamily = ControllerFamily.Registered,
    ) -> None: ...
    @property
    def group(self) -> int: ...
    @property
    def channel(self) -> int: ...
    @property
    def bank(self) -> int: ...
    @property
    def index(self) -> int: ...
    @property
    def value(self) -> int: ...
    @property
    def family(self) -> ControllerFamily: ...
    def replace(self, **changes: object) -> RelativeParameterController: ...

class PerNotePitchBend(Message):
    @property
    def version(self) -> Literal[2]: ...
    def __init__(
        self, *, group: int, channel: int, note: int | str | Note, value: int
    ) -> None: ...
    @property
    def group(self) -> int: ...
    @property
    def channel(self) -> int: ...
    @property
    def note(self) -> Note: ...
    @property
    def value(self) -> int: ...
    def replace(self, **changes: object) -> PerNotePitchBend: ...
