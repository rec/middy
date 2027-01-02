"""Build immutable MIDI messages and timed sequences. Channel numbers run
from 1 through 16. An output can supply a missing channel. A message's
timestamp, port, stream and packet span describe its origin and do not
affect its wire encoding, equality or hashing. Transposition and builders
preserve that information. Assign a channel before encoding directly.
"""

from collections.abc import Iterable
from enum import Enum
from typing import Literal, Self, overload

from . import controls, events
from .notes import Note, NoteOverflow, _Keep

class ControllerFamily(Enum):
    """Choose the registered or assignable MIDI 2 controller namespace."""

    Registered = ...
    Assignable = ...

class TimedNote:
    """Play one note for a duration. Numeric durations and start offsets in
    Python are always seconds. Beat durations use the output tempo.
    Live input delivers separate attacks and releases.

    Equality and hashing use the note, velocity, channel, duration, start
    offset and pitch bends in order. Durations compare by magnitude and
    whether they use beats or seconds. Pitch bend amounts compare by their
    encoded values.

    >>> import middy as md

    >>> note = md.TimedNote(0.5, "Db4")
    >>> beat = md.TimedNote("1 beat", md.notes.Cs4)
    >>> assert note.note == beat.note

    Keyword arguments

        velocity
            Attack velocity from 0 to 127. Defaults to 90.
        channel
            MIDI channel from 1 to 16 when assigned.
        start
            Delay before the note sounds, in seconds or explicit beats.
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
    def replace(
        self,
        *,
        duration: int | float | str = ...,
        note: int | str | Note = ...,
        velocity: int = ...,
        channel: int | None = ...,
        start: int | float | str | None = ...,
    ) -> TimedNote:
        """Change the specified fields and keep the pitch bends."""
    @overload
    def transpose(
        self,
        semitones: int | str = 0,
        *,
        overflow: _Keep,
        min: int | str | Note = 0,
        max: int | str | Note = 127,
    ) -> TimedNote:
        """Shift the pitch, keeping the duration, start offset, velocity, channel
        and pitch bends. Return None by default if the new pitch is out of range.

        Keyword arguments

            semitones
                Signed pitch shift. Defaults to 0 so you can apply the range
                without shifting first.
            overflow
                Outside the range, 'drop' returns None (default), 'fail' raises
                NoteRangeError, 'clip' uses the nearest endpoint and 'fold'
                moves by octaves into range. Folding requires at least 12
                pitches. Accepts a NoteOverflow member or a string.
            min
                Lowest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 0.
            max
                Highest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 127. Must be at least
                min.
        """
    @overload
    def transpose(
        self,
        semitones: int | str = 0,
        *,
        overflow: NoteOverflow | str = "drop",
        min: int | str | Note = 0,
        max: int | str | Note = 127,
    ) -> TimedNote | None:
        """Shift the pitch, keeping the duration, start offset, velocity, channel
        and pitch bends. Return None by default if the new pitch is out of range.

        Keyword arguments

            semitones
                Signed pitch shift. Defaults to 0 so you can apply the range
                without shifting first.
            overflow
                Outside the range, 'drop' returns None (default), 'fail' raises
                NoteRangeError, 'clip' uses the nearest endpoint and 'fold'
                moves by octaves into range. Folding requires at least 12
                pitches. Accepts a NoteOverflow member or a string.
            min
                Lowest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 0.
            max
                Highest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 127. Must be at least
                min.
        """
    def bend(self, at: int | float | str, semitones: float) -> TimedNote:
        """Return a note with a pitch change in semitones at an offset from its
        attack.
        """
        ...

class Chord:
    """Play notes relative to a common start. Each note keeps its own offset
    and duration.

    Chords compare and hash by their ordered notes.

    >>> import middy as md

    >>> chord = md.Chord(
    ...     md.TimedNote(0.5, 'C4'),
    ...     md.TimedNote(0.5, 'E4'),
    ...     md.TimedNote(0.5, 'G4'),
    ... )
    >>> assert len(chord.notes) == 3
    """
    def __init__(self, *notes: TimedNote) -> None: ...
    @property
    def notes(self) -> tuple[TimedNote, ...]:
        """Notes sharing this chord's time origin."""
    def replace(self, *, notes: Iterable[TimedNote] = ...) -> Chord:
        """Return a chord with the specified notes in the order supplied."""
    @overload
    def transpose(
        self,
        semitones: int | str = 0,
        *,
        overflow: _Keep,
        min: int | str | Note = 0,
        max: int | str | Note = 127,
    ) -> Chord:
        """Shift each note independently, preserving order and duplicates.
        By default, omit out-of-range notes and return None if none remain.
        Playback ends when the last remaining note finishes. In fail mode,
        one out-of-range note rejects the whole chord.

        >>> import middy as md

        >>> chord = md.Chord(md.TimedNote(1, 115), md.TimedNote(2, 120))
        >>> high = chord.transpose('1 octave')
        >>> assert [n.note for n in high.notes] == [127]
        >>> folded = chord.transpose(12, overflow='fold')
        >>> assert [n.note for n in folded.notes] == [127, 120]
        >>> middle = chord.transpose(min='C4', max='B4', overflow='fold')
        >>> assert [n.note for n in middle.notes] == [67, 60]

        Keyword arguments

            semitones
                Signed pitch shift. Defaults to 0 so you can apply the range
                without shifting first.
            overflow
                Outside the range, 'drop' returns None (default), 'fail' raises
                NoteRangeError, 'clip' uses the nearest endpoint and 'fold'
                moves by octaves into range. Folding requires at least 12
                pitches. Accepts a NoteOverflow member or a string.
            min
                Lowest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 0.
            max
                Highest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 127. Must be at least
                min.
        """
    @overload
    def transpose(
        self,
        semitones: int | str = 0,
        *,
        overflow: NoteOverflow | str = "drop",
        min: int | str | Note = 0,
        max: int | str | Note = 127,
    ) -> Chord | None:
        """Shift each note independently, preserving order and duplicates.
        By default, omit out-of-range notes and return None if none remain.
        Playback ends when the last remaining note finishes. In fail mode,
        one out-of-range note rejects the whole chord.

        >>> import middy as md

        >>> chord = md.Chord(md.TimedNote(1, 115), md.TimedNote(2, 120))
        >>> high = chord.transpose('1 octave')
        >>> assert [n.note for n in high.notes] == [127]
        >>> folded = chord.transpose(12, overflow='fold')
        >>> assert [n.note for n in folded.notes] == [127, 120]
        >>> middle = chord.transpose(min='C4', max='B4', overflow='fold')
        >>> assert [n.note for n in middle.notes] == [67, 60]

        Keyword arguments

            semitones
                Signed pitch shift. Defaults to 0 so you can apply the range
                without shifting first.
            overflow
                Outside the range, 'drop' returns None (default), 'fail' raises
                NoteRangeError, 'clip' uses the nearest endpoint and 'fold'
                moves by octaves into range. Folding requires at least 12
                pitches. Accepts a NoteOverflow member or a string.
            min
                Lowest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 0.
            max
                Highest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 127. Must be at least
                min.
        """

