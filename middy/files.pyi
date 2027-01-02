"""Detect input formats from file contents and select output formats from
filenames. SYX output keeps MIDI 1 SysEx messages and discards timing and
other traffic. It rejects UMP SysEx7 and SysEx8 packets, recorded gaps
and discontinuities.
Use .mid or .midi for Standard MIDI Files, .clip or .midi2 for clips,
.syx for SysEx and .middy for archives.

`payload_limit` bounds each variable-length payload in bytes. For a Standard
MIDI File, this includes the entire header payload, including its six required
bytes. Archive writers require at least 15 bytes for the trailer.
Fixed-size UMP packets in MIDI Clip files are exempt.
"""

from collections.abc import Iterable, Iterator
from os import PathLike
from types import TracebackType
from typing import BinaryIO, Final, Literal

from . import archive, clip, events, messages, smf

DEFAULT_PAYLOAD_LIMIT: Final[int]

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
    payload_limit: int | str = DEFAULT_PAYLOAD_LIMIT,
    descriptor_limit: int = archive.DEFAULT_DESCRIPTOR_LIMIT,
) -> None:
    """Write records to a path. Overwrite replaces it after successful
    completion. A SYX backup needs at least one MIDI 1 SysEx message and
    rejects UMP SysEx packets.

    Choose the format with the filename extension. Use .mid for a Standard
    MIDI File, .clip for a MIDI Clip, .syx for System Exclusive messages or
    .middy for an archive.

    >>> import middy as md

    >>> request = md.SysEx(bytes.fromhex('7E 7F 06 01'))
    >>> md.write([request], 'request.syx')
    >>> with md.Reader('request.syx') as reader:
    ...     md.write(reader, 'copy.syx')

    An existing destination is protected unless you enable overwrite.
    Use Writer to append records one at a time as they arrive.

    Keyword arguments

        overwrite
            Whether to permit replacing an existing destination.
        payload_limit
            Maximum size of one payload in bytes.
        descriptor_limit
            Maximum number of retained stream and clock descriptors.
    """
    ...

class Reader:
    """Choose ordinary, merged or timed iteration before reading.

    In Python, all views share one cursor. Closing the reader invalidates its
    views and leaves borrowed streams open.

    Keyword arguments

        payload_limit
            Maximum size of one payload in bytes.
        descriptor_limit
            Maximum number of retained stream and clock descriptors.
        preserve_unknown
            Preserve unknown archive records or unknown and undecodable
            complete UMP packets as opaque data. Timed Clip messages retain
            these packets.
    """
    def __init__(
        self,
        source: str | PathLike[str] | BinaryIO,
        *,
        payload_limit: int | str = DEFAULT_PAYLOAD_LIMIT,
        descriptor_limit: int = archive.DEFAULT_DESCRIPTOR_LIMIT,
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

        Use merged() to edit events at their original ticks. Use timed() for
        playback. Both consume the reader, so choose the view before iteration.

        Keyword arguments

            sequence
                Select a sequence by its zero-based track number in a format 2
                MIDI file.
            track_limit
                Maximum number of tracks to merge.
            buffer_limit
                Maximum memory for merging, in bytes or as a size expression.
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

        With `preserve_unknown` enabled, complete unknown or undecodable UMP packets
        keep their words when the timed view assigns a timestamp.

        >>> import middy as md

        >>> header = md.smf.Header(format=0, tracks=1, division=480)
        >>> events = [
        ...     md.smf.Event(track=0, tick=0, record=md.NoteOn('C4', channel=1)),
        ...     md.smf.Event(track=0, tick=480, record=md.NoteOff('C4', channel=1)),
        ...     md.smf.Event(track=0, tick=480, record=md.smf.Meta(kind=47, data=b'')),
        ... ]
        >>> md.write([header, *events], 'song.mid')
        >>> with md.Reader('song.mid') as reader, md.testing.Output() as output:
        ...     report = output.send(reader.timed(stream='song'))
        ...     assert report.sent_events == 2

        Keyword arguments

            stream
                Identifier linking observations from the same source.
            sequence
                Select a sequence by its zero-based track number in a format 2
                MIDI file.
            track_limit
                Maximum number of tracks to merge.
            buffer_limit
                Maximum memory for merging, in bytes or as a size expression.
            include_configuration
                Include configuration messages that precede the clip sequence.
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

    >>> import middy as md

    >>> title = md.archive.Metadata(key='title', data=b'Sound check')
    >>> with md.Writer('check.middy') as writer:
    ...     writer.write(title)

    Keyword arguments

        format
            File extension without the dot. Defaults to middy for streams
            and is inferred from paths.
        overwrite
            Whether to permit replacing an existing destination.
        payload_limit
            Maximum size of one payload in bytes.
        descriptor_limit
            Maximum number of retained stream and clock descriptors.
    """
    def __init__(
        self,
        destination: str | PathLike[str] | BinaryIO,
        *,
        format: Literal["mid", "midi", "syx", "middy", "clip", "midi2"] | None = None,
        overwrite: bool = False,
        payload_limit: int | str = DEFAULT_PAYLOAD_LIMIT,
        descriptor_limit: int = archive.DEFAULT_DESCRIPTOR_LIMIT,
    ) -> None: ...
    def write(self, record: _Record) -> None:
        """Append one record in the selected output format."""
    def finish(self, *, complete: bool = True, reason: str = "") -> None:
        """Finalize the file and record completion status where supported.

        Keyword arguments

            complete
                Whether processing reached a successful end.
            reason
                Explanation of the reported outcome.
        """
    def __enter__(self) -> Writer: ...
    def __exit__(
        self,
        kind: type[BaseException] | None,
        error: BaseException | None,
        traceback: TracebackType | None,
    ) -> None: ...
