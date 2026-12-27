"""Detect input formats from file contents and select output formats from
filenames. SYX output keeps SysEx messages, discards timing and other
traffic and rejects recorded gaps and discontinuities.
Use .mid or .midi for Standard MIDI Files, .clip or .midi2 for clips,
.syx for SysEx and .middy for archives.
"""

from collections.abc import Iterable, Iterator
from os import PathLike
from types import TracebackType
from typing import BinaryIO, Literal

from . import archive, clip, events, messages, smf

type _Record = (
    events.Clock
    | archive.Stream
    | messages.Message
    | archive.Gap
    | archive.Metadata
    | archive.Discontinuity
    | archive.Opaque
    | smf.Header
    | smf.Event
    | clip.Entry
)

def write(
    records: Iterable[_Record],
    filename: str | PathLike[str],
    overwrite: bool = False,
    *,
    payload_limit: int | str = 1_048_576,
    descriptor_limit: int = 4_096,
) -> None:
    """Write records to a path. Overwrite replaces it after successful
    completion. A SYX backup needs at least one SysEx message.
    """
    ...

class Reader:
    """Choose ordinary, merged or timed iteration before reading.

    In Python, all views share one cursor. Closing the reader invalidates its
    views and leaves borrowed streams open.
    """
    def __init__(
        self,
        source: str | PathLike[str] | BinaryIO,
        *,
        payload_limit: int | str = 1_048_576,
        descriptor_limit: int = 4_096,
        preserve_unknown: bool = False,
    ) -> None: ...
    def __iter__(self) -> Iterator[_Record]: ...
    def __next__(self) -> _Record: ...
    def merged(
        self,
        *,
        sequence: int | None = None,
        track_limit: int = 128,
        buffer_limit: int | str = 8_388_608,
    ) -> MergedEvents:
        """Select stable tick and track order before reading. Merging needs a
        seekable source and buffers one event per track.
        """
    def timed(
        self,
        *,
        stream: str,
        sequence: int | None = None,
        track_limit: int = 128,
        buffer_limit: int | str = 8_388_608,
        include_configuration: bool = False,
    ) -> TimedMessages:
        """Resolve file timing without waiting in real time. SMF merging requires
        seeking. Clip configuration is included only on request.
        """
    def __enter__(self) -> Reader: ...
    def __exit__(
        self,
        kind: type[BaseException] | None,
        error: BaseException | None,
        traceback: TracebackType | None,
    ) -> None: ...
    def close(self) -> None:
        """Release owned resources. Borrowed streams remain open."""
    @property
    def complete(self) -> bool:
        """Whether processing reached a successful end."""
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""

class MergedEvents:
    """A single chronological view of Standard MIDI File tracks."""
    @property
    def header(self) -> smf.Header:
        """Standard MIDI File header when the source has one."""
    @property
    def complete(self) -> bool:
        """Whether processing reached a successful end."""
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""
    def __iter__(self) -> Iterator[smf.Event]: ...
    def __next__(self) -> smf.Event: ...

class TimedMessages:
    """Messages and diagnostics with timing resolved against a common clock."""
    @property
    def header(self) -> smf.Header | None:
        """Standard MIDI File header when the source has one."""
    @property
    def clock(self) -> events.Clock:
        """Clock that defines the origin and units of the timestamps."""
    @property
    def origin(self) -> events.Timestamp:
        """Timestamp used as the zero point for relative times."""
    @property
    def complete(self) -> bool:
        """Whether processing reached a successful end."""
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""
    def __iter__(self) -> Iterator[events.InputItem]: ...
    def __next__(self) -> events.InputItem: ...

class Writer:
    """Write records incrementally. Overwriting an existing path replaces it
    immediately. Use the module's write function to defer replacement until
    the whole file has been written successfully.
    Call finish to validate completion and report final write errors.
    """
    def __init__(
        self,
        destination: str | PathLike[str] | BinaryIO,
        *,
        format: Literal["mid", "midi", "syx", "middy", "clip", "midi2"] | None = None,
        overwrite: bool = False,
        payload_limit: int | str = 1_048_576,
        descriptor_limit: int = 4_096,
    ) -> None: ...
    def write(self, record: _Record) -> None:
        """Append one record in the selected output format."""
    def finish(self, *, complete: bool = True, reason: str = "") -> None:
        """Finalize the file and record completion status where supported."""
    def __enter__(self) -> Writer: ...
    def __exit__(
        self,
        kind: type[BaseException] | None,
        error: BaseException | None,
        traceback: TracebackType | None,
    ) -> None: ...
