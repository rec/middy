"""Encode and decode MIDI 1 byte streams, including running status and
interleaved real-time messages. Standard MIDI Files have separate rules.
Use one decoder per independent source. The byte rules follow the MIDI
1.0 Detailed Specification 4.2.1, including Appendix A on running status.

>>> import middy as md

>>> packet = md.midi1.encode(md.NoteOn("C4", 90, channel=1))
>>> assert packet == bytes([0x90, 60, 90])
"""

from enum import Enum
from typing import Final

from . import messages, mpe
from .messages import Message

def encode(message: Message) -> bytes:
    """Encode one primitive message without running-status compression.
    Channel messages need an assigned channel.

    >>> import middy as md

    >>> attack = md.NoteOn('C4', velocity=90, channel=1)
    >>> assert md.midi1.encode(attack) == bytes.fromhex('90 3C 5A')
    """

def expand(
    command: messages.ControlChange
    | messages.ParameterSet
    | messages.ParameterStep
    | messages.ProgramChange
    | mpe.ZoneConfiguration,
) -> list[Message]:
    """Turn a compound command into the ordered messages needed on the wire."""

class Decoder:
    """Decode successive byte chunks while retaining partial messages and
    running status.

    Keep one decoder per input. A message can span calls to feed().
    Call finish() at end of input to check for an incomplete message.

    >>> import middy as md

    >>> decoder = md.midi1.Decoder()
    >>> assert decoder.feed(bytes.fromhex('90 3C')) == []
    >>> assert decoder.feed(bytes([90])) == [md.NoteOn('C4', 90, channel=1)]

    Keyword arguments

        sysex_limit
            Maximum amount of SysEx data retained in bytes.
    """

    DEFAULT_SYSEX_LIMIT: Final[int]

    def __init__(self, *, sysex_limit: int | str = DEFAULT_SYSEX_LIMIT) -> None: ...
    @property
    def sysex_limit(self) -> int:
        """Maximum amount of SysEx data retained in bytes."""
    def feed(self, data: bytes | bytearray | memoryview) -> list[Message | Diagnostic]:
        """Return messages and diagnostics in completion order. Real-time
        messages can precede a longer message that started earlier. Chunk
        boundaries have no significance. Result storage grows with this chunk.
        """
    def finish(self) -> list[Message | Diagnostic]:
        """Report unfinished messages and clear running status. Oversized SysEx
        already reported is skipped. Further input retains the cumulative byte
        offset.
        """
    def reset(self) -> None:
        """Discard partial messages and running status after loss without
        resetting the byte offset or emitting messages.
        """

class Diagnostic:
    """A stream problem with the byte offset where it was detected."""
    @property
    def kind(self) -> DiagnosticKind:
        """Category of the decoding problem."""
    @property
    def offset(self) -> int:
        """Byte position in the input stream."""
    @property
    def byte(self) -> int | None:
        """Offending byte, if the problem involves a particular byte."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class DiagnosticKind(Enum):
    """Classify malformed, interrupted, oversized or incomplete messages."""

    UnexpectedData = ...
    UndefinedStatus = ...
    UnexpectedEnd = ...
    InterruptedMessage = ...
    InterruptedSysEx = ...
    SysExTooLarge = ...
    TruncatedMessage = ...
    TruncatedSysEx = ...
