"""Read and write MIDI Clip 1.0 files. The packet stream includes clock
and configuration messages explicitly.
"""

from collections.abc import Iterator
from os import PathLike
from typing import BinaryIO

from . import events
from .messages import Message

class Entry:
    """One clip message with its sequence location and tick when known."""
    def __init__(
        self, *, tick: int | str | None, in_sequence: bool, message: Message
    ) -> None: ...
    @property
    def tick(self) -> int | None:
        """Position in clip ticks when a position is defined."""
    @property
    def in_sequence(self) -> bool:
        """Whether this message belongs to the clip sequence."""
    @property
    def message(self) -> Message:
        """Message carried by the entry."""

class Reader:
    """Iterate over clip entries in file order."""
    def __init__(
        self, source: str | PathLike[str] | BinaryIO, *, preserve_unknown: bool = False
    ) -> None: ...
    def __enter__(self) -> Reader: ...
    def __exit__(self, kind: object, error: object, traceback: object) -> None: ...
    def close(self) -> None:
        """Release owned resources. Borrowed streams remain open."""
    def __iter__(self) -> Iterator[Entry]: ...
    def __next__(self) -> Entry: ...

class Writer:
    """Write a clip from an ordered sequence of UMP messages."""
    def __init__(
        self, destination: str | PathLike[str] | BinaryIO, *, overwrite: bool = False
    ) -> None: ...
    def write(self, message: Message) -> None:
        """Append one message, including any explicit timing or configuration
        packet.
        """
    def finish(self) -> None:
        """Finish the stream and check for incomplete data."""

class Timeline:
    """Convert clip timing into timestamped input items, optionally including
    configuration.
    """
    def __init__(self, *, stream: str, include_configuration: bool = False) -> None: ...
    @property
    def clock(self) -> events.Clock | None:
        """Clock that defines the origin and units of the timestamps."""
    @property
    def origin(self) -> events.Timestamp | None:
        """Timestamp used as the zero point for relative times."""
    def feed(self, entry: Entry) -> list[events.InputItem]:
        """Advance the timeline by one entry and return the resulting input
        items.
        """
    def finish(self) -> list[events.InputItem]:
        """End the timeline and return any remaining input items."""
