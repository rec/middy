"""Use `Note` to name a MIDI pitch and `NoteNamer` to choose how to display it.
Use `Tracker` to count note attacks and releases and follow the pedals on
each channel.

The constants `C4` and `c4` both mean middle C. Use `s` for a sharp,
`b` for a flat and an underscore for a negative octave. For example,
`Cs4` and `Db4` both have MIDI number 61, and `C_1` has number 0.
Constants cover naturals, single and double accidentals.
"""

from collections.abc import Iterator
from enum import StrEnum
from typing import Final, Literal, overload

from pydantic import BaseModel

from . import events

__all__ = [
    "ChannelState",
    "Note",
    "NoteNamer",
    "NoteState",
    "NoteOverflow",
    "Report",
    "Tracker",
    "namer",
]

def _constant_names() -> Iterator[tuple[str, Note]]: ...

class NoteOverflow(StrEnum):
    """Choose how transpose handles pitches outside the selected range.
    Drop returns None (the default). Fail reports NoteRangeError. Clip uses
    the nearest endpoint. Fold shifts by octaves until the note is in range
    and requires at least 12 consecutive pitches. The default range is 0
    through 127, including both endpoints.

    Pass overflow='fold' or overflow=md.NoteOverflow.FOLD to transpose.

    >>> import middy as md

    >>> note = md.Note("E6")
    >>> assert note.transpose(min="C4", max="B4", overflow="fold") == md.notes.E4
    """

    DROP = "drop"
    FAIL = "fail"
    FOLD = "fold"
    CLIP = "clip"

type _Keep = Literal[
    "fail", "fold", "clip", NoteOverflow.FAIL, NoteOverflow.FOLD, NoteOverflow.CLIP
]

class Note:
    """An immutable MIDI pitch with a written spelling.

    Notes compare, sort and hash by MIDI number. D♭4 and C♯4 are equal.
    Compare their names when the spelling matters. MIDI carries only the
    number, so a received note uses the default spelling.

    Create a note from a MIDI number, a name or another note.

    Numbers run from 0 to 127. Names use the default convention, with
    middle C at C4. Use a `NoteNamer` to read a different octave convention.

    >>> import middy as md

    >>> note = md.Note("Db4")
    >>> assert note == md.notes.Cs4 == 61
    >>> assert note.name == "Db4"
    >>> assert str(note) == "C♯4"
    >>> assert note + 12 == md.notes.Db5
    >>> assert note - md.notes.C4 == 1
    """
    def __new__(cls, value: int | str | Note) -> Note:
        """Create a note from a MIDI number, a name or another note.

        Numbers run from 0 to 127. Names use the default convention, with
        middle C at C4. Use a `NoteNamer` to read a different octave convention.
        """
    @property
    def number(self) -> int:
        """The MIDI number from 0 to 127. Middle C is always 60."""
    @property
    def name(self) -> str:
        """The written name, including the octave. For example, a note entered
        as `Db4` keeps that spelling even though it displays as C♯4 by default.
        """
    @property
    def letter(self) -> str:
        """The written letter from A to G, in uppercase."""
    @property
    def accidental(self) -> int:
        """The signed number of semitones from the natural letter.
        A double flat gives −2 and a natural gives 0.
        """
    @property
    def octave(self) -> int:
        """The written octave. B♯3 has octave 3 even though it sounds like C4."""
    @property
    def middle_c(self) -> int:
        """The octave number assigned to middle C when interpreting this spelling."""
    @property
    def pitch_class(self) -> int:
        """The MIDI number modulo 12. C is 0, C♯ and D♭ are 1, and B is 11."""
    def __int__(self) -> int: ...
    def __index__(self) -> int: ...
    def __lt__(self, other: Note | int) -> bool: ...
    def __le__(self, other: Note | int) -> bool: ...
    def __gt__(self, other: Note | int) -> bool: ...
    def __ge__(self, other: Note | int) -> bool: ...
    def __add__(self, other: int) -> Note: ...
    def __radd__(self, other: int) -> Note: ...
    @overload
    def __sub__(self, other: int) -> Note: ...
    @overload
    def __sub__(self, other: Note) -> int: ...
    @overload
    def transpose(
        self,
        semitones: int | str = 0,
        *,
        overflow: _Keep,
        min: int | str | Note = 0,
        max: int | str | Note = 127,
    ) -> Note:
        """Shift the pitch by a signed number of semitones. A positive value raises
        the pitch. Return None for out-of-range notes by default.

        A shift of zero still applies the bounds and keeps the spelling of notes
        already in range. Other shifts use Unicode sharps and keep the original
        octave convention.

        Pass an integer semitone count or a unit expression such as `'1 octave'`.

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
    ) -> Note | None:
        """Shift the pitch by a signed number of semitones. A positive value raises
        the pitch. Return None for out-of-range notes by default.

        A shift of zero still applies the bounds and keeps the spelling of notes
        already in range. Other shifts use Unicode sharps and keep the original
        octave convention.

        Pass an integer semitone count or a unit expression such as `'1 octave'`.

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
    def as_sharp(self) -> Note:
        """Spell black keys with sharps and white keys with natural letters.
        Keep the octave convention and the choice of ASCII or Unicode.
        """
    def as_flat(self) -> Note:
        """Spell black keys with flats and white keys with natural letters.
        Keep the octave convention and the choice of ASCII or Unicode.
        """
    def ascii(self) -> Note:
        """Use `#` and `b` for accidentals, keeping the letter and octave.
        For example, F𝄪4 becomes F##4.
        """
    def unicode(self) -> Note:
        """Use ♯, ♭, 𝄪 and 𝄫 for accidentals, keeping the letter and octave."""
    def spell(self, letter: str) -> Note:
        """Keep the pitch and use the requested letter from A to G.
        Choose the octave that requires the fewest accidentals.
        For example, spelling G4 with the letter F gives F𝄪4.
        """

