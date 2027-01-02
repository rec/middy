"""Discover ports, receive messages or raw packets and send timed sequences.
Choose a backend and wire encoding before opening a connection.
"""

from abc import abstractmethod
from collections.abc import Callable, Generator, Iterable, Iterator
from os import PathLike
from pathlib import Path
from types import TracebackType
from typing import ClassVar, Final, Literal, Self, overload

from . import archive, events, files, messages, metrics, routing
from ._resource import ResourceModel

__version__: str
DEFAULT_SEQUENCE_EVENT_LIMIT: Final[int]
DEFAULT_SEQUENCE_BYTE_LIMIT: Final[int]

def set_scan_interval(interval: float | str) -> None:
    """Set the shared discovery interval for current and future clients. The
    default is 100 milliseconds.
    """

def scan_status() -> list[ScanStatus]:
    """Return the most recent discovery status for each active scanner."""

class ScanStatus:
    """Status of a backend scan in one direction, including worker details."""
    @property
    def backend(self) -> Backend:
        """MIDI implementation used to communicate with the operating system."""
    @property
    def input(self) -> bool:
        """Whether the scan looks for sources of incoming MIDI."""
    @property
    def last_success_age(self) -> float | None:
        """Time since the last successful scan, if any."""
    @property
    def error(self) -> str | None:
        """Most recent scan error, if any."""
    @property
    def worker_program(self) -> Path | None:
        """Executable used by the scanner's worker, if configured."""
    @property
    def worker_args(self) -> list[str] | None:
        """Command-line arguments for the scanner's worker."""
    @property
    def worker_timeout(self) -> float | None:
        """Maximum wait for a worker scan."""

class Encoding:
    """Choose MIDI 1 byte streams or Universal MIDI Packets."""

    Midi1Bytes: ClassVar[Encoding]
    Ump: ClassVar[Encoding]

class Backend:
    """Native MIDI implementation available on a target platform."""

    CoreMidi: ClassVar[Backend]
    CoreMidiUmp: ClassVar[Backend]
    AlsaSeq: ClassVar[Backend]
    AlsaSeqUmp: ClassVar[Backend]
    AlsaRaw: ClassVar[Backend]
    AlsaRawUmp: ClassVar[Backend]
    WinMm: ClassVar[Backend]
    WindowsMidiServices: ClassVar[Backend]

class TimestampMode:
    """Select the time base for incoming packet timestamps."""

    Absolute: ClassVar[TimestampMode]
    Off: ClassVar[TimestampMode]

