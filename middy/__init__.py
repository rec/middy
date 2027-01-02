"""Read, construct, schedule and send MIDI messages.

Start with Input and Output for live ports, Reader and Writer for files,
and Note for pitches. The same message values work with both live and
recorded data. Specialist modules provide codecs, analysis and device
protocols.
"""

import sys
from types import ModuleType

# Validate interpreter support before importing Python dependencies.
from . import _core  # noqa: F401

# isort: split
from . import (
    _units,
    archive,
    ci,
    cli,
    clip,
    controls,
    discovery,
    events,
    files,
    gm,
    inspection,
    messages,
    metrics,
    midi,
    midi1,
    mpe,
    notes,
    routing,
    smf,
    state,
    sysex,
    testing,
    timecode,
    topology,
    translation,
    tuning,
    ump,
    universal,
)
from .events import (
    Cancellation,
    Clock,
    PlaybackError,
    PlaybackReport,
    ReceivedPacket,
    StreamDiagnostic,
    Timestamp,
)
from .files import Reader, Writer, write
from .messages import (
    ActiveSensing,
    ChannelPressure,
    Chord,
    Continue,
    ControlChange,
    Message,
    NoteOff,
    NoteOn,
    ParameterSet,
    ParameterStep,
    PitchBend,
    PolyPressure,
    ProgramChange,
    QuarterFrame,
    Rest,
    SongPosition,
    SongSelect,
    Start,
    Stop,
    SysEx,
    SystemReset,
    TimedNote,
    TimingClock,
    TuneRequest,
)
from .midi import (
    Backend,
    Encoding,
    Input,
    MidiError,
    NoteRangeError,
    Output,
    PlaybackOutput,
    Port,
    Recording,
    SendError,
    TimestampMode,
    UmpWords,
)
from .notes import Note, NoteNamer, NoteOverflow
from .routing import RoutingError


class _Middy(ModuleType):
    def __setattr__(self, name: str, value: object) -> None:
        if name == "bpm" and value is not None:
            _units.numeric_bpm(value)
        super().__setattr__(name, value)


bpm: int | float | str | None = None
sys.modules[__name__].__class__ = _Middy
del sys, ModuleType

__all__ = [
    "ActiveSensing",
    "Backend",
    "Cancellation",
    "ChannelPressure",
    "Chord",
    "Clock",
    "Continue",
    "ControlChange",
    "Encoding",
    "Input",
    "Message",
    "MidiError",
    "Note",
    "NoteNamer",
    "NoteOff",
    "NoteOn",
    "NoteOverflow",
    "NoteRangeError",
    "Output",
    "ParameterSet",
    "ParameterStep",
    "PitchBend",
    "PlaybackError",
    "PlaybackOutput",
    "PlaybackReport",
    "PolyPressure",
    "Port",
    "ProgramChange",
    "QuarterFrame",
    "Reader",
    "ReceivedPacket",
    "Recording",
    "Rest",
    "RoutingError",
    "SendError",
    "SongPosition",
    "SongSelect",
    "Start",
    "Stop",
    "StreamDiagnostic",
    "SysEx",
    "SystemReset",
    "TimedNote",
    "Timestamp",
    "TimestampMode",
    "TimingClock",
    "TuneRequest",
    "UmpWords",
    "Writer",
    "archive",
    "bpm",
    "ci",
    "cli",
    "clip",
    "controls",
    "discovery",
    "events",
    "files",
    "gm",
    "inspection",
    "messages",
    "metrics",
    "midi",
    "midi1",
    "mpe",
    "notes",
    "routing",
    "smf",
    "state",
    "sysex",
    "testing",
    "timecode",
    "topology",
    "translation",
    "tuning",
    "ump",
    "universal",
    "write",
]