class NoteNamer(BaseModel, frozen=True):
    """Read and display note names using one octave convention.

    The default namer uses Unicode sharps and calls middle C C4.
    Choose flats or ASCII to match a score or display. Only the middle C
    setting affects parsing.

    Choose the octave of middle C (3, 4 or 5), whether to use flats
    and whether to use Unicode accidentals.

    >>> import middy as md

    >>> keyboard = md.NoteNamer(middle_c=3, flats=True, unicode=False)
    >>> note = keyboard.parse("C#3")
    >>> assert note.number == 61
    >>> assert keyboard(note) == "Db3"
    >>> assert md.notes.namer(note) == "C♯4"

    Keyword arguments

        middle_c
            The octave number for MIDI note 60. The default is 4.
        flats
            Use flats for black keys when enabled. The default is sharps.
        unicode
            Use Unicode accidentals when enabled, or ASCII `#` and `b`
            otherwise. The default is Unicode.
    """

    middle_c: int = 4
    flats: bool = False
    unicode: bool = True
    def __init__(
        self, *, middle_c: int = 4, flats: bool = False, unicode: bool = True
    ) -> None:
        """Choose the octave of middle C (3, 4 or 5), whether to use flats
        and whether to use Unicode accidentals.
        """
    def __call__(self, note: Note) -> str:
        """Format the MIDI number using these preferences. The written name
        on the note stays unchanged.
        """
    def parse(self, name: str) -> Note:
        """Read a letter, optional accidentals and an octave. The letter can be
        upper or lower case. Use `#`, `s` or ♯ for sharps and `b` or ♭ for flats.
        Repeated accidentals and the double signs 𝄪 and 𝄫 are accepted.
        Mixing sharps and flats in one name is an error.

        The written name keeps the accidentals, with `s` converted to ♯ and
        an underscore before the octave converted to a minus sign. The final
        pitch must be in the MIDI range from 0 to 127.
        """

namer: Final[NoteNamer]