class UmpWords:
    """Raw 32-bit words for transport. A send requires one or more complete
    Universal MIDI Packets, each one to four words long. Use ump.decode
    for exactly one packet.

    Keyword arguments

        words
            Packet words in transmission order.
    """
    def __init__(self, *, words: list[int] | tuple[int, ...]) -> None: ...
    @property
    def words(self) -> tuple[int, ...]:
        """Packet words in transmission order."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

def compiled_backends() -> list[Backend]:
    """List the backends included in this build without checking drivers,
    services or devices.
    """

class MidiError(RuntimeError):
    """A native MIDI operation failed."""

class CapabilityError(MidiError):
    """The requested transport capability is unavailable."""

class InitError(MidiError):
    """The MIDI backend could not initialize."""

class PortInfoError(MidiError):
    """Port information could not be retrieved."""

class ConnectError(MidiError):
    """A MIDI connection could not be opened."""

class SendError(MidiError):
    """A MIDI message could not be sent."""

class BroadcastSendError(SendError):
    """Broadcast interrupted at one port. Check completed ports before
    retrying.
    """
    def __init__(
        self,
        message: str,
        completed_ports: list[events.PortInfo],
        failed_port: events.PortInfo,
        total_ports: int,
    ) -> None: ...
    @property
    def completed_ports(self) -> list[events.PortInfo]:
        """Ports reached before the failed broadcast send."""
    @property
    def failed_port(self) -> events.PortInfo:
        """Port where the broadcast stopped."""
    @property
    def total_ports(self) -> int:
        """Number of destinations selected for the broadcast."""

class CompoundSendError(SendError):
    """A compound send failed. Some component messages may have reached the
    device.
    """
    def __init__(
        self, message: str, completed_messages: int | None, total_messages: int
    ) -> None: ...
    @property
    def completed_messages(self) -> int | None:
        """Number of component sends known to have succeeded, when available."""
    @property
    def total_messages(self) -> int:
        """Number of component messages in the original send."""

class StateError(MidiError):
    """MIDI ownership state prevents this operation."""

class CallbackThreadError(MidiError):
    """A blocking MIDI operation was attempted from a callback."""

class NativePanicError(MidiError):
    """A recoverable native MIDI panic occurred."""

class ResourceError(MidiError):
    """MIDI lifecycle resources could not be allocated."""

class WorkerError(MidiError):
    """The MIDI worker exited or communication failed."""

class NoteRangeError(MidiError, ValueError):
    """A transposition in fail mode would move a note outside the selected
    range.
    """
    @property
    def number(self) -> int:
        """Requested MIDI number before applying the range policy."""
    @property
    def min(self) -> int:
        """Lowest permitted note number."""
    @property
    def max(self) -> int:
        """Highest permitted note number."""

class WorkerTimeoutError(MidiError, TimeoutError):
    """A MIDI worker operation exceeded its deadline."""

class Port:
    """One endpoint from a discovery snapshot. It does not keep its client
    alive.
    """
    @property
    def name(self) -> str:
        """Port name with invalid UTF-8 replaced. Names need not be unique or
        Unicode-normalized.
        """
    @property
    def backend(self) -> Backend:
        """MIDI implementation used to communicate with the operating system."""
    @property
    def backend_id(self) -> int:
        """Backend identifier. It need not be unique or persistent."""
    @staticmethod
    def _from_wire(
        owner: str,
        snapshot: int,
        index: int,
        name: str,
        backend: Backend,
        backend_id: int,
        input: bool,
    ) -> Port: ...
    def __eq__(self, other: object) -> bool: ...
    __hash__: ClassVar[None]

type _Record = (
    events.Clock
    | archive.Stream
    | messages.Message
    | archive.Gap
    | archive.Discontinuity
    | archive.Metadata
    | archive.Opaque
)

class Recording:
    """Captured records and final report. Iteration raises an I/O error after
    the retained records if capture is incomplete. Access records directly
    to recover the retained prefix.

    Keyword arguments

        records
            Records captured in memory, in arrival order.
        report
            Final status and counters for the capture.
    """

    records: list[_Record]
    report: archive.RecordingReport
    def __init__(
        self, *, records: list[_Record], report: archive.RecordingReport
    ) -> None: ...
    def __iter__(self) -> Iterator[_Record]: ...

class AttachedRecording:
    """Access to an attached recording's status and captured records."""
    @property
    def records(self) -> list[_Record] | None:
        """Records retained in memory after capture."""
    def take_records(self) -> list[_Record] | None:
        """Transfer ownership of the stopped memory capture once."""
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""
    @property
    def pressure(self) -> metrics.Pressure | None:
        """Admission statistics for the recorder when metrics are enabled."""

