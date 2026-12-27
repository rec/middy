"""Look up General MIDI patches and percussion by name or MIDI number.
Program numbers run from 1 to 128, as in ProgramChange. The corresponding
wire values run from 0 to 127.
Opening a port never selects a mode or bank. GM1 programs have no
standardized bank address.
"""

from typing import Literal, overload

from . import events, messages
from .notes import Note

class GmMode(messages.Message):
    """Request GM1, GM2 or deactivation of General MIDI mode.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
    """
    def __init__(
        self, mode: Literal["gm1", "gm2", "off"], *, device_id: int
    ) -> None: ...
    @property
    def mode(self) -> Literal["gm1", "gm2", "off"]:
        """Requested General MIDI mode."""
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    def replace(
        self,
        *,
        mode: Literal["gm1", "gm2", "off"] = ...,
        device_id: int = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> GmMode:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Program:
    """Melodic patch with its instrument family and bank selection."""
    @property
    def bank_msb(self) -> int | None:
        """Most significant seven bits of the bank selection."""
    @property
    def bank_lsb(self) -> int | None:
        """Least significant seven bits of the bank selection."""
    @property
    def program(self) -> int:
        """Program Change number for this patch."""
    @property
    def name(self) -> str:
        """General MIDI instrument or kit name."""
    @property
    def family(self) -> str:
        """Instrument family for this patch."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class DrumKit:
    """Drum kit identified by bank and program."""
    @property
    def program(self) -> int:
        """Program Change number for this kit."""
    @property
    def bank_msb(self) -> int:
        """Most significant seven bits of the bank selection."""
    @property
    def bank_lsb(self) -> int:
        """Least significant seven bits of the bank selection."""
    @property
    def name(self) -> str:
        """General MIDI instrument or kit name."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Percussion:
    """Percussion instrument assigned to a MIDI note."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def name(self) -> str:
        """General MIDI instrument or kit name."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

GM1_DRUM_CHANNEL: int
GM2_ON_SETTLING_NS: int

def programs(*, version: Literal[1, 2] = 1) -> list[Program]:
    """List the melodic programs defined for the selected GM version.

    Keyword arguments

        version
            General MIDI level, either 1 or 2.
    """

@overload
def program(*, program: int, bank_lsb: None = None) -> Program:
    """Look up a melodic program, optionally selecting a bank variation.

    >>> import middy as md

    >>> piano = md.gm.program(program=1)
    >>> change = md.ProgramChange(piano.program, channel=1)
    >>> assert md.midi1.encode(change) == bytes.fromhex('C0 00')

    Keyword arguments

        program
            Program number from 1 to 128.
        bank_lsb
            Least significant seven bits of the bank selection.
    """

@overload
def program(*, program: int, bank_lsb: int) -> Program | None:
    """Look up a melodic program, optionally selecting a bank variation.

    >>> import middy as md

    >>> piano = md.gm.program(program=1)
    >>> change = md.ProgramChange(piano.program, channel=1)
    >>> assert md.midi1.encode(change) == bytes.fromhex('C0 00')

    Keyword arguments

        program
            Program number from 1 to 128.
        bank_lsb
            Least significant seven bits of the bank selection.
    """

def find_programs(name: str) -> list[Program]:
    """Search the melodic program names."""

def drum_kits() -> list[DrumKit]:
    """List the available GM drum kits."""

def find_drum_kits(name: str) -> list[DrumKit]:
    """Search the drum kit names."""

def percussion(
    *, note: int | str | Note, program: int | None = None
) -> Percussion | None:
    """Look up the percussion sound assigned to a note.

    >>> import middy as md

    >>> kick = md.gm.percussion(note='C2')
    >>> assert kick.note == md.notes.C2

    Keyword arguments

        note
            Pitch addressed by the message, with middle C at MIDI number 60.
        program
            Program number from 1 to 128.
    """

def decode(
    message: messages.SysEx, *, max_entries: int = 1024
) -> GmMode | ControllerDestination | KeyBasedControl | GlobalParameterControl | None:
    """Recognize a General MIDI System Exclusive message.

    Keyword arguments

        max_entries
            Maximum number of entries for this message layout.
    """

class ControllerDestination(messages.Message):
    """Assign a controller source to sound parameters.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        channel
            MIDI channel from 1 to 16 when assigned.
        source
            Controller source selected for assignment.
        controller
            MIDI controller number.
        entries
            Parameter and value pairs in message order.
        max_entries
            Maximum number of entries for this message layout.
    """
    def __init__(
        self,
        *,
        device_id: int,
        channel: int,
        source: int,
        controller: int | None,
        entries: list[tuple[int, int]] | tuple[tuple[int, int], ...],
        max_entries: int = 1024,
    ) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def source(self) -> int:
        """Controller source selected for assignment."""
    @property
    def controller(self) -> int | None:
        """MIDI controller number."""
    @property
    def entries(self) -> tuple[tuple[int, int], ...]:
        """Parameter and value pairs in message order."""
    @property
    def max_entries(self) -> int:
        """Maximum number of entries for this message layout."""
    def replace(self, **changes: object) -> ControllerDestination:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class KeyBasedControl(messages.Message):
    """Apply control values to one key on a channel.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        channel
            MIDI channel from 1 to 16 when assigned.
        note
            Pitch addressed by the message, with middle C at MIDI number 60.
        entries
            Parameter and value pairs in message order.
        max_entries
            Maximum number of entries for this message layout.
    """
    def __init__(
        self,
        *,
        device_id: int,
        channel: int,
        note: int | str | Note,
        entries: list[tuple[int, int]] | tuple[tuple[int, int], ...],
        max_entries: int = 1024,
    ) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def entries(self) -> tuple[tuple[int, int], ...]:
        """Parameter and value pairs in message order."""
    @property
    def max_entries(self) -> int:
        """Maximum number of entries for this message layout."""
    def replace(self, **changes: object) -> KeyBasedControl:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class GlobalParameterControl(messages.Message):
    """Address global effects through a slot path. IDs use big-endian base
    128 and values use little-endian base 128. Byte tuples preserve all
    protocol widths.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        slot_path
            Ordered effect slot identifiers.
        parameter_width
            Number of data bytes in each parameter identifier.
        value_width
            Number of data bytes in each parameter value.
        entries
            Parameter and value pairs in message order.
        max_entries
            Maximum number of entries for this message layout.
    """
    def __init__(
        self,
        *,
        device_id: int,
        slot_path: list[int] | tuple[int, ...],
        parameter_width: int,
        value_width: int,
        entries: list[tuple[tuple[int, ...], tuple[int, ...]]]
        | tuple[tuple[tuple[int, ...], tuple[int, ...]], ...],
        max_entries: int = 1024,
    ) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def slot_path(self) -> tuple[int, ...]:
        """Ordered effect slot identifiers."""
    @property
    def parameter_width(self) -> int:
        """Number of data bytes in each parameter identifier."""
    @property
    def value_width(self) -> int:
        """Number of data bytes in each parameter value."""
    @property
    def entries(self) -> tuple[tuple[tuple[int, ...], tuple[int, ...]], ...]:
        """Parameter and value pairs in message order."""
    @property
    def max_entries(self) -> int:
        """Maximum number of entries for this message layout."""
    def replace(self, **changes: object) -> GlobalParameterControl:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

def reverb_parameter(
    *, device_id: int, parameter: int, value: int
) -> GlobalParameterControl:
    """Construct a reverb command for GM2 effect slot 257.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        parameter
            Parameter number within the selected family.
        value
            Effect parameter value.
    """

def chorus_parameter(
    *, device_id: int, parameter: int, value: int
) -> GlobalParameterControl:
    """Construct a chorus command for GM2 effect slot 258.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        parameter
            Parameter number within the selected family.
        value
            Effect parameter value.
    """
