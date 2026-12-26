"""MIDI pitches, note names and observations of note and pedal traffic."""

from __future__ import annotations

import sys
from typing import TYPE_CHECKING

from pydantic import BaseModel, ConfigDict, Field

from . import _core, events

if TYPE_CHECKING:
    from .notes import Note

    def _name(note: Note, middle_c: int, flats: bool, unicode: bool) -> str: ...
    def _parse(name: str, middle_c: int) -> Note: ...


_core.populate_notes(sys.modules[__name__])

del sys, _core, events


class NoteNamer(BaseModel, frozen=True):
    """Spell pitches with a consistent octave convention and accidentals."""

    middle_c: int = Field(default=4, ge=3, le=5)
    flats: bool = False
    unicode: bool = True

    def __call__(self, note: Note) -> str:
        """Generate a name from the pitch regardless of its original spelling."""
        return _name(note, self.middle_c, self.flats, self.unicode)

    def parse(self, name: str) -> Note:
        """Read a note name using this middle C convention, preserving spelling."""
        return _parse(name, self.middle_c)

    model_config = ConfigDict(extra="forbid", strict=True)


namer = NoteNamer()


def __getattr__(name: str) -> Note:
    """Resolve note constants like Cs4, Db4 and C_1 on demand."""
    try:
        return Note(name)
    except ValueError:
        raise AttributeError(name) from None