class Tracker:
    """Count attacks and matched releases and follow the pedals in an input stream.

    Feed items one at a time in arrival order. Counts are separate for each
    source, group, channel and MIDI version. It observes messages and cannot
    tell how many voices a synthesizer is sounding.

    Start with empty counts. The positive detail limit bounds the number
    of sources and the number of channel records separately. The default
    is 128. New entries never displace existing ones.

    >>> import middy as md

    >>> tracker = md.notes.Tracker()
    >>> tracker.feed(md.NoteOn('C4', channel=1).replace(stream='keys'))
    >>> assert tracker.snapshot().channels[0].notes[0].note == md.notes.C4

    Keyword arguments

        detail_limit
            Maximum number of detailed entries to retain.
    """
    def __init__(self, *, detail_limit: int = 128) -> None:
        """Start with empty counts. The positive detail limit bounds the number
        of sources and the number of channel records separately. The default
        is 128. New entries never displace existing ones.
        """
    def feed(self, item: events.InputItem) -> None:
        """Observe one input item. A message must identify its stream.
        A diagnostic or a change of clock clears the affected source's history.
        A system reset clears history for its source and group, including
        later observations on that group.

        A MIDI 1 Note On with zero velocity counts as a release. In MIDI 2 it
        counts as an attack.
        """
    def invalidate(self, source: str) -> None:
        """Discard the history for one source after a gap. Mark its counts
        uncertain without generating releases or sending MIDI.
        """
    def channel_states(
        self, source: str, *, channel: int, group: int | None = None
    ) -> list[ChannelState]:
        """Copy the observations for one source, group and channel, with a separate
        entry for each MIDI version seen. An absent group selects ungrouped
        traffic. An unobserved address gives an empty list.

        Keyword arguments

            channel
                MIDI channel from 1 to 16 when assigned.
            group
                UMP group from 1 to 16 when present. Ungrouped MIDI has no
                group.
        """
    def snapshot(self) -> Report:
        """Copy all retained channel observations and counters into a report.
        Later input leaves this report unchanged.
        """

class Report:
    """A snapshot of the channels and counters in a tracker."""
    @property
    def channels(self) -> list[ChannelState]:
        """Retained observations in order of source, group, channel and MIDI version."""
    @property
    def omitted_events(self) -> int:
        """Observations omitted when the source or channel limit was full."""
    @property
    def boundaries(self) -> int:
        """Count of history breaks, including explicit invalidations, diagnostics,
        clock changes and observed system resets.
        """

class ChannelState:
    """Note and pedal observations for one source, group, channel and MIDI version."""
    @property
    def source(self) -> str:
        """The stream identifier carried by the input messages."""
    @property
    def group(self) -> int | None:
        """The MIDI group from 1 to 16, or no group for ungrouped traffic."""
    @property
    def channel(self) -> int:
        """The MIDI channel from 1 to 16."""
    @property
    def version(self) -> int:
        """The MIDI version, 1 or 2. A channel can have both versions."""
    @property
    def notes(self) -> list[NoteState]:
        """Notes with a nonzero held or released count, sorted by MIDI number."""
    @property
    def sustain(self) -> int | None:
        """The last value of controller 64, or no value if sustain is unknown."""
    @property
    def sostenuto(self) -> int | None:
        """The last value of controller 66, or no value if sostenuto is unknown."""
    @property
    def unmatched_releases(self) -> int:
        """Releases observed without a corresponding held note. Each such release
        marks this channel uncertain.
        """
    @property
    def uncertain(self) -> bool:
        """True after a break in history, an unmatched release or a counter overflow.
        False gives no information about notes already held when observation began.
        """

class NoteState:
    """Observed counts for one MIDI note number on a channel."""
    @property
    def note(self) -> Note:
        """The observed pitch as a `Note`, using the default spelling."""
    @property
    def held(self) -> int:
        """Outstanding attacks. Repeated attacks on the same key can raise this
        count above one. A matched release reduces it even with sustain down.
        """
    @property
    def released(self) -> int:
        """Matched releases since the last break in history. Pedal position does
        not affect this count.
        """