class Input[T = events.InputItem](ResourceModel):
    """Follow all inputs by default. Names match exactly, including case.
    Only * is a wildcard. It matches zero or more characters. A literal
    name must identify at most one port. A pattern follows every match.
    An empty list follows none. Empty strings are invalid. Unmatched patterns
    can match later arrivals. Use connect with a port from the current scan
    to select a single endpoint.

    Decoded iteration yields messages. Use batches to process ready messages
    together, items to include stream diagnostics, or receive to wait for one
    item with an optional timeout. These operations report
    terminal failures. If opening implicitly fails, the input retains the
    failure and closes. Create a new input to try again.
    Callbacks and attached recording share a bounded dispatcher. Raw input
    delivers packets and cannot filter channels or record decoded events.

    Read one item with a timeout. Use a context manager to close the input
    even if processing fails.

        >>> import middy as md
        >>> with md.Input() as source:
        ...     item = source.receive(timeout='500 ms')

    Use Input(raw=True) to work with packets. To keep messages and loss
    reports in order, iterate over source.items().

    Keyword arguments

        raw
            Deliver received packets before decoding them into messages.
        channel
            Channel selection for incoming messages. Diagnostics always
            pass.
        port
            Port selection patterns supplied when the connection was
            configured.
        encoding
            Wire representation. Defaults to Encoding.Midi1Bytes. Use
            Encoding.Ump for Universal MIDI Packets.
        backend
            MIDI implementation used to communicate with the operating
            system.
        timestamps
            Time base for incoming packets. Defaults to
            TimestampMode.Absolute.
        subprocess
            Whether a separate worker process owns the native transport.
        subprocess_worker
            Implementation selected for the worker process.
        subprocess_executable
            Explicit worker executable, if configured.
        timeout
            Worker operation timeout in seconds.
        receive_byte_limit
            Byte budget for incoming data.
        packet_limit
            Maximum queued raw packets.
        event_limit
            Maximum queued events after decoding and filtering.
        sysex_limit
            Maximum SysEx payload size in bytes.
    """

    raw: bool
    channel: int | tuple[int | None, ...] | None
    port: str | tuple[str, ...] | None
    packet_limit: int
    event_limit: int
    sysex_limit: int
    encoding: Encoding
    backend: Backend | None
    timestamps: TimestampMode
    subprocess: bool
    subprocess_worker: Literal["python", "rust"]
    subprocess_executable: str | None
    timeout: float
    receive_byte_limit: int

    @overload
    def __init__(
        self: Input[events.ReceivedPacket | events.StreamDiagnostic],
        *,
        raw: Literal[True],
        channel: None = None,
        port: str | Iterable[str] | None = None,
        encoding: Encoding = Encoding.Midi1Bytes,
        backend: Backend | None = None,
        timestamps: TimestampMode = TimestampMode.Absolute,
        subprocess: bool = False,
        subprocess_worker: Literal["python", "rust"] = "python",
        subprocess_executable: str | PathLike[str] | None = None,
        timeout: float | str = 5.0,
        receive_byte_limit: int | str = 8_388_608,
        packet_limit: int = 128,
        event_limit: int = 128,
        sysex_limit: int | str = 1_048_576,
    ) -> None: ...
    @overload
    def __init__(
        self: Input[events.InputItem],
        *,
        raw: Literal[False] = False,
        channel: int | Iterable[int | None] | None = None,
        port: str | Iterable[str] | None = None,
        encoding: Encoding = Encoding.Midi1Bytes,
        backend: Backend | None = None,
        timestamps: TimestampMode = TimestampMode.Absolute,
        subprocess: bool = False,
        subprocess_worker: Literal["python", "rust"] = "python",
        subprocess_executable: str | PathLike[str] | None = None,
        timeout: float | str = 5.0,
        receive_byte_limit: int | str = 8_388_608,
        packet_limit: int = 128,
        event_limit: int = 128,
        sysex_limit: int | str = 1_048_576,
    ) -> None: ...
    @overload
    def __init__(
        self: Input[events.InputItem | events.ReceivedPacket],
        *,
        raw: bool,
        channel: int | Iterable[int | None] | None = None,
        port: str | Iterable[str] | None = None,
        encoding: Encoding = Encoding.Midi1Bytes,
        backend: Backend | None = None,
        timestamps: TimestampMode = TimestampMode.Absolute,
        subprocess: bool = False,
        subprocess_worker: Literal["python", "rust"] = "python",
        subprocess_executable: str | PathLike[str] | None = None,
        timeout: float | str = 5.0,
        receive_byte_limit: int | str = 8_388_608,
        packet_limit: int = 128,
        event_limit: int = 128,
        sysex_limit: int | str = 1_048_576,
    ) -> None: ...
    def record(
        self: Input[events.InputItem],
        duration: float | str,
    ) -> Recording:
        """Record to memory for the given duration, then close the input and
        drain accepted packets.

        Record a ten-second take and save it.

            >>> import middy as md
            >>> take = md.Input().record('10 seconds')
            >>> md.write(take, 'take.middy')

        Returns

            A Recording. Check its report before replaying or saving the take.
            Access records directly to inspect a partial capture.

        Raises

            StateError
                Recording requires decoded input without a callback.

        See also

            Input.start_recording, Input.stop_recording, write

        The 65,536-record and 8 MiB limits include clock and stream declarations.
        Receive failures become discontinuities.
        """
    def ports(self) -> list[Port]:
        """Scan for available ports. A new scan invalidates this client's older
        snapshots.

        Use the same client to scan and connect. Choose a port by its name
        and pass the port object to connect().
        """
    def connect(
        self, port: Port, callback: Callable[[T], object] | None = None
    ) -> Input[T]:
        """Open one endpoint from the client's port snapshot.

        Use a port returned by this client's most recent call to ports().
        To follow ports as they appear, configure a name pattern and call open().

        Keyword arguments

            callback
                Function called for each input item. Omit to read from the queue
                yourself.
        """
    def open(self, callback: Callable[[T], object] | None = None) -> Input[T]:
        """Start following inputs that match the configured port patterns.

        Omit the callback to use receive() or iterate over the input. If you
        provide a callback, return promptly. Slow callbacks delay later items.
        Close the input from the controlling thread.

        Keyword arguments

            callback
                Function called for each input item. Omit to read from the queue
                yourself.
        """
    def create_virtual(
        self, name: str, callback: Callable[[T], object] | None = None
    ) -> Input[T]:
        """Create a named virtual endpoint on a backend that supports it.

        Keyword arguments

            callback
                Function called for each input item. Omit to read from the queue
                yourself.
        """
    def __enter__(self) -> Input[T]: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None: ...
    @overload
    def __iter__(
        self: Input[events.ReceivedPacket | events.StreamDiagnostic],
    ) -> Iterator[events.ReceivedPacket]: ...
    @overload
    def __iter__(
        self: Input[events.InputItem],
    ) -> Iterator[messages.Message]: ...
    @overload
    def __iter__(self) -> Iterator[messages.Message | events.ReceivedPacket]: ...
    @overload
    def batches(
        self: Input[events.ReceivedPacket | events.StreamDiagnostic],
        max_items: int = 128,
    ) -> Iterator[list[events.ReceivedPacket]]:
        """Wait for the first message or raw packet, then group it with further
        items already available.

        Each batch is nonempty. Like ordinary iteration, batching skips stream
        diagnostics. Queued messages precede a terminal failure. A batch iterator
        borrows the input. Breaking out of the loop leaves it open.

        Keyword arguments

            max_items
                Positive maximum number of messages or packets per batch. The
                default is 128.
        """
    @overload
    def batches(
        self: Input[events.InputItem], max_items: int = 128
    ) -> Iterator[list[messages.Message]]:
        """Wait for the first message or raw packet, then group it with further
        items already available.

        Each batch is nonempty. Like ordinary iteration, batching skips stream
        diagnostics. Queued messages precede a terminal failure. A batch iterator
        borrows the input. Breaking out of the loop leaves it open.

        Keyword arguments

            max_items
                Positive maximum number of messages or packets per batch. The
                default is 128.
        """
    @overload
    def batches(
        self, max_items: int = 128
    ) -> Iterator[list[messages.Message] | list[events.ReceivedPacket]]:
        """Wait for the first message or raw packet, then group it with further
        items already available.

        Each batch is nonempty. Like ordinary iteration, batching skips stream
        diagnostics. Queued messages precede a terminal failure. A batch iterator
        borrows the input. Breaking out of the loop leaves it open.

        Keyword arguments

            max_items
                Positive maximum number of messages or packets per batch. The
                default is 128.
        """
    def items(self) -> Generator[T]:
        """Yield messages or raw packets and stream diagnostics, raising on
        terminal failure.
        """
    @property
    def stream(self) -> str:
        """Stable identifier for this input and its child streams. You can use it
        to configure routes before opening any MIDI ports.
        """
    @property
    def clock(self) -> events.Clock:
        """Clock used for incoming timestamps. Reading the clock opens the input
        if necessary.
        """
    @property
    def closed(self) -> bool:
        """Whether the resource has been closed."""
    @property
    def dropped_packets(self) -> int:
        """Number of packets lost before delivery."""
    @property
    def last_packet_time(self) -> float | None:
        """Most recent packet arrival in the application process, before
        filtering and delivery. With subprocess isolation, this measures
        arrival from the worker.
        """
    @property
    def failure(self) -> BaseException | None:
        """Terminal input error, including a failed worker during port discovery.
        Remains available after close.
        """
    @property
    def recording_report(self) -> archive.RecordingReport | None:
        """Final status of the attached recording, when available."""
    def forward_to(
        self: Input[events.InputItem],
        output: PlaybackOutput,
        *,
        channel: int | None = None,
        to_channel: int | None = None,
        group: int | None = None,
        to_group: int | None = None,
        include_system: bool | None = None,
        reconnect_window: float | str = 0.5,
        duration: float | str | None = None,
        cancel: events.Cancellation | None = None,
        transform: Callable[
            [messages.Message],
            messages.Message | Iterable[messages.Message | None] | None,
        ]
        | None = None,
        pair_notes: bool = True,
    ) -> routing.Report:
        """Forward decoded messages to one output with the same encoding and
        return a routing report. Both connections remain yours to close.

        By default, forward everything. Selecting a channel excludes messages
        without a channel, such as MIDI Clock and SysEx. Set include_system
        explicitly to override this rule. Group selection still applies.
        Remapping happens after selection. Supply a duration or cancellation
        token to stop forwarding. For multiple destinations, use routing.run.

        On a followed input disconnect, release its held notes and pedals where
        possible, then resume receiving from matching ports when they return.
        For followed outputs, keep unsent channel messages for up to 500 ms by
        default. The report counts replayed and dropped deliveries and the
        outcomes of synthesized releases. Forwarding uses its own window and
        report, independent of the output's immediate send buffer.

        With a transform, matched releases bypass the callback. A filtered
        press has no release. Unmatched releases go through the callback.
        If the callback fails or returns invalid data, forwarding attempts to
        release this run's notes and pedals and raises RoutingError with the
        original cause and a partial report.

        Keyword arguments

            channel
                MIDI channel from 1 to 16 when assigned.
            to_channel
                Replace the channel after filtering. Messages without a channel
                pass through unchanged when included.
            group
                UMP group from 1 to 16 when present. Ungrouped MIDI has no
                group.
            to_group
                Replace the UMP group after filtering.
            include_system
                Include messages without a channel. By default they pass unless
                you select a channel.
            reconnect_window
                How long to keep unsent channel messages for a followed output.
                Defaults to 0.5 seconds. Use zero to drop them immediately.
            duration
                How long to run, in seconds or as a time expression. Omit to run
                until stopped.
            cancel
                Pass a Cancellation object. Call its cancel() method to stop the
                operation.
            transform
                Called with each selected message before remapping. Return one
                decoded message, None to skip it, or up to 128 messages and None
                values in an iterable.
            pair_notes
                Remember the notes produced by each key press and release them
                automatically, oldest press first. Set False to handle releases
                in the transform.
        """
    def receive(
        self,
        *,
        timeout: float | str | None = None,
        cancel: events.Cancellation | None = None,
    ) -> T | None:
        """Wait for the next input item. Use a zero timeout to poll.

            >>> import middy as md
            >>> with md.Input() as source:
            ...     item = source.receive(timeout=0)

        Keyword arguments

            timeout
                Seconds or a time expression. Use 0 to poll or None to wait
                indefinitely.
            cancel
                Pass a Cancellation object. Call its cancel() method to stop the
                operation.

        Returns

            A message or diagnostic, or a packet in raw mode. A timeout
            returns None.

        Raises

            InterruptedError
                Cancellation was requested. The queued item remains available.

        See also

            Input.items, Input.open, Cancellation
        """
    def start_recording(
        self: Input[events.InputItem],
        destination: str | PathLike[str] | None = None,
        *,
        label: str = "",
        best_effort: bool = False,
        overwrite: bool = False,
        payload_limit: int | str = files.DEFAULT_PAYLOAD_LIMIT,
        descriptor_limit: int = archive.DEFAULT_DESCRIPTOR_LIMIT,
        record_limit: int = 128,
        byte_limit: int | str = 8_388_608,
        metrics: bool = False,
    ) -> AttachedRecording:
        """Record incoming messages independently of calls to receive().

        Save directly to an archive by passing a destination path.

            >>> import middy as md
            >>> with md.Input() as source:
            ...     recording = source.start_recording('take.middy')
            ...     item = source.receive(timeout='1 second')
            ...     report = source.stop_recording()

        Limits bound retained memory records or the background file queue.
        Best-effort writing, descriptor limits and overwrite apply to paths.

        Keyword arguments

            destination
                Path for the recording. Omit it to keep records in memory.
            label
                Human-readable label for the recorded stream.
            best_effort
                Permit capture to continue after losses that the archive can
                represent.
            overwrite
                Whether to permit replacing an existing destination.
            payload_limit
                Maximum size of one payload in bytes.
            descriptor_limit
                Maximum number of retained stream and clock descriptors.
            record_limit
                Maximum number of retained or queued recording records.
            byte_limit
                Byte budget for the operation.
            metrics
                Whether to collect additional measurements for this operation.

        Returns

            An AttachedRecording. For an in-memory capture, call take_records()
            on that object after stop_recording().

        Raises

            StateError
                Raw inputs cannot record decoded messages.

        See also

            Input.record, Input.stop_recording, AttachedRecording
        """
    def stop_recording(self, *, timeout: float | str = 5.0) -> archive.RecordingReport:
        """Finalize the attached recording and leave the input open. Include
        callbacks already admitted when stopping began. A zero timeout polls
        immediately. On timeout, retry to obtain the report for the same
        cutoff.

        Read the returned RecordingReport before using the capture. For an
        in-memory recording, retrieve the records from the AttachedRecording
        returned by start_recording().

        Keyword arguments

            timeout
                Maximum wait for pending input and the writer to finish, in
                seconds or as a time expression.
        """
    def close(self) -> None:
        """Close the connection and release its transport resources."""

