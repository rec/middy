"""Use `Note` to name a MIDI pitch and `NoteNamer` to choose how to display it.
Use `Tracker` to count note attacks and releases and follow the pedals on
each channel.

The constants `C4` and `c4` both mean middle C. Use `s` for a sharp,
`b` for a flat and an underscore for a negative octave. For example,
`Cs4` and `Db4` both have MIDI number 61, and `C_1` has number 0.
Constants cover naturals, single and double accidentals.
"""

from __future__ import annotations

import sys
from collections.abc import Iterator
from enum import StrEnum, auto
from typing import TYPE_CHECKING

from pydantic import BaseModel, ConfigDict, Field

from . import _core, _help, events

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

if TYPE_CHECKING:
    from .notes import ChannelState, Note, NoteState, Report, Tracker

    def _name(note: Note, middle_c: int, flats: bool, unicode: bool) -> str: ...
    def _parse(name: str, middle_c: int) -> Note: ...


_core.populate_notes(sys.modules[__name__])

del sys, _core, events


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

    DROP = auto()
    FAIL = auto()
    FOLD = auto()
    CLIP = auto()


@_help.public_class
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

    middle_c: int = Field(default=4, ge=3, le=5)
    flats: bool = False
    unicode: bool = True

    def __call__(self, note: Note) -> str:
        """Format the MIDI number using these preferences. The written name
        on the note stays unchanged.
        """
        return _name(note, self.middle_c, self.flats, self.unicode)

    def parse(self, name: str) -> Note:
        """Read a letter, optional accidentals and an octave. The letter can be
        upper or lower case. Use `#`, `s` or ♯ for sharps and `b` or ♭ for flats.
        Repeated accidentals and the double signs 𝄪 and 𝄫 are accepted.
        Mixing sharps and flats in one name is an error.

        The written name keeps the accidentals, with `s` converted to ♯ and
        an underscore before the octave converted to a minus sign. The final
        pitch must be in the MIDI range from 0 to 127.
        """
        return _parse(name, self.middle_c)

    model_config = ConfigDict(extra="forbid", strict=True)


namer = NoteNamer()


def __getattr__(name: str) -> Note:
    """Resolve note constants like Cs4, Db4 and C_1 on demand."""
    try:
        return Note(name)
    except ValueError:
        raise AttributeError(name) from None


def _constant_names() -> Iterator[tuple[str, Note]]:
    for octave in range(-2, 10):
        for letter in "CDEFGAB":
            for sign in ("bb", "b", "", "s", "ss"):
                key = f"{letter}{sign}{octave}".replace("-", "_")
                try:
                    note = Note(key)
                except ValueError:
                    continue
                yield key, note


def __dir__() -> list[str]:
    return [*globals(), *(a for k, _ in _constant_names() for a in (k, k.lower()))]
