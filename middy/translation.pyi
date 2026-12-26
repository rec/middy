"""Translate between MIDI 1 and MIDI 2. Check the status before using the
result, especially when the destination has fewer bits of precision.
The translator cannot infer earlier bank, selector, routing or profile state.
"""

from enum import Enum

from .messages import Message

class TranslationStatus(Enum):
    """Distinguish exact and quantized results from unsupported conversions
    or those needing more context.
    """

    Exact = ...
    Quantized = ...
    Unsupported = ...
    ProfileDependent = ...
    ContextRequired = ...

class Translation:
    """Outcome of translating one message, including any resulting messages."""
    @property
    def status(self) -> TranslationStatus:
        """Precision of the result or the obstacle to conversion."""
    @property
    def reason(self) -> str:
        """Explanation of the reported outcome."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def converted(self) -> bool:
        """Whether the translation produced a usable result."""
    @property
    def messages(self) -> list[Message]:
        """Messages in transmission order."""

def to_midi1(message: Message, *, allow_loss: bool = False) -> Translation:
    """Translate to MIDI 1. Enable loss explicitly to permit quantization."""

def to_midi2(message: Message, *, group: int) -> Translation:
    """Translate to MIDI 2 in the specified UMP group."""

def scale_up(*, value: int, source_bits: int, destination_bits: int) -> int:
    """Expand an unsigned MIDI value with exact integer Min-Center-Max
    scaling from M2-115-U 1.0.2.
    """