class PlaybackOutput(ResourceModel, frozen=False):
    """Play MIDI through either a live Output or a testing.Output. Use
    PlaybackOutput when the caller chooses the destination and owns its
    lifetime. Only the live output selects ports. Only the test output
    lets you inspect captured packets.

    PlaybackOutput is an abstract base class. Construct Output or
    testing.Output and pass it to your playback function.

    Set md.bpm to a positive number or tempo expression, or None to
    restore 120 BPM. Set output.bpm to None to resume inheritance.
    Read output.bpm for the tempo of the next send.
    Read bpm_override for the tempo set on this output, or None if it
    inherits its tempo.
    When you supply a tempo expression, model_dump() preserves the original
    string so you can reconstruct the exact beat period. The bpm and
    bpm_override properties still report numeric tempos.

    >>> import middy as md

    >>> def play_c(output: md.PlaybackOutput) -> None:
    ...     output.send(md.TimedNote(0.5, 'C4'))

    >>> with md.testing.Output() as output:
    ...     play_c(output)
    ...     assert len(output.drain_packets()) == 2

    Keyword arguments

        encoding
            Wire representation. Defaults to Encoding.Midi1Bytes. Use
            Encoding.Ump for Universal MIDI Packets.
        channel
            MIDI channel from 1 to 16 when assigned.
        bpm
            Tempo in beats per minute for the next send. An output without
            its own tempo uses the global setting or 120 BPM.
        sequence_event_limit
            Maximum number of items allowed in a bounded playback sequence.
        sequence_byte_limit
            Byte budget for a playback sequence.
    """
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def bpm_override(self) -> int | float | None:
        """Read bpm_override for the tempo set on this output, or None if it
        inherits its tempo.
        """
    @property
    def bpm(self) -> int | float:
        """Tempo in beats per minute for the next send. An output without its own
        tempo uses the global setting or 120 BPM.
        """
    @bpm.setter
    def bpm(self, value: int | float | str | None) -> None:
        """Tempo in beats per minute for the next send. An output without its own
        tempo uses the global setting or 120 BPM.
        """
    @property
    def sequence_event_limit(self) -> int:
        """Maximum number of items allowed in a bounded playback sequence."""
    @property
    def sequence_byte_limit(self) -> int:
        """Byte budget for a playback sequence."""
    @property
    def encoding(self) -> Encoding:
        """Wire representation. Defaults to Encoding.Midi1Bytes. Use Encoding.Ump
        for Universal MIDI Packets.
        """
    def __init__(
        self,
        *,
        encoding: Encoding = Encoding.Midi1Bytes,
        channel: int | None = None,
        bpm: int | float | str | None = None,
        sequence_event_limit: int = DEFAULT_SEQUENCE_EVENT_LIMIT,
        sequence_byte_limit: int = DEFAULT_SEQUENCE_BYTE_LIMIT,
    ) -> None: ...
    @abstractmethod
    def _connection_locked(self) -> object: ...
    def send(
        self,
        *values: messages.TimedNote
        | messages.Chord
        | messages.Rest
        | messages.Message
        | events.StreamDiagnostic
        | events.Clock
        | archive.Stream
        | archive.Metadata
        | archive.Gap
        | archive.Discontinuity
        | archive.Opaque
        | bytes
        | bytearray
        | memoryview
        | UmpWords
        | Iterable[object]
        | None,
        origin: events.Timestamp | None = None,
        mappings: list[events.ClockMapping]
        | tuple[events.ClockMapping, ...]
        | None = None,
        cancel: events.Cancellation | None = None,
        allow_rounding: bool = False,
        metrics: bool = False,
    ) -> events.PlaybackReport:
        """Send MIDI messages or sequences in order. Wait for playback to finish
        before returning.

        Play middle C for half a second.

            >>> import middy as md
            >>> output = md.Output()
            >>> report = output.send(md.TimedNote(0.5, 'C4'))
            >>> report.sent_events
            2

        Play a short melody at 120 beats per minute.

            >>> output.bpm = 120
            >>> report = output.send(
            ...     md.TimedNote('1 beat', 'C4'),
            ...     md.TimedNote('1 beat', 'D4'),
            ...     md.Rest('1/2 beat'),
            ...     md.TimedNote('2 beats', 'E4'),
            ... )

        Play a MIDI file with its original timing.

            >>> with md.Reader('song.mid') as reader:
            ...     report = output.send(reader.timed(stream='song'))
            >>> output.close()

        Each argument can be a MIDI message, a TimedNote, a Chord, a Rest,
        raw MIDI bytes, a UMP packet, an archive record or an iterable of these.
        None is ignored both as an argument and inside an iterable. For example,
        output.send(transform(m) for m in messages) skips any messages for which
        transform returns None.

        Numeric durations and offsets are always in seconds. You can also use
        strings such as '500 ms' or '1 beat'.

        Beat durations use the tempo in effect when playback begins.
        Playback keeps musical durations exact until it rounds each deadline
        to the nearest nanosecond. This also applies to rests.
        To preserve relative timing, pass timestamped messages together in
        one iterable. Keep untimestamped messages in a separate iterable.

        Playback checks each untimed sequence against the item and byte limits
        before sending it. Timestamped sequences stream one message at a time,
        so a later error can leave earlier messages already sent. Clock, stream
        and metadata records are skipped. Gaps, discontinuities and unknown
        archive records stop playback with an error.

        Live Output opens when the first sequence containing packets is prepared,
        before waiting for its first packet. It stays open for later calls.
        Empty sequences and rests alone open no ports.

        For one immediate channel message, check sent_events for confirmed
        delivery, buffered_events for queued messages, dropped_events for loss
        and uncertain_events for unknown or partial delivery. Read the output's
        recovery report for subsequent replays and losses.

        Keyword arguments

            origin
                Start playback at this timestamp. The default is the first
                timestamp in each timestamped sequence.
            mappings
                Clock mappings for timestamps from different clocks.
            cancel
                Pass a Cancellation object and call its cancel() method to
                interrupt playback.
            allow_rounding
                Allow timestamp conversion to round fractional nanoseconds.
                By default, an inexact timestamp conversion raises an error.
            metrics
                Collect a distribution of playback lateness.

        Returns

            A PlaybackReport with the number of events sent, timing information
            and cancellation status.

        Raises

            PlaybackError
                Playback failed. Inspect the exception's report for progress
                and __cause__ for the original error.

        See also

            TimedNote, Chord, Rest, Reader, PlaybackReport, PlaybackOutput.silence
        """
    def silence(self, channels: Iterable[int] | None = None, *, group: int = 1) -> None:
        """Send All Sound Off on all 16 channels in UMP group 1 by default.

        Keyword arguments

            channels
                Iterable of MIDI channels from 1 to 16. Omit to silence all
                channels.
            group
                UMP group from 1 to 16. The default is group 1.
        """
    def __enter__(self) -> Self: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None: ...
    @property
    def closed(self) -> bool:
        """Whether the resource has been closed."""
    def close(self) -> None:
        """Release held notes, center pitch bend and reset pressure and CC 1, 64,
        66 and 67 to zero where confirmed sends changed them. Track each UMP
        group separately. Leave other controls and programs alone. Close the
        transport even if cleanup fails.
        """

