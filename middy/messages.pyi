"""Build immutable MIDI messages and timed sequences. Channel numbers run
from 1 through 16. An output can supply a missing channel. A message's
timestamp, port, stream and packet span describe its origin and do not
affect its wire encoding, equality or hashing. Transposition and builders
preserve that information. Assign a channel before encoding directly.
"""

from enum import Enum
from typing import Literal, Self

from . import controls, events
from .notes import Note

class ControllerFamily(Enum):
    """Choose the registered or assignable MIDI 2 controller namespace."""

    Registered = ...
    Assignable = ...

class NoteOnOff:
    """Play one note for a duration. Numeric durations and start offsets in
    Python are always seconds. Beat durations use the output tempo.
    Live input delivers separate attacks and releases.

    >>> import middy as md

    >>> note = md.NoteOnOff(0.5, "Db4")
    >>> beat = md.NoteOnOff("1 beat", md.notes.Cs4)
    >>> assert note.note == beat.note
    """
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
    def duration(self) -> int | float | str:
        """Length in seconds or explicitly specified beats."""
    @property
    def start(self) -> int | float | str:
        """Delay from the sequence or chord origin to the attack."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def velocity(self) -> int:
        """Attack or release velocity in the message's native resolution."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    def bend(self, at: int | float | str, semitones: float) -> NoteOnOff:
        """Return a note with a pitch change in semitones at an offset from its
        attack.
        """
        ...

class Chord:
    """Play notes relative to a common start. Each note keeps its own offset
    and duration.
    """
    def __init__(self, *notes: NoteOnOff) -> None: ...
    @property
    def notes(self) -> tuple[NoteOnOff, ...]:
        """Notes sharing this chord's time origin."""

class Rest:
    """Advance playback by a duration without sending a message."""
    def __init__(self, duration: int | float | str) -> None: ...
    @property
    def duration(self) -> int | float | str:
        """Length in seconds or explicitly specified beats."""

class Message:
    """Common interface for MIDI messages. Construct a concrete message such as
    NoteOn. Messages compare by their musical content, ignoring provenance.

    In Python, call replace on a concrete message to copy it with changed fields.
    """
    def transpose(self, semitones: int | str) -> Self:
        """Shift note addresses by semitones. Reject pitches outside MIDI numbers
        0 through 127. Leave other messages unchanged.
        """
        ...
    @property
    def timestamp(self) -> events.Timestamp | None:
        """Time of the event on its source clock, when known."""
    @property
    def port(self) -> events.PortInfo | None:
        """Description of the port that supplied this message, if known."""
    @property
    def stream(self) -> str | None:
        """Identifier linking observations from the same source."""
    @property
    def span(self) -> events.SourceSpan | None:
        """First and last packets contributing to the message."""
    def replace(
        self,
        *,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> Self:
        """Return a validated copy with the specified fields changed."""

class NoteOn(Message):
    """Start a note with an attack velocity. MIDI 1 receivers interpret
    velocity zero as a release.
    """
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
    def transpose(self, semitones: int | str) -> NoteOn:
        """Shift note addresses by semitones. Reject pitches outside MIDI numbers
        0 through 127. Leave other messages unchanged.
        """
    @property
    def version(self) -> Literal[1, 2]:
        """MIDI protocol version, either 1 or 2."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def attribute_type(self) -> int | None:
        """MIDI 2 code specifying how to interpret the note attribute."""
    @property
    def attribute_data(self) -> int | None:
        """Sixteen bits of MIDI 2 note attribute data."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def velocity(self) -> int:
        """Attack or release velocity in the message's native resolution."""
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
    ) -> NoteOn:
        """Return a validated copy with the specified fields changed."""

class SysEx(Message):
    """Seven-bit System Exclusive data without the F0 and F7 framing bytes."""
    def __init__(
        self, data: bytes | bytearray | memoryview, *, group: int | None = None
    ) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    def replace(
        self,
        data: bytes | bytearray | memoryview = ...,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> SysEx:
        """Return a validated copy with the specified fields changed."""

class NoteOff(Message):
    """Release a note on its original channel, optionally specifying release
    velocity.
    """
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
    def transpose(self, semitones: int | str) -> NoteOff:
        """Shift note addresses by semitones. Reject pitches outside MIDI numbers
        0 through 127. Leave other messages unchanged.
        """
    @property
    def version(self) -> Literal[1, 2]:
        """MIDI protocol version, either 1 or 2."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def attribute_type(self) -> int | None:
        """MIDI 2 code specifying how to interpret the note attribute."""
    @property
    def attribute_data(self) -> int | None:
        """Sixteen bits of MIDI 2 note attribute data."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def velocity(self) -> int:
        """Attack or release velocity in the message's native resolution."""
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
    ) -> NoteOff:
        """Return a validated copy with the specified fields changed."""