# Generated by scripts/generate_notes.py
Bs_2: Final[Note]
bs_2: Final[Note]
Bss_2: Final[Note]
bss_2: Final[Note]
C_1: Final[Note]
c_1: Final[Note]
Cs_1: Final[Note]
cs_1: Final[Note]
Css_1: Final[Note]
css_1: Final[Note]
Dbb_1: Final[Note]
dbb_1: Final[Note]
Db_1: Final[Note]
db_1: Final[Note]
D_1: Final[Note]
d_1: Final[Note]
Ds_1: Final[Note]
ds_1: Final[Note]
Dss_1: Final[Note]
dss_1: Final[Note]
Ebb_1: Final[Note]
ebb_1: Final[Note]
Eb_1: Final[Note]
eb_1: Final[Note]
E_1: Final[Note]
e_1: Final[Note]
Es_1: Final[Note]
es_1: Final[Note]
Ess_1: Final[Note]
ess_1: Final[Note]
Fbb_1: Final[Note]
fbb_1: Final[Note]
Fb_1: Final[Note]
fb_1: Final[Note]
F_1: Final[Note]
f_1: Final[Note]
Fs_1: Final[Note]
fs_1: Final[Note]
Fss_1: Final[Note]
fss_1: Final[Note]
Gbb_1: Final[Note]
gbb_1: Final[Note]
Gb_1: Final[Note]
gb_1: Final[Note]
G_1: Final[Note]
g_1: Final[Note]
Gs_1: Final[Note]
gs_1: Final[Note]
Gss_1: Final[Note]
gss_1: Final[Note]
Abb_1: Final[Note]
abb_1: Final[Note]
Ab_1: Final[Note]
ab_1: Final[Note]
A_1: Final[Note]
a_1: Final[Note]
As_1: Final[Note]
as_1: Final[Note]
Ass_1: Final[Note]
ass_1: Final[Note]
Bbb_1: Final[Note]
bbb_1: Final[Note]
Bb_1: Final[Note]
bb_1: Final[Note]
B_1: Final[Note]
b_1: Final[Note]
Bs_1: Final[Note]
bs_1: Final[Note]
Bss_1: Final[Note]
bss_1: Final[Note]
Cbb0: Final[Note]
cbb0: Final[Note]
Cb0: Final[Note]
cb0: Final[Note]
C0: Final[Note]
c0: Final[Note]
Cs0: Final[Note]
cs0: Final[Note]
Css0: Final[Note]
css0: Final[Note]
Dbb0: Final[Note]
dbb0: Final[Note]
Db0: Final[Note]
db0: Final[Note]
D0: Final[Note]
d0: Final[Note]
Ds0: Final[Note]
ds0: Final[Note]
Dss0: Final[Note]
dss0: Final[Note]
Ebb0: Final[Note]
ebb0: Final[Note]
Eb0: Final[Note]
eb0: Final[Note]
E0: Final[Note]
e0: Final[Note]
Es0: Final[Note]
es0: Final[Note]
Ess0: Final[Note]
ess0: Final[Note]
Fbb0: Final[Note]
fbb0: Final[Note]
Fb0: Final[Note]
fb0: Final[Note]
F0: Final[Note]
f0: Final[Note]
Fs0: Final[Note]
fs0: Final[Note]
Fss0: Final[Note]
fss0: Final[Note]
Gbb0: Final[Note]
gbb0: Final[Note]
Gb0: Final[Note]
gb0: Final[Note]
G0: Final[Note]
g0: Final[Note]
Gs0: Final[Note]
gs0: Final[Note]
Gss0: Final[Note]
gss0: Final[Note]
Abb0: Final[Note]
abb0: Final[Note]
Ab0: Final[Note]
ab0: Final[Note]
A0: Final[Note]
a0: Final[Note]
As0: Final[Note]
as0: Final[Note]
Ass0: Final[Note]
ass0: Final[Note]
Bbb0: Final[Note]
bbb0: Final[Note]
Bb0: Final[Note]
bb0: Final[Note]
B0: Final[Note]
b0: Final[Note]
Bs0: Final[Note]
bs0: Final[Note]
Bss0: Final[Note]
bss0: Final[Note]
Cbb1: Final[Note]
cbb1: Final[Note]
Cb1: Final[Note]
cb1: Final[Note]
C1: Final[Note]
c1: Final[Note]
Cs1: Final[Note]
cs1: Final[Note]
Css1: Final[Note]
css1: Final[Note]
Dbb1: Final[Note]
dbb1: Final[Note]
Db1: Final[Note]
db1: Final[Note]
D1: Final[Note]
d1: Final[Note]
Ds1: Final[Note]
ds1: Final[Note]
Dss1: Final[Note]
dss1: Final[Note]
Ebb1: Final[Note]
ebb1: Final[Note]
Eb1: Final[Note]
eb1: Final[Note]
E1: Final[Note]
e1: Final[Note]
Es1: Final[Note]
es1: Final[Note]
Ess1: Final[Note]
ess1: Final[Note]
Fbb1: Final[Note]
fbb1: Final[Note]
Fb1: Final[Note]
fb1: Final[Note]
F1: Final[Note]
f1: Final[Note]
Fs1: Final[Note]
fs1: Final[Note]
Fss1: Final[Note]
fss1: Final[Note]
Gbb1: Final[Note]
gbb1: Final[Note]
Gb1: Final[Note]
gb1: Final[Note]
G1: Final[Note]
g1: Final[Note]
Gs1: Final[Note]
gs1: Final[Note]
Gss1: Final[Note]
gss1: Final[Note]
Abb1: Final[Note]
abb1: Final[Note]
Ab1: Final[Note]
ab1: Final[Note]
A1: Final[Note]
a1: Final[Note]
As1: Final[Note]
as1: Final[Note]
Ass1: Final[Note]
ass1: Final[Note]
Bbb1: Final[Note]
bbb1: Final[Note]
Bb1: Final[Note]
bb1: Final[Note]
B1: Final[Note]
b1: Final[Note]
Bs1: Final[Note]
bs1: Final[Note]
Bss1: Final[Note]
bss1: Final[Note]
Cbb2: Final[Note]
cbb2: Final[Note]
Cb2: Final[Note]
cb2: Final[Note]
C2: Final[Note]
c2: Final[Note]
Cs2: Final[Note]
cs2: Final[Note]
Css2: Final[Note]
css2: Final[Note]
Dbb2: Final[Note]
dbb2: Final[Note]
Db2: Final[Note]
db2: Final[Note]
D2: Final[Note]
d2: Final[Note]
Ds2: Final[Note]
ds2: Final[Note]
Dss2: Final[Note]
dss2: Final[Note]
Ebb2: Final[Note]
ebb2: Final[Note]
Eb2: Final[Note]
eb2: Final[Note]
E2: Final[Note]
e2: Final[Note]
Es2: Final[Note]
es2: Final[Note]
Ess2: Final[Note]
ess2: Final[Note]
Fbb2: Final[Note]
fbb2: Final[Note]
Fb2: Final[Note]
fb2: Final[Note]
F2: Final[Note]
f2: Final[Note]
Fs2: Final[Note]
fs2: Final[Note]
Fss2: Final[Note]
fss2: Final[Note]
Gbb2: Final[Note]
gbb2: Final[Note]
Gb2: Final[Note]
gb2: Final[Note]
G2: Final[Note]
g2: Final[Note]
Gs2: Final[Note]
gs2: Final[Note]
Gss2: Final[Note]
gss2: Final[Note]
Abb2: Final[Note]
abb2: Final[Note]
Ab2: Final[Note]
ab2: Final[Note]
A2: Final[Note]
a2: Final[Note]
As2: Final[Note]
as2: Final[Note]
Ass2: Final[Note]
ass2: Final[Note]
Bbb2: Final[Note]
bbb2: Final[Note]
Bb2: Final[Note]
bb2: Final[Note]
B2: Final[Note]
b2: Final[Note]
Bs2: Final[Note]
bs2: Final[Note]
Bss2: Final[Note]
bss2: Final[Note]
Cbb3: Final[Note]
cbb3: Final[Note]
Cb3: Final[Note]
cb3: Final[Note]
C3: Final[Note]
c3: Final[Note]
Cs3: Final[Note]
cs3: Final[Note]
Css3: Final[Note]
css3: Final[Note]
Dbb3: Final[Note]
dbb3: Final[Note]
Db3: Final[Note]
db3: Final[Note]
D3: Final[Note]
d3: Final[Note]
Ds3: Final[Note]
ds3: Final[Note]
Dss3: Final[Note]
dss3: Final[Note]
Ebb3: Final[Note]
ebb3: Final[Note]
Eb3: Final[Note]
eb3: Final[Note]
E3: Final[Note]
e3: Final[Note]
Es3: Final[Note]
es3: Final[Note]
Ess3: Final[Note]
ess3: Final[Note]
Fbb3: Final[Note]
fbb3: Final[Note]
Fb3: Final[Note]
fb3: Final[Note]
F3: Final[Note]
f3: Final[Note]
Fs3: Final[Note]
fs3: Final[Note]
Fss3: Final[Note]
fss3: Final[Note]
Gbb3: Final[Note]
gbb3: Final[Note]
Gb3: Final[Note]
gb3: Final[Note]
G3: Final[Note]
g3: Final[Note]
Gs3: Final[Note]
gs3: Final[Note]
Gss3: Final[Note]
gss3: Final[Note]
Abb3: Final[Note]
abb3: Final[Note]
Ab3: Final[Note]
ab3: Final[Note]
A3: Final[Note]
a3: Final[Note]
As3: Final[Note]
as3: Final[Note]
Ass3: Final[Note]
ass3: Final[Note]
Bbb3: Final[Note]
bbb3: Final[Note]
Bb3: Final[Note]
bb3: Final[Note]
B3: Final[Note]
b3: Final[Note]
Bs3: Final[Note]
bs3: Final[Note]
Bss3: Final[Note]
bss3: Final[Note]
Cbb4: Final[Note]
cbb4: Final[Note]
Cb4: Final[Note]
cb4: Final[Note]
C4: Final[Note]
c4: Final[Note]
Cs4: Final[Note]
cs4: Final[Note]
Css4: Final[Note]
css4: Final[Note]
Dbb4: Final[Note]
dbb4: Final[Note]
Db4: Final[Note]
db4: Final[Note]
D4: Final[Note]
d4: Final[Note]
Ds4: Final[Note]
ds4: Final[Note]
Dss4: Final[Note]
dss4: Final[Note]
Ebb4: Final[Note]
ebb4: Final[Note]
Eb4: Final[Note]
eb4: Final[Note]
E4: Final[Note]
e4: Final[Note]
Es4: Final[Note]
es4: Final[Note]
Ess4: Final[Note]
ess4: Final[Note]
Fbb4: Final[Note]
fbb4: Final[Note]
Fb4: Final[Note]
fb4: Final[Note]
F4: Final[Note]
f4: Final[Note]
Fs4: Final[Note]
fs4: Final[Note]
Fss4: Final[Note]
fss4: Final[Note]
Gbb4: Final[Note]
gbb4: Final[Note]
Gb4: Final[Note]
gb4: Final[Note]
G4: Final[Note]
g4: Final[Note]
Gs4: Final[Note]
gs4: Final[Note]
Gss4: Final[Note]
gss4: Final[Note]
Abb4: Final[Note]
abb4: Final[Note]
Ab4: Final[Note]
ab4: Final[Note]
A4: Final[Note]
a4: Final[Note]
As4: Final[Note]
as4: Final[Note]
Ass4: Final[Note]
ass4: Final[Note]
Bbb4: Final[Note]
bbb4: Final[Note]
Bb4: Final[Note]
bb4: Final[Note]
B4: Final[Note]
b4: Final[Note]
Bs4: Final[Note]
bs4: Final[Note]
Bss4: Final[Note]
bss4: Final[Note]
Cbb5: Final[Note]
cbb5: Final[Note]
Cb5: Final[Note]
cb5: Final[Note]
C5: Final[Note]
c5: Final[Note]
Cs5: Final[Note]
cs5: Final[Note]
Css5: Final[Note]
css5: Final[Note]
Dbb5: Final[Note]
dbb5: Final[Note]
Db5: Final[Note]
db5: Final[Note]
D5: Final[Note]
d5: Final[Note]
Ds5: Final[Note]
ds5: Final[Note]
Dss5: Final[Note]
dss5: Final[Note]
Ebb5: Final[Note]
ebb5: Final[Note]
Eb5: Final[Note]
eb5: Final[Note]
E5: Final[Note]
e5: Final[Note]
Es5: Final[Note]
es5: Final[Note]
Ess5: Final[Note]
ess5: Final[Note]
Fbb5: Final[Note]
fbb5: Final[Note]
Fb5: Final[Note]
fb5: Final[Note]
F5: Final[Note]
f5: Final[Note]
Fs5: Final[Note]
fs5: Final[Note]
Fss5: Final[Note]
fss5: Final[Note]
Gbb5: Final[Note]
gbb5: Final[Note]
Gb5: Final[Note]
gb5: Final[Note]
G5: Final[Note]
g5: Final[Note]
Gs5: Final[Note]
gs5: Final[Note]
Gss5: Final[Note]
gss5: Final[Note]
Abb5: Final[Note]
abb5: Final[Note]
Ab5: Final[Note]
ab5: Final[Note]
A5: Final[Note]
a5: Final[Note]
As5: Final[Note]
as5: Final[Note]
Ass5: Final[Note]
ass5: Final[Note]
Bbb5: Final[Note]
bbb5: Final[Note]
Bb5: Final[Note]
bb5: Final[Note]
B5: Final[Note]
b5: Final[Note]
Bs5: Final[Note]
bs5: Final[Note]
Bss5: Final[Note]
bss5: Final[Note]
Cbb6: Final[Note]
cbb6: Final[Note]
Cb6: Final[Note]
cb6: Final[Note]
C6: Final[Note]
c6: Final[Note]
Cs6: Final[Note]
cs6: Final[Note]
Css6: Final[Note]
css6: Final[Note]
Dbb6: Final[Note]
dbb6: Final[Note]
Db6: Final[Note]
db6: Final[Note]
D6: Final[Note]
d6: Final[Note]
Ds6: Final[Note]
ds6: Final[Note]
Dss6: Final[Note]
dss6: Final[Note]
Ebb6: Final[Note]
ebb6: Final[Note]
Eb6: Final[Note]
eb6: Final[Note]
E6: Final[Note]
e6: Final[Note]
Es6: Final[Note]
es6: Final[Note]
Ess6: Final[Note]
ess6: Final[Note]
Fbb6: Final[Note]
fbb6: Final[Note]
Fb6: Final[Note]
fb6: Final[Note]
F6: Final[Note]
f6: Final[Note]
Fs6: Final[Note]
fs6: Final[Note]
Fss6: Final[Note]
fss6: Final[Note]
Gbb6: Final[Note]
gbb6: Final[Note]
Gb6: Final[Note]
gb6: Final[Note]
G6: Final[Note]
g6: Final[Note]
Gs6: Final[Note]
gs6: Final[Note]
Gss6: Final[Note]
gss6: Final[Note]
Abb6: Final[Note]
abb6: Final[Note]
Ab6: Final[Note]
ab6: Final[Note]
A6: Final[Note]
a6: Final[Note]
As6: Final[Note]
as6: Final[Note]
Ass6: Final[Note]
ass6: Final[Note]
Bbb6: Final[Note]
bbb6: Final[Note]
Bb6: Final[Note]
bb6: Final[Note]
B6: Final[Note]
b6: Final[Note]
Bs6: Final[Note]
bs6: Final[Note]
Bss6: Final[Note]
bss6: Final[Note]
Cbb7: Final[Note]
cbb7: Final[Note]
Cb7: Final[Note]
cb7: Final[Note]
C7: Final[Note]
c7: Final[Note]
Cs7: Final[Note]
cs7: Final[Note]
Css7: Final[Note]
css7: Final[Note]
Dbb7: Final[Note]
dbb7: Final[Note]
Db7: Final[Note]
db7: Final[Note]
D7: Final[Note]
d7: Final[Note]
Ds7: Final[Note]
ds7: Final[Note]
Dss7: Final[Note]
dss7: Final[Note]
Ebb7: Final[Note]
ebb7: Final[Note]
Eb7: Final[Note]
eb7: Final[Note]
E7: Final[Note]
e7: Final[Note]
Es7: Final[Note]
es7: Final[Note]
Ess7: Final[Note]
ess7: Final[Note]
Fbb7: Final[Note]
fbb7: Final[Note]
Fb7: Final[Note]
fb7: Final[Note]
F7: Final[Note]
f7: Final[Note]
Fs7: Final[Note]
fs7: Final[Note]
Fss7: Final[Note]
fss7: Final[Note]
Gbb7: Final[Note]
gbb7: Final[Note]
Gb7: Final[Note]
gb7: Final[Note]
G7: Final[Note]
g7: Final[Note]
Gs7: Final[Note]
gs7: Final[Note]
Gss7: Final[Note]
gss7: Final[Note]
Abb7: Final[Note]
abb7: Final[Note]
Ab7: Final[Note]
ab7: Final[Note]
A7: Final[Note]
a7: Final[Note]
As7: Final[Note]
as7: Final[Note]
Ass7: Final[Note]
ass7: Final[Note]
Bbb7: Final[Note]
bbb7: Final[Note]
Bb7: Final[Note]
bb7: Final[Note]
B7: Final[Note]
b7: Final[Note]
Bs7: Final[Note]
bs7: Final[Note]
Bss7: Final[Note]
bss7: Final[Note]
Cbb8: Final[Note]
cbb8: Final[Note]
Cb8: Final[Note]
cb8: Final[Note]
C8: Final[Note]
c8: Final[Note]
Cs8: Final[Note]
cs8: Final[Note]
Css8: Final[Note]
css8: Final[Note]
Dbb8: Final[Note]
dbb8: Final[Note]
Db8: Final[Note]
db8: Final[Note]
D8: Final[Note]
d8: Final[Note]
Ds8: Final[Note]
ds8: Final[Note]
Dss8: Final[Note]
dss8: Final[Note]
Ebb8: Final[Note]
ebb8: Final[Note]
Eb8: Final[Note]
eb8: Final[Note]
E8: Final[Note]
e8: Final[Note]
Es8: Final[Note]
es8: Final[Note]
Ess8: Final[Note]
ess8: Final[Note]
Fbb8: Final[Note]
fbb8: Final[Note]
Fb8: Final[Note]
fb8: Final[Note]
F8: Final[Note]
f8: Final[Note]
Fs8: Final[Note]
fs8: Final[Note]
Fss8: Final[Note]
fss8: Final[Note]
Gbb8: Final[Note]
gbb8: Final[Note]
Gb8: Final[Note]
gb8: Final[Note]
G8: Final[Note]
g8: Final[Note]
Gs8: Final[Note]
gs8: Final[Note]
Gss8: Final[Note]
gss8: Final[Note]
Abb8: Final[Note]
abb8: Final[Note]
Ab8: Final[Note]
ab8: Final[Note]
A8: Final[Note]
a8: Final[Note]
As8: Final[Note]
as8: Final[Note]
Ass8: Final[Note]
ass8: Final[Note]
Bbb8: Final[Note]
bbb8: Final[Note]
Bb8: Final[Note]
bb8: Final[Note]
B8: Final[Note]
b8: Final[Note]
Bs8: Final[Note]
bs8: Final[Note]
Bss8: Final[Note]
bss8: Final[Note]
Cbb9: Final[Note]
cbb9: Final[Note]
Cb9: Final[Note]
cb9: Final[Note]
C9: Final[Note]
c9: Final[Note]
Cs9: Final[Note]
cs9: Final[Note]
Css9: Final[Note]
css9: Final[Note]
Dbb9: Final[Note]
dbb9: Final[Note]
Db9: Final[Note]
db9: Final[Note]
D9: Final[Note]
d9: Final[Note]
Ds9: Final[Note]
ds9: Final[Note]
Dss9: Final[Note]
dss9: Final[Note]
Ebb9: Final[Note]
ebb9: Final[Note]
Eb9: Final[Note]
eb9: Final[Note]
E9: Final[Note]
e9: Final[Note]
Es9: Final[Note]
es9: Final[Note]
Ess9: Final[Note]
ess9: Final[Note]
Fbb9: Final[Note]
fbb9: Final[Note]
Fb9: Final[Note]
fb9: Final[Note]
F9: Final[Note]
f9: Final[Note]
Fs9: Final[Note]
fs9: Final[Note]
Fss9: Final[Note]
fss9: Final[Note]
Gbb9: Final[Note]
gbb9: Final[Note]
Gb9: Final[Note]
gb9: Final[Note]
G9: Final[Note]
g9: Final[Note]
Abb9: Final[Note]
abb9: Final[Note]