class RecoveryReport:
    """Snapshot of recovery activity for one output. Forwarding and routing
    report their own deliveries separately.
    """

    def __init__(self) -> None: ...
    @property
    def buffered(self) -> int:
        """Messages accepted for later delivery."""
    @property
    def pending(self) -> int:
        """Messages still waiting for delivery."""
    @property
    def replayed(self) -> int:
        """Buffered messages subsequently sent."""
    @property
    def dropped(self) -> int:
        """Messages discarded on expiry, overflow or close, or with a zero
        window.
        """
    @property
    def uncertain(self) -> int:
        """Sends with unknown or partial delivery, including recovery releases."""
    @property
    def disconnections(self) -> int:
        """Transitions to an unavailable output, including opening without a
        match.
        """
    @property
    def reconnections(self) -> int:
        """Transitions back to an available output."""
    @property
    def recovery_sent(self) -> int:
        """Confirmed note and pedal releases on returning destinations."""

class Output(PlaybackOutput):
    """Follow the first available output by default. Remember its ID and exact
    name across disconnects. If the ID changes, only a unique match for the
    same name can replace it. Names match exactly, including case.
    Only * is a wildcard. It matches zero or more characters. A literal
    name must identify at most one port. A pattern sends to every match.
    An empty list selects none. Empty strings are invalid. Connections made
    with connect or create_virtual stay fixed.

    When no destination is available, a single immediate channel message
    can wait in the background for up to 500 ms. Keep at most the newest
    128 messages. On return, release confirmed held notes and sustain and
    sostenuto pedals first, even after the window expires. Then send recent
    messages in order. Never replay a partial or uncertain send. Timed notes,
    chords, sequences, compound sends and system messages report failures
    immediately. Closing discards pending messages.

    An explicit output channel overrides MIDI 1 message channels. Otherwise
    assigned channels survive and unassigned channels use channel 1. Raw
    packets and native UMP values keep their addresses. Call close explicitly
    to detect cleanup errors.

    Play middle C for one beat, then close the connection.

        >>> import middy as md
        >>> with md.Output(bpm=120) as output:
        ...     report = output.send(md.TimedNote('1 beat', 'C4'))

    Set port to a name or pattern to choose a destination. To select an
    exact endpoint from a scan, call ports() and connect() on the same
    output before sending.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        bpm
            Tempo in beats per minute. Omit or pass None to use the global
            tempo or 120 BPM.
        sequence_event_limit
            Maximum number of items allowed in a bounded playback sequence.
        sequence_byte_limit
            Byte budget for a playback sequence.
        port
            Port selection patterns supplied when the connection was
            configured.
        encoding
            Wire representation. Defaults to Encoding.Midi1Bytes. Use
            Encoding.Ump for Universal MIDI Packets.
        backend
            MIDI implementation used to communicate with the operating
            system.
        subprocess
            Whether a separate worker process owns the native transport.
        subprocess_worker
            Implementation selected for the worker process.
        subprocess_executable
            Explicit worker executable, if configured.
        timeout
            Worker operation timeout in seconds.
        recover
            Whether to recover individual sends when the destination becomes
            unavailable.
        reconnect_window
            Maximum age of queued messages in seconds. Zero discards missed
            messages immediately.
    """
    @property
    def port(self) -> str | tuple[str, ...] | None:
        """Port selection patterns supplied when the connection was configured."""
    @property
    def backend(self) -> Backend | None:
        """MIDI implementation used to communicate with the operating system."""
    @property
    def subprocess(self) -> bool:
        """Whether a separate worker process owns the native transport."""
    @property
    def subprocess_worker(self) -> Literal["python", "rust"]:
        """Implementation selected for the worker process."""
    @property
    def subprocess_executable(self) -> str | None:
        """Explicit worker executable, if configured."""
    @property
    def timeout(self) -> float:
        """Worker operation timeout in seconds."""
    @property
    def recover(self) -> bool:
        """Whether to recover individual sends when the destination becomes
        unavailable.
        """
    @property
    def reconnect_window(self) -> float | str:
        """Maximum age of queued messages in seconds. Zero discards missed
        messages immediately.
        """
    def __init__(
        self,
        *,
        channel: int | None = None,
        bpm: int | float | str | None = None,
        sequence_event_limit: int = DEFAULT_SEQUENCE_EVENT_LIMIT,
        sequence_byte_limit: int = DEFAULT_SEQUENCE_BYTE_LIMIT,
        port: str | Iterable[str] | None = None,
        encoding: Encoding = Encoding.Midi1Bytes,
        backend: Backend | None = None,
        subprocess: bool = False,
        subprocess_worker: Literal["python", "rust"] = "python",
        subprocess_executable: str | PathLike[str] | None = None,
        timeout: float | str = 5.0,
        recover: bool = True,
        reconnect_window: float | str = 0.5,
    ) -> None: ...
    def _connection_locked(self) -> object: ...
    def ports(self) -> list[Port]:
        """Scan for available ports. A new scan invalidates this client's older
        snapshots.

        Use the same client to scan and connect. Choose a port by its name
        and pass the port object to connect().
        """
    @property
    def worker_failure(self) -> Exception | None:
        """Terminal worker or broadcast failure, if any, including after close."""
    @property
    def recovery(self) -> RecoveryReport:
        """Read cumulative recovery counts, including background replays and
        losses. Available after close.
        """
    def connect(self, port: Port) -> Output:
        """Open one endpoint from the client's port snapshot.

        Use a port returned by this client's most recent call to ports().
        To follow ports as they appear, configure a name pattern and call open().
        """
    def open(self) -> Output:
        """Open the configured destination immediately.

        An output with recovery enabled can open before a device is available.
        Otherwise send() opens the destination when it has something to send.
        """
    def create_virtual(self, name: str) -> Output:
        """Create a named virtual endpoint on a backend that supports it."""
    def close(self) -> None:
        """Release held notes, center pitch bend and reset pressure and CC 1, 64,
        66 and 67 to zero where confirmed sends changed them. Track each UMP
        group separately. Leave other controls and programs alone. Close the
        transport even if cleanup fails.
        """