class Rest:
    """Advance playback by a duration without sending a message.

    Rests compare and hash by duration. Beat and second durations are distinct.

    >>> import middy as md

    >>> with md.testing.Output(bpm=120) as output:
    ...     output.send(md.Rest('1 beat'))
    ...     assert output.clock.now_ns == 500_000_000
    """
    def __init__(self, duration: int | float | str) -> None: ...
    @property
    def duration(self) -> int | float | str:
        """Length in seconds or explicitly specified beats."""
    def replace(self, *, duration: int | float | str = ...) -> Rest:
        """Return a rest with the specified duration."""

class Message:
    """Common interface for MIDI messages. Construct a concrete message such as
    NoteOn. Messages compare by their musical content, ignoring provenance.

    In Python, call replace on a concrete message to copy it with changed fields.
    """
    @overload
    def transpose(
        self,
        semitones: int | str = 0,
        *,
        overflow: _Keep,
        min: int | str | Note = 0,
        max: int | str | Note = 127,
    ) -> Self:
        """Shift note addresses by semitones. Leave other messages unchanged.
        Return None for out-of-range notes by default.

        >>> import middy as md

        >>> low = md.NoteOn('C3', channel=2)
        >>> high = low.transpose('1 octave')
        >>> assert high.note == md.notes.C4 and high.channel == 2
        >>> assert md.NoteOn(127).transpose(2) is None
        >>> assert md.NoteOn(127).transpose(2, overflow='fold').note == 117

        Keyword arguments

            semitones
                Signed pitch shift. Defaults to 0 so you can apply the range
                without shifting first.
            overflow
                Outside the range, 'drop' returns None (default), 'fail' raises
                NoteRangeError, 'clip' uses the nearest endpoint and 'fold'
                moves by octaves into range. Folding requires at least 12
                pitches. Accepts a NoteOverflow member or a string.
            min
                Lowest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 0.
            max
                Highest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 127. Must be at least
                min.
        """
    @overload
    def transpose(
        self,
        semitones: int | str = 0,
        *,
        overflow: NoteOverflow | str = "drop",
        min: int | str | Note = 0,
        max: int | str | Note = 127,
    ) -> Self | None:
        """Shift note addresses by semitones. Leave other messages unchanged.
        Return None for out-of-range notes by default.

        >>> import middy as md

        >>> low = md.NoteOn('C3', channel=2)
        >>> high = low.transpose('1 octave')
        >>> assert high.note == md.notes.C4 and high.channel == 2
        >>> assert md.NoteOn(127).transpose(2) is None
        >>> assert md.NoteOn(127).transpose(2, overflow='fold').note == 117

        Keyword arguments

            semitones
                Signed pitch shift. Defaults to 0 so you can apply the range
                without shifting first.
            overflow
                Outside the range, 'drop' returns None (default), 'fail' raises
                NoteRangeError, 'clip' uses the nearest endpoint and 'fold'
                moves by octaves into range. Folding requires at least 12
                pitches. Accepts a NoteOverflow member or a string.
            min
                Lowest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 0.
            max
                Highest allowed pitch after transposition, inclusive. Use a MIDI
                number, note name or Note. Defaults to 127. Must be at least
                min.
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class NoteOn(Message):
    """Start a note with an attack velocity. MIDI 1 receivers interpret
    velocity zero as a release.

    Use a matching NoteOff to release the note. For a fixed duration,
    use TimedNote instead.

    >>> import middy as md

    >>> attack = md.NoteOn("Db4", velocity=80, channel=2)
    >>> release = md.NoteOff(attack.note, channel=attack.channel)
    >>> assert attack.note == md.notes.Cs4

    Keyword arguments

        velocity
            Attack velocity from 0 to 127 for MIDI 1 or 0 to 65535 for MIDI
            2. Defaults to 90 or its scaled equivalent.
        channel
            MIDI channel from 1 to 16 when assigned.
        version
            MIDI protocol version, either 1 or 2.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        attribute_type
            MIDI 2 note attribute code from 0 to 3. Zero means no attribute.
        attribute_data
            Sixteen-bit MIDI 2 value. Must be zero when attribute_type is
            zero.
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class SysEx(Message):
    """Seven-bit System Exclusive data without the F0 and F7 framing bytes.

    >>> import middy as md

    >>> request = md.SysEx(bytes.fromhex('7E 7F 06 01'))
    >>> assert md.midi1.encode(request).hex() == 'f07e7f0601f7'

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class NoteOff(Message):
    """Release a note on its original channel, optionally specifying release
    velocity.

    Keyword arguments

        velocity
            Release velocity from 0 to 127 for MIDI 1 or 0 to 65535 for MIDI
            2. Defaults to zero.
        channel
            MIDI channel from 1 to 16 when assigned.
        version
            MIDI protocol version, either 1 or 2.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        attribute_type
            MIDI 2 note attribute code from 0 to 3. Zero means no attribute.
        attribute_data
            Sixteen-bit MIDI 2 value. Must be zero when attribute_type is
            zero.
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class PolyPressure(Message):
    """Change aftertouch for one note on a channel.

    Keyword arguments

        pressure
            Aftertouch value in the message's native resolution.
        channel
            MIDI channel from 1 to 16 when assigned.
        version
            MIDI protocol version, either 1 or 2.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class ControlChange(Message):
    """Set a numbered controller on one channel.

    >>> import middy as md

    >>> sustain = md.ControlChange(64, 127, channel=1)
    >>> release = sustain.replace(value=0)
    >>> assert sustain.value == 127 and release.value == 0

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        version
            MIDI protocol version, either 1 or 2.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        resolution
            Value width in bits. Use 7 or 14 for MIDI 1 and 32 for MIDI 2.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class ProgramChange(Message):
    """Select a program, optionally specifying the bank.

    Programs run from 1 to 128. To select a bank, supply both bank
    bytes. Send this message before the first note that needs the new sound.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        version
            MIDI protocol version, either 1 or 2.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        bank_msb
            Most significant seven bits of the bank selection.
        bank_lsb
            Least significant seven bits of the bank selection.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class ChannelPressure(Message):
    """Set aftertouch for the whole channel.

    Keyword arguments

        pressure
            Aftertouch value in the message's native resolution.
        channel
            MIDI channel from 1 to 16 when assigned.
        version
            MIDI protocol version, either 1 or 2.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class PitchBend(Message):
    """Move pitch relative to the channel's current tuning. The receiver sets
    the bend range.

    Keyword arguments

        value
            Signed bend centered at zero. MIDI 1 spans −8192 to 8191. MIDI 2
            uses a signed 32-bit value.
        channel
            MIDI channel from 1 to 16 when assigned.
        version
            MIDI protocol version, either 1 or 2.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class QuarterFrame(Message):
    """Carry one of eight pieces of a MIDI Time Code position.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class SongPosition(Message):
    """Set the playback position in units of six MIDI clocks.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class SongSelect(Message):
    """Select a song by its seven-bit number.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class TuneRequest(Message):
    """Ask the receiving instrument to tune its oscillators.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class TimingClock(Message):
    """Advance the MIDI clock by one twenty-fourth of a quarter note.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Start(Message):
    """Start playback from the beginning.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Continue(Message):
    """Resume playback at the current song position.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Stop(Message):
    """Stop playback while retaining the current song position.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class ActiveSensing(Message):
    """Signal that the MIDI connection is still active.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class SystemReset(Message):
    """Ask the receiver to return to its initial state.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class ParameterSet(Message):
    """Select a registered or nonregistered parameter and set its value.

    Keyword arguments

        resolution
            Number of bits used to represent the value.
        channel
            MIDI channel from 1 to 16 when assigned.
        family
            Namespace in which to interpret the parameter or controller.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class ParameterStep(Message):
    """Select a parameter and request an increment or decrement.

    Keyword arguments

        direction
            Whether to increment or decrement the selected parameter.
        channel
            MIDI channel from 1 to 16 when assigned.
        family
            Namespace in which to interpret the parameter or controller.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class PerNoteController(Message):
    """Set a MIDI 2 controller for one note.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        channel
            MIDI channel from 1 to 16 when assigned.
        note
            Pitch addressed by the message, with middle C at MIDI number 60.
        controller
            MIDI controller number.
        value
            Numeric payload in the message's native resolution.
        family
            Namespace in which to interpret the parameter or controller.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class PerNoteManagement(Message):
    """Detach or reset MIDI 2 per-note controllers.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        channel
            MIDI channel from 1 to 16 when assigned.
        note
            Pitch addressed by the message, with middle C at MIDI number 60.
        flags
            Per-note controller reset and detach bits.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class ParameterController(Message):
    """Set a MIDI 2 registered or assignable controller to an absolute value.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        channel
            MIDI channel from 1 to 16 when assigned.
        bank
            Bank containing the addressed controller.
        index
            Controller index within its bank.
        value
            Numeric payload in the message's native resolution.
        family
            Namespace in which to interpret the parameter or controller.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class RelativeParameterController(Message):
    """Apply a signed change to a MIDI 2 controller.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        channel
            MIDI channel from 1 to 16 when assigned.
        bank
            Bank containing the addressed controller.
        index
            Controller index within its bank.
        value
            Numeric payload in the message's native resolution.
        family
            Namespace in which to interpret the parameter or controller.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class PerNotePitchBend(Message):
    """Bend one MIDI 2 note independently of other notes on its channel.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        channel
            MIDI channel from 1 to 16 when assigned.
        note
            Pitch addressed by the message, with middle C at MIDI number 60.
        value
            Numeric payload in the message's native resolution.
    """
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
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """
