"""Represent pitches and exchange MIDI Tuning Standard (MTS) messages.
Device IDs, tuning banks and program numbers run from 0 to 127.
"""

from __future__ import annotations

import sys
from math import isfinite
from time import monotonic_ns
from typing import TYPE_CHECKING

from . import _core, _help, events, tuning
from .notes import Note

if TYPE_CHECKING:
    from ufor.tuning import Tuning

    from . import midi, testing

_core.populate_tuning(sys.modules[__name__])

del sys


@_help.function
def bulk_dump[T: int | str | Note](
    source: Tuning,
    *,
    notes: list[T],
    device_id: int,
    program: int = 0,
    name: str,
    bank: int | None = None,
) -> tuning.BulkDump:
    """Build a 128-key tuning dump without opening ports. Omitted keys retain
    their tuning.

    Unmapped uFor keys also keep their tuning. Invalid frequencies and
    evaluation errors propagate.

    Keyword arguments

        notes
            Keys to convert. Other keys keep their existing tuning.
        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        program
            Zero-based tuning program number.
        name
            Name stored in the tuning dump.
        bank
            Tuning bank number when using banked messages.
    """
    if not isinstance(source, _ufor_tuning_type()):
        raise TypeError("source must be a Tuning")
    keys = _check_notes(notes)
    values: list[tuning.Pitch | tuning.NoChange] = [
        tuning.NoChange() for _ in range(128)
    ]
    for note in keys:
        if _covered(source, note):
            values[note] = convert(source, note).pitch
    return tuning.BulkDump(
        device_id=device_id,
        program=program,
        name=name,
        table=tuning.TuningTable(values=values),
        bank=bank,
    )


@_help.function
def convert(source: Tuning, note: int | str | Note) -> tuning.NoteTuning:
    """Convert one uFor tuning key to MTS. Keys outside finite coverage raise
    KeyError.
    """
    if not isinstance(source, _ufor_tuning_type()):
        raise TypeError("source must be a Tuning")
    pitch_note = Note(note)
    note = pitch_note.number
    if not _covered(source, note):
        raise KeyError(f"note {note} is outside the finite uFor tuning")
    frequency = source(note)
    if isinstance(frequency, float) and not isfinite(frequency):
        raise ValueError("uFor resolved a non-finite frequency")
    if frequency <= 0:
        raise ValueError("uFor resolved a non-positive frequency")
    minimum = tuning.Pitch(semitone=0, fraction=0).frequency_hz
    maximum = tuning.Pitch(semitone=127, fraction=16382).frequency_hz
    # Compare exact values before float conversion can round onto an endpoint.
    if not minimum <= frequency <= maximum:
        raise ValueError("frequency is outside middy's MTS frequency range")
    pitch = tuning.Pitch.from_frequency(frequency_hz=float(frequency)).pitch
    return tuning.NoteTuning(note=pitch_note, pitch=pitch)


@_help.function
def query(
    query: tuning.Query,
    receiver: midi.Input | testing.Input,
    output: midi.Output | testing.Output,
    *,
    cancel: events.Cancellation | None = None,
) -> tuning.QueryReport:
    """Send once and receive until the query ends. The caller retains both MIDI 1
    connections. The queued receiver's stream must match the query's stream
    or be a slash-delimited ancestor or descendant. A stream mismatch leaves
    the query ready to use.

    Previously queued input is eligible. MTS has no transaction ID to
    distinguish an identical old dump from a new reply.

    Keyword arguments

        cancel
            Pass a Cancellation object. Call its cancel() method to stop the
            operation.

    Returns

        A QueryReport. Check status before using the reply. A timeout
        leaves both connections open.

    Raises

        ValueError
            The input stream does not match the query.

    See also

        Query, BulkDumpRequest, ReplyTracker
    """
    return _core.run_tuning(
        query,
        receiver,
        output,
        events.Cancellation() if cancel is None else cancel,
        monotonic_ns,
    )


def _ufor_tuning_type() -> type[Tuning]:
    try:
        from ufor.tuning import Tuning
    except ModuleNotFoundError as error:
        if error.name != "ufor":
            raise
        raise ModuleNotFoundError(
            "Install middy[ufor] to convert uFor tunings", name="ufor"
        ) from error
    return Tuning


def _check_notes[T: int | str | Note](notes: list[T]) -> list[int]:
    if type(notes) is not list:
        raise TypeError("notes must be a list of MIDI pitches")

    if not 1 <= len(notes) <= 128:
        raise ValueError("select between one and 128 MIDI keys")
    keys = [Note(n).number for n in notes]
    if len(set(keys)) != len(keys):
        raise ValueError("selected MIDI keys must be distinct")
    return keys


def _covered(definition: Tuning, note: int) -> bool:
    from ufor.tuning import FrequencyTable, IntervalPattern, RatioTable

    source = definition.source
    if isinstance(source, FrequencyTable):
        return source.first_note <= note < source.first_note + len(source.frequencies)
    degree = note - definition.root_note
    if isinstance(source, RatioTable):
        return source.repeat_ratio is not None or 0 <= degree < len(source.ratios)
    if isinstance(source, IntervalPattern):
        return source.repeat or 0 <= degree <= len(source.intervals)
    return True
