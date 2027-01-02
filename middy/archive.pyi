"""Preserve MIDI messages, clocks, stream declarations and gaps in a middy
archive. Check the completion status before treating a capture as complete.
Archive version 2 uses big-endian fields and CRC-32/ISO-HDLC frames.
"""

from collections.abc import Iterator
from os import PathLike
from typing import BinaryIO, Final

from . import events, files, messages, metrics

DEFAULT_DESCRIPTOR_LIMIT: Final[int]

class Stream:
    """Declare a source by identifier, label and optional clock identity.

    Keyword arguments

        id
            Stream identifier referenced by subsequent records.
        label
            Human-readable stream description.
        clock_identity
            Identifier of the clock used by this stream, when known.
    """
    def __init__(
        self, *, id: str, label: str, clock_identity: str | None = None
    ) -> None: ...
    @property
    def id(self) -> str:
        """Stream identifier referenced by subsequent records."""
    @property
    def label(self) -> str:
        """Human-readable stream description."""
    @property
    def clock_identity(self) -> str | None:
        """Identifier of the clock used by this stream, when known."""
    def replace(self, **changes: object) -> Stream:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Gap:
    """Record known loss from one stream and its cause.

    Keyword arguments

        stream
            Identifier linking observations from the same source.
        lost
            Number of missing items reported by the source.
        reason
            Explanation of the reported outcome.
    """
    def __init__(self, *, stream: str, lost: int, reason: str) -> None: ...
    @property
    def stream(self) -> str:
        """Identifier linking observations from the same source."""
    @property
    def lost(self) -> int:
        """Number of missing items reported by the source."""
    @property
    def reason(self) -> str:
        """Explanation of the reported outcome."""
    def replace(self, **changes: object) -> Gap:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Discontinuity:
    """Mark a break in stream history without claiming an exact loss count.

    Keyword arguments

        stream
            Identifier linking observations from the same source.
        reason
            Explanation of the reported outcome.
    """
    def __init__(self, *, stream: str, reason: str) -> None: ...
    @property
    def stream(self) -> str:
        """Identifier linking observations from the same source."""
    @property
    def reason(self) -> str:
        """Explanation of the reported outcome."""
    def replace(self, **changes: object) -> Discontinuity:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Metadata:
    """Named bytes associated with an archive, stream or timestamp.

    Keyword arguments

        key
            Name identifying the metadata payload.
        data
            Payload bytes in transmission order.
        stream
            Identifier linking observations from the same source.
        timestamp
            Time of the event on its source clock, when known.
    """
    def __init__(
        self,
        *,
        key: str,
        data: bytes | bytearray | memoryview,
        stream: str | None = None,
        timestamp: events.Timestamp | None = None,
    ) -> None: ...
    @property
    def key(self) -> str:
        """Name identifying the metadata payload."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    @property
    def stream(self) -> str | None:
        """Identifier linking observations from the same source."""
    @property
    def timestamp(self) -> events.Timestamp | None:
        """Time of the event on its source clock, when known."""
    def replace(self, **changes: object) -> Metadata:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Opaque:
    """Unrecognized record retained for a lossless round trip.

    Keyword arguments

        kind
            Numeric record tag preserved from the archive.
        data
            Payload bytes in transmission order.
    """
    def __init__(self, *, kind: int, data: bytes | bytearray | memoryview) -> None: ...
    @property
    def kind(self) -> int:
        """Numeric record tag preserved from the archive."""
    @property
    def data(self) -> bytes:
        """Payload bytes in transmission order."""
    def replace(self, **changes: object) -> Opaque:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Reader:
    """Read records in file order and verify how the capture ended.

    >>> import middy as md

    >>> title = md.archive.Metadata(key='title', data=b'Rehearsal')
    >>> md.write([title], 'take.middy')
    >>> with md.archive.Reader('take.middy') as reader:
    ...     assert list(reader) == [title]
    ...     assert reader.complete

    Keyword arguments

        payload_limit
            Maximum size of one payload in bytes.
        descriptor_limit
            Maximum number of retained stream and clock descriptors.
        preserve_unknown
            Whether to keep unknown records as opaque data.
    """
    def __init__(
        self,
        source: str | PathLike[str] | BinaryIO,
        *,
        payload_limit: int | str = files.DEFAULT_PAYLOAD_LIMIT,
        descriptor_limit: int = DEFAULT_DESCRIPTOR_LIMIT,
        preserve_unknown: bool = False,
    ) -> None: ...
    def __enter__(self) -> Reader: ...
    def __exit__(self, kind: object, error: object, traceback: object) -> None: ...
    def close(self) -> None:
        """Release owned resources. Borrowed streams remain open."""
    def __iter__(
        self,
    ) -> Iterator[
        events.Clock
        | Stream
        | messages.Message
        | Gap
        | Metadata
        | Discontinuity
        | Opaque
    ]: ...
    def __next__(
        self,
    ) -> (
        events.Clock
        | Stream
        | messages.Message
        | Gap
        | Metadata
        | Discontinuity
        | Opaque
    ): ...
    @property
    def complete(self) -> bool:
        """Whether processing reached a successful end."""
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""

class Writer:
    """Write archive records in order, declaring clocks and streams before
    use. The payload limit must allow at least 15 bytes for the trailer.

    Keyword arguments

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
        overwrite: bool = False,
        payload_limit: int | str = files.DEFAULT_PAYLOAD_LIMIT,
        descriptor_limit: int = DEFAULT_DESCRIPTOR_LIMIT,
    ) -> None: ...
    def write(
        self,
        record: events.Clock
        | Stream
        | messages.Message
        | Gap
        | Metadata
        | Discontinuity
        | Opaque,
    ) -> None:
        """Append one record to the archive."""
    def finish(self, *, complete: bool = True, reason: str = "") -> None:
        """Write the completion status and failure reason. Allow 15 bytes plus
        the UTF-8 length of the reason. If the reason exceeds the available
        space, retry with a shorter reason. After rejecting a record, an
        intact stream can still take an incomplete trailer.

        Keyword arguments

            complete
                Whether processing reached a successful end.
            reason
                Explanation of the reported outcome.
        """