class PolyPressure(Message):
    """Change aftertouch for one note on a channel."""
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
    def version(self) -> Literal[1, 2]:
        """MIDI protocol version, either 1 or 2."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def pressure(self) -> int:
        """Aftertouch value in the message's native resolution."""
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
    ) -> PolyPressure:
        """Return a validated copy with the specified fields changed."""

class ControlChange(Message):
    """Set a numbered controller on one channel."""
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
    def version(self) -> Literal[1, 2]:
        """MIDI protocol version, either 1 or 2."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def controller(self) -> int:
        """MIDI controller number."""
    @property
    def value(self) -> int:
        """Numeric payload in the message's native resolution."""
    @property
    def resolution(self) -> Literal[7, 14, 32]:
        """Number of bits used to represent the value."""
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
    ) -> ControlChange:
        """Return a validated copy with the specified fields changed."""

class ProgramChange(Message):
    """Select a program, optionally specifying the bank."""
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
    def version(self) -> Literal[1, 2]:
        """MIDI protocol version, either 1 or 2."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def bank_msb(self) -> int | None:
        """Most significant seven bits of the bank selection."""
    @property
    def bank_lsb(self) -> int | None:
        """Least significant seven bits of the bank selection."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def program(self) -> int:
        """Program number from 1 to 128. Encoding subtracts one to produce the
        wire value from 0 to 127.
        """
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
    ) -> ProgramChange:
        """Return a validated copy with the specified fields changed."""

class ChannelPressure(Message):
    """Set aftertouch for the whole channel."""
    def __init__(
        self,
        pressure: int | None = None,
        channel: int | None = None,
        *,
        version: Literal[1, 2] = 1,
        group: int | None = None,
    ) -> None: ...
    @property
    def version(self) -> Literal[1, 2]:
        """MIDI protocol version, either 1 or 2."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def pressure(self) -> int:
        """Aftertouch value in the message's native resolution."""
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
    ) -> ChannelPressure:
        """Return a validated copy with the specified fields changed."""

class PitchBend(Message):
    """Move pitch relative to the channel's current tuning. The receiver sets
    the bend range.
    """
    def __init__(
        self,
        value: int | None = None,
        channel: int | None = None,
        *,
        version: Literal[1, 2] = 1,
        group: int | None = None,
    ) -> None: ...
    @property
    def version(self) -> Literal[1, 2]:
        """MIDI protocol version, either 1 or 2."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def value(self) -> int:
        """Numeric payload in the message's native resolution."""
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
    ) -> PitchBend:
        """Return a validated copy with the specified fields changed."""

class QuarterFrame(Message):
    """Carry one of eight pieces of a MIDI Time Code position."""
    def __init__(
        self, message_type: int, value: int, *, group: int | None = None
    ) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def message_type(self) -> int:
        """Quarter-frame piece number from 0 to 7."""
    @property
    def value(self) -> int:
        """Numeric payload in the message's native resolution."""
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
    ) -> QuarterFrame:
        """Return a validated copy with the specified fields changed."""