class RecordingReport:
    """Capture status, record counts and optional pressure measurements."""
    @property
    def pressure(self) -> metrics.Pressure | None:
        """Queue admission and peak usage when metrics are enabled."""
    @property
    def complete(self) -> bool:
        """Whether processing reached a successful end."""
    @property
    def records(self) -> int:
        """Number of records retained in memory or written to the file, including
        declarations and any port metadata added by the archive writer.
        """
    @property
    def gap_records(self) -> int:
        """Count of gap records, independent of how many items each gap
        represents.
        """
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""

class Recorder:
    """Capture to memory or disk. Record and byte limits bound retained
    memory records or queued file records.

    Use Input.start_recording() to record directly from a port. Use a
    Recorder when your application supplies the records. Call stop() to
    finish the recording and inspect the report before using the result.
    File recording requires a payload limit of at least 15 bytes for the trailer.
    The report keeps the full failure reason. The trailer stores as many complete
    UTF-8 characters as fit in the remaining bytes.

    Keyword arguments

        destination
            Path for the recording. Omit it to keep records in memory.
        clock
            Clock that defines the origin and units of the timestamps.
        stream
            Identifier linking observations from the same source.
        label
            Human-readable stream description.
        best_effort
            Allow gaps in the recording if the writer falls behind.
        overwrite
            Whether to permit replacing an existing destination.
        payload_limit
            Maximum size of one payload in bytes.
        descriptor_limit
            Maximum number of retained stream and clock descriptors.
        record_limit
            Maximum number of records in memory or waiting to be written.
        byte_limit
            Byte budget for the operation.
        metrics
            Collect additional timing and resource measurements.
    """
    def take_records(
        self,
    ) -> (
        list[
            events.Clock
            | Stream
            | messages.Message
            | Gap
            | Discontinuity
            | Metadata
            | Opaque
        ]
        | None
    ):
        """Transfer the stopped memory capture once."""
        ...
    @property
    def records(
        self,
    ) -> (
        list[
            events.Clock
            | Stream
            | messages.Message
            | Gap
            | Discontinuity
            | Metadata
            | Opaque
        ]
        | None
    ):
        """Captured records after stopping a memory recorder, absent otherwise."""
        ...
    @property
    def pressure(self) -> metrics.Pressure | None:
        """Queue admission and peak usage when metrics are enabled."""
    def __init__(
        self,
        destination: str | PathLike[str] | None = None,
        *,
        clock: events.Clock,
        stream: str,
        label: str = "",
        best_effort: bool = False,
        overwrite: bool = False,
        payload_limit: int | str = files.DEFAULT_PAYLOAD_LIMIT,
        descriptor_limit: int = DEFAULT_DESCRIPTOR_LIMIT,
        record_limit: int = 128,
        byte_limit: int | str = 8_388_608,
        metrics: bool = False,
    ) -> None: ...
    @staticmethod
    def _for_input(
        destination: str | PathLike[str] | None,
        *,
        clock: events.Clock,
        stream: str,
        label: str,
        best_effort: bool,
        overwrite: bool,
        payload_limit: int | str,
        descriptor_limit: int,
        record_limit: int,
        byte_limit: int | str,
        metrics: bool,
    ) -> Recorder: ...
    def _record_item(self, item: object) -> None: ...
    def record(
        self,
        record: events.Clock
        | Stream
        | messages.Message
        | events.StreamDiagnostic
        | Gap
        | Discontinuity
        | Metadata
        | Opaque,
    ) -> bool:
        """Offer one item and report whether the recorder accepted it. Declare
        each stream and clock before its first use, including child streams.
        File writes run in the background. Check the report from stop for
        errors.
        """
    def fail(self, reason: str) -> None:
        """Mark the recording incomplete. The report keeps the full reason. A
        memory recorder appends a Discontinuity for the first declared stream
        only if it fits the record, byte and payload limits.
        """
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""
    def stop(self, *, timeout: float | str = 5.0) -> RecordingReport:
        """Stop accepting input and return the final recording report.

        Keyword arguments

            timeout
                Maximum wait in seconds or a time expression such as '500 ms'.
        """