class SongPosition(Message):
    """Set the playback position in units of six MIDI clocks."""
    def __init__(self, position: int, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def position(self) -> int:
        """Number of six-clock units since the start of the song."""
    def replace(
        self,
        position: int = ...,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> SongPosition:
        """Return a validated copy with the specified fields changed."""

class SongSelect(Message):
    """Select a song by its seven-bit number."""
    def __init__(self, song: int, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def song(self) -> int:
        """Song number from 0 to 127."""
    def replace(
        self,
        song: int = ...,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> SongSelect:
        """Return a validated copy with the specified fields changed."""

class TuneRequest(Message):
    """Ask the receiving instrument to tune its oscillators."""
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> TuneRequest:
        """Return a validated copy with the specified fields changed."""

class TimingClock(Message):
    """Advance the MIDI clock by one twenty-fourth of a quarter note."""
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> TimingClock:
        """Return a validated copy with the specified fields changed."""

class Start(Message):
    """Start playback from the beginning."""
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> Start:
        """Return a validated copy with the specified fields changed."""

class Continue(Message):
    """Resume playback at the current song position."""
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> Continue:
        """Return a validated copy with the specified fields changed."""

class Stop(Message):
    """Stop playback while retaining the current song position."""
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> Stop:
        """Return a validated copy with the specified fields changed."""

class ActiveSensing(Message):
    """Signal that the MIDI connection is still active."""
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ActiveSensing:
        """Return a validated copy with the specified fields changed."""

class SystemReset(Message):
    """Ask the receiver to return to its initial state."""
    def __init__(self, *, group: int | None = None) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    def replace(
        self,
        *,
        group: int | None = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> SystemReset:
        """Return a validated copy with the specified fields changed."""

class ParameterSet(Message):
    """Select a registered or nonregistered parameter and set its value."""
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
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def parameter(self) -> int:
        """Parameter number within the selected family."""
    @property
    def value(self) -> int:
        """Numeric payload in the message's native resolution."""
    @property
    def resolution(self) -> int:
        """Number of bits used to represent the value."""
    @property
    def family(self) -> controls.ParameterFamily:
        """Namespace in which to interpret the parameter or controller."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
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
    ) -> ParameterSet:
        """Return a validated copy with the specified fields changed."""

class ParameterStep(Message):
    """Select a parameter and request an increment or decrement."""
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
    def parameter(self) -> int:
        """Parameter number within the selected family."""
    @property
    def direction(self) -> controls.StepDirection:
        """Whether to increment or decrement the selected parameter."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def family(self) -> controls.ParameterFamily:
        """Namespace in which to interpret the parameter or controller."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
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
    ) -> ParameterStep:
        """Return a validated copy with the specified fields changed."""

class PerNoteController(Message):
    """Set a MIDI 2 controller for one note."""
    @property
    def version(self) -> Literal[2]:
        """MIDI protocol version, either 1 or 2."""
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
    def group(self) -> int:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def controller(self) -> int:
        """MIDI controller number."""
    @property
    def value(self) -> int:
        """Numeric payload in the message's native resolution."""
    @property
    def family(self) -> ControllerFamily:
        """Namespace in which to interpret the parameter or controller."""
    def replace(self, **changes: object) -> PerNoteController:
        """Return a validated copy with the specified fields changed."""

class PerNoteManagement(Message):
    """Detach or reset MIDI 2 per-note controllers."""
    @property
    def version(self) -> Literal[2]:
        """MIDI protocol version, either 1 or 2."""
    def __init__(
        self, *, group: int, channel: int, note: int | str | Note, flags: int
    ) -> None: ...
    @property
    def group(self) -> int:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def flags(self) -> int:
        """Per-note controller reset and detach bits."""
    def replace(self, **changes: object) -> PerNoteManagement:
        """Return a validated copy with the specified fields changed."""

class ParameterController(Message):
    """Set a MIDI 2 registered or assignable controller to an absolute value."""
    @property
    def version(self) -> Literal[2]:
        """MIDI protocol version, either 1 or 2."""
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
    def group(self) -> int:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def bank(self) -> int:
        """Bank containing the addressed controller."""
    @property
    def index(self) -> int:
        """Controller index within its bank."""
    @property
    def value(self) -> int:
        """Numeric payload in the message's native resolution."""
    @property
    def family(self) -> ControllerFamily:
        """Namespace in which to interpret the parameter or controller."""
    def replace(self, **changes: object) -> ParameterController:
        """Return a validated copy with the specified fields changed."""

class RelativeParameterController(Message):
    """Apply a signed change to a MIDI 2 controller."""
    @property
    def version(self) -> Literal[2]:
        """MIDI protocol version, either 1 or 2."""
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
    def group(self) -> int:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def bank(self) -> int:
        """Bank containing the addressed controller."""
    @property
    def index(self) -> int:
        """Controller index within its bank."""
    @property
    def value(self) -> int:
        """Numeric payload in the message's native resolution."""
    @property
    def family(self) -> ControllerFamily:
        """Namespace in which to interpret the parameter or controller."""
    def replace(self, **changes: object) -> RelativeParameterController:
        """Return a validated copy with the specified fields changed."""

class PerNotePitchBend(Message):
    """Bend one MIDI 2 note independently of other notes on its channel."""
    @property
    def version(self) -> Literal[2]:
        """MIDI protocol version, either 1 or 2."""
    def __init__(
        self, *, group: int, channel: int, note: int | str | Note, value: int
    ) -> None: ...
    @property
    def group(self) -> int:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def value(self) -> int:
        """Numeric payload in the message's native resolution."""
    def replace(self, **changes: object) -> PerNotePitchBend:
        """Return a validated copy with the specified fields changed."""
