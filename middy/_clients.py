"""One ownership facade for isolated and in-process Rust transport."""

from __future__ import annotations

import inspect
import sys
from _thread import LockType
from abc import abstractmethod
from collections.abc import Callable, Generator, Iterable, Iterator
from fractions import Fraction
from functools import partial
from itertools import chain
from os import PathLike
from pathlib import Path
from queue import Empty, Full
from threading import TIMEOUT_MAX, Condition, Lock, RLock, Thread
from time import monotonic, monotonic_ns
from types import TracebackType
from typing import TYPE_CHECKING, Annotated, Literal, Self, cast
from uuid import uuid4
from weakref import ref

from pydantic import (
    BaseModel,
    BeforeValidator,
    ConfigDict,
    Field,
    ModelWrapValidatorHandler,
    PrivateAttr,
    field_serializer,
    field_validator,
    model_validator,
)

from . import (
    _help,
    _native,
    _playback,
    _units,
    archive,
    events,
    files,
    messages,
    metrics,
    midi,
)
from ._errors import CompoundSendError
from ._resource import ResourceModel
from ._transport import DEFAULT_RECEIVE_BYTE_LIMIT, ReceiveQueue
from .events import Clock

if TYPE_CHECKING:
    from . import routing, testing
    from .testing import ManualClock, _PacketOutput


class _Client(ResourceModel, frozen=True):
    encoding: midi.Encoding = Field(default_factory=lambda: midi.Encoding.Midi1Bytes)
    backend: midi.Backend | None = None
    port: (
        Annotated[str, Field(min_length=1)]
        | tuple[Annotated[str, Field(min_length=1)], ...]
        | None
    ) = None
    subprocess: bool = False
    subprocess_worker: Literal["python", "rust"] = "python"
    subprocess_executable: str | None = None
    timeout: float = Field(default=5.0, gt=0, allow_inf_nan=False)

    _settings: dict[str, object] = PrivateAttr(default_factory=dict)

    def _native_settings(self) -> dict[str, object]:
        settings: dict[str, object] = dict(self._settings)
        if self.subprocess:
            settings.update(
                worker_program=self.subprocess_executable
                or (
                    sys.executable
                    if self.subprocess_worker == "python"
                    else "middy-worker"
                ),
                worker_args=["-P", "-m", "middy._worker"]
                if self.subprocess_worker == "python"
                else [],
                worker_timeout=self.timeout,
            )
        return settings

    def _patterns(self) -> list[str] | None:
        if self.port is None:
            return None
        return [self.port] if isinstance(self.port, str) else list(self.port)

    @field_validator("port", mode="before")
    @classmethod
    def _port_values(cls, value: object) -> object:
        if value is None or isinstance(value, str):
            return value
        return tuple(value) if isinstance(value, Iterable) else value

    @model_validator(mode="before")
    @classmethod
    def _control_thread(cls, value: object) -> object:
        _native.check_thread()
        return value

    @field_validator("timeout", mode="before")
    @classmethod
    def _seconds(cls, value: object) -> object:
        if type(value) not in (int, float, str):
            raise ValueError("timeout must be seconds or a unit expression")
        return _units.real(cast(float | str, value), "second")

    @field_validator("subprocess_executable", mode="before")
    @classmethod
    def _executable(cls, value: object) -> object:
        return str(Path(value)) if isinstance(value, (str, PathLike)) else value


def _builtin_integer(value: object) -> object:
    if type(value) is not int:
        raise ValueError("expected a built-in integer")
    return value


_Channel = Annotated[int, BeforeValidator(_builtin_integer), Field(ge=1, le=16)]


type _Record = (
    events.Clock
    | archive.Stream
    | messages.Message
    | archive.Gap
    | archive.Discontinuity
    | archive.Metadata
    | archive.Opaque
)


@_help.public_class
class Recording(BaseModel, frozen=True):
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

    def __iter__(self) -> Iterator[_Record]:  # ty: ignore[incompatible-method-override]
        yield from self.records
        if not self.report.complete:
            reason = self.report.failure or "unknown reason"
            raise OSError(f"incomplete capture: {reason}")

    model_config = ConfigDict(arbitrary_types_allowed=True)


@_help.public_class
class AttachedRecording:
    """Access to an attached recording's status and captured records."""

    def __init__(self, recorder: archive.Recorder) -> None:
        self._recorder = recorder

    @property
    def records(self) -> list[_Record] | None:
        """Records retained in memory after capture."""
        return self._recorder.records

    def take_records(self) -> list[_Record] | None:
        """Transfer ownership of the stopped memory capture once."""
        return self._recorder.take_records()

    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""
        return self._recorder.failure

    @property
    def pressure(self) -> metrics.Pressure | None:
        """Admission statistics for the recorder when metrics are enabled."""
        return self._recorder.pressure


@_help.public_class
class Input[T = events.InputItem](_Client, frozen=True):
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

    raw: bool = False
    channel: _Channel | tuple[_Channel | None, ...] | None = None
    packet_limit: int = Field(default=128, gt=0)
    event_limit: int = Field(default=128, gt=0)
    sysex_limit: int = Field(default=1_048_576, gt=0)
    timestamps: midi.TimestampMode = Field(
        default_factory=lambda: midi.TimestampMode.Absolute
    )
    receive_byte_limit: int = Field(default=DEFAULT_RECEIVE_BYTE_LIMIT, gt=0)

    __slots__ = ("_input",)
    if TYPE_CHECKING:
        _input: _InputLifecycle[T]

    @field_validator("channel", mode="before")
    @classmethod
    def _channel_values(cls, value: object) -> object:
        if value is None or isinstance(value, int):
            return value
        return tuple(value) if isinstance(value, Iterable) else value

    @field_validator("packet_limit", "event_limit", mode="before")
    @classmethod
    def _events(cls, value: object) -> object:
        return _builtin_integer(value)

    @field_validator("sysex_limit", "receive_byte_limit", mode="before")
    @classmethod
    def _bytes(cls, value: object) -> object:
        return _builtin_integer(
            _units.integer(value, "byte") if isinstance(value, str) else value
        )

    @model_validator(mode="after")
    def _decoded_channels(self) -> Self:
        if self.raw and self.channel is not None:
            raise ValueError("channel filtering requires decoded input (raw=False)")
        return self

    def model_post_init(self, context: object) -> None:
        object.__setattr__(self, "_input", _InputLifecycle())
        self._settings = {
            "identity": uuid4().hex,
            "encoding": self.encoding,
            "backend": self.backend,
            "timestamps": self.timestamps,
            "packet_limit": self.packet_limit,
            "receive_byte_limit": self.receive_byte_limit,
        }

    def _client_locked(self) -> _native.Input:
        state = self._input
        if state.closed or state.opening is not None or state.connection is not None:
            raise midi.StateError("input is closed or already connected")
        if state.native_client is None:
            state.native_client = _native.Input(**self._native_settings())
        return state.native_client

    def ports(self) -> list[midi.Port]:
        """Scan for available ports. A new scan invalidates this client's older
        snapshots.

        Use the same client to scan and connect. Choose a port by its name
        and pass the port object to connect().
        """
        _native.check_thread()
        with self._input.initialization:
            client = self._client_locked()
        return client.ports()

    def _worker_failure(self) -> BaseException | None:
        state = self._input
        if (client := state.native_client) is not None and self.subprocess:
            if (failure := client.worker_failure) is not None:
                return failure
        return state.worker_failure

    def connect(
        self,
        port: midi.Port,
        callback: Callable[[T], object] | None = None,
    ) -> Input[T]:
        """Open one endpoint from the client's port snapshot.

        Use a port returned by this client's most recent call to ports().
        To follow ports as they appear, configure a name pattern and call open().

        Keyword arguments

            callback
                Function called for each input item. Omit to read from the queue
                yourself.
        """
        if not isinstance(port, midi.Port):
            raise TypeError("port must be a discovery snapshot")
        self._open(port, None, callback)
        return self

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
        self._open(None, None, callback)
        return self

    def create_virtual(
        self, name: str, callback: Callable[[T], object] | None = None
    ) -> Input[T]:
        """Create a named virtual endpoint on a backend that supports it.

        Keyword arguments

            callback
                Function called for each input item. Omit to read from the queue
                yourself.
        """
        validate_open(name, callback)
        self._open(None, name, callback)
        return self

    def _open(
        self,
        port: midi.Port | None,
        name: str | None,
        callback: Callable[[T], object] | None,
    ) -> None:
        _native.check_thread()
        validate_open(callback=callback)
        identity = uuid4().hex
        connection = _InputState[T]._create(self, callback)
        connection._all = port is None and name is None
        connection._port_name = port.name if port is not None else name or ""
        connection._port_id = port.backend_id if port is not None else 0
        if port is not None:
            connection._port = events.PortInfo(
                name=port.name,
                backend=port.backend,
                backend_id=port.backend_id,
                identity=connection.stream,
            )
        state = self._input
        with state.initialization:
            client = self._client_locked()
            state.opening = connection
        try:
            native = (
                client.listen_all(
                    connection._deliver,
                    connection.stream,
                    self.sysex_limit,
                    self.raw,
                    self._patterns(),
                )
                if connection._all
                else client.connect(
                    cast(midi.Port, port), connection._deliver, identity
                )
                if name is None
                else client.create_virtual(name, connection._deliver, identity)
            )
            connection._raw = _InputTransport(native)
            with state.initialization:
                if not state.closed:
                    state.connection = connection
        finally:
            with state.initialization:
                state.opening = None
        if state.connection is not connection:
            connection.close()
            raise midi.StateError("input closed during open")
        connection._schedule_callback_close()

    def record(
        self,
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
        seconds = _native.checked_input_seconds(duration, "recording duration")
        if self.raw:
            raise midi.StateError("recording requires decoded input (raw=False)")
        connection = self._input.connection
        if connection is not None and connection._bridge is not None:
            raise midi.StateError("recording is unavailable in callback mode")
        with self as receiver:
            connection = receiver._input.connection
            assert connection is not None
            recorder = connection.attach_recorder(record_limit=65_536)
            deadline = monotonic() + seconds
            while (remaining := deadline - monotonic()) > 0:
                try:
                    receiver.receive(timeout=min(0.05, remaining))
                except INPUT_ERRORS as error:
                    recorder.fail(str(error))
                    break
            try:
                receiver.close()
            except INPUT_ERRORS:
                if connection._recorder is recorder:
                    raise
        records = recorder.take_records()
        report = receiver.recording_report
        assert records is not None and report is not None
        return Recording(records=records, report=report)

    def __enter__(self) -> Input[T]:
        # An early receive overflow may still have an accepted prefix to drain.
        # Entering its existing ownership scope does not reopen the transport.
        state = self._input
        connection = state.connection
        if state.closed or (connection is not None and connection._closing):
            raise midi.StateError("input is closed")
        if connection is None:
            self.open()
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        close_context(self.close, exc_value)

    def __iter__(self) -> Iterator[messages.Message | events.ReceivedPacket]:
        for item in self.items():
            if isinstance(item, (messages.Message, events.ReceivedPacket)):
                yield item

    def batches(
        self, max_items: int = 128
    ) -> Iterator[list[messages.Message | events.ReceivedPacket]]:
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
        if type(max_items) is not int:
            raise TypeError("expected a built-in integer")
        if max_items <= 0:
            raise ValueError("limit must be positive")
        if max_items > 2 * sys.maxsize + 1:
            raise ValueError("limit exceeds platform size")
        return self._batches(max_items)

    def _batches(
        self, max_items: int
    ) -> Generator[list[messages.Message | events.ReceivedPacket]]:
        if (connection := self._iteration_connection()) is not None:
            yield from connection.batches(max_items)

    def items(self) -> Generator[T]:
        """Yield messages or raw packets and stream diagnostics, raising on
        terminal failure.
        """
        if (connection := self._iteration_connection()) is not None:
            yield from connection.items()

    def _iteration_connection(self) -> _InputState[T] | None:
        state = self._input
        if state.closed and state.connection is None and state.open_failure is None:
            return None
        return self._receive_connection()

    def _receive_connection(self) -> _InputState[T]:
        state = self._input
        if (failure := state.open_failure) is not None:
            raise failure.with_traceback(None)
        if (connection := state.connection) is not None:
            return connection
        try:
            return self._ensure_connection()
        except (midi.StateError, midi.CallbackThreadError):
            raise
        except INPUT_ERRORS as error:
            state.open_failure = error
            self.close()
            raise

    def _ensure_connection(self) -> _InputState[T]:
        state = self._input
        if (connection := state.connection) is None:
            self.__enter__()
            connection = state.connection
            assert connection is not None
        return connection

    @property
    def closed(self) -> bool:
        """Whether the resource has been closed."""
        state = self._input
        return (
            state.closed
            or self.failure is not None
            or ((connection := state.connection) is not None and connection.closed)
        )

    def close(self) -> None:
        """Close the connection and release its transport resources."""
        _native.check_thread()
        state = self._input
        with state.initialization:
            if state.closed:
                return
            state.closed = True
            connection = state.connection
            if state.opening is not None and connection is None:
                state.opening._closing = True
        try:
            if connection is not None:
                connection.close()
        finally:
            if connection is None:
                state.worker_failure = self._worker_failure()
            state.native_client = None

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
        seconds = (
            None
            if timeout is None
            else _native.checked_input_seconds(timeout, "receive timeout")
        )
        if cancel is not None and cancel.cancelled:
            raise InterruptedError("MIDI receive cancelled")
        return self._receive_connection().receive(timeout=seconds, cancel=cancel)

    def forward_to(
        self,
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
        if self.raw:
            raise ValueError("forwarding requires decoded input")
        return _forward_to(
            cast(midi.Input, self),
            cast(midi.PlaybackOutput, output),
            channel=channel,
            to_channel=to_channel,
            group=group,
            to_group=to_group,
            include_system=include_system,
            reconnect_window=reconnect_window,
            duration=duration,
            cancel=cancel,
            transform=transform,
            pair_notes=pair_notes,
        )

    def _routing_items(self, timeout: float) -> Generator[T]:
        connection = self._receive_connection()
        if (first := connection.receive(timeout=timeout)) is not None:
            yield first
            # The router closes this iterator before sending. Leave diagnostic
            # boundaries on the input until the current batch has been sent.
            with connection._lock:
                yield from connection._ready(short_only=True)

    def _start_routing(self) -> _native.RoutingInput | None:
        if self.raw or self.subprocess or self.encoding != midi.Encoding.Midi1Bytes:
            return None
        state = self._input
        connection = self._receive_connection()
        with connection._lock:
            raw = connection._raw
            if (
                state.closed
                or raw is None
                or not isinstance(
                    raw._native, (_native.InputConnection, _native.AllInputConnection)
                )
                or connection._bridge is not None
                or connection._recorder is not None
                or connection._recording_starting
                or connection._routing is not None
                or connection.closed
            ):
                return None
            assert connection._decoder is not None
            if not connection._all and connection._port is None:
                backend = raw.clock.backend
                if backend is None:
                    return None
                connection._port = events.PortInfo(
                    name=connection._port_name,
                    backend=backend,
                    backend_id=connection._port_id,
                    identity=connection.stream,
                )
            # The input lock excludes both admission and consumption. Transfer
            # the existing prefix only once native admission has taken over.
            with connection._queue.mutex:
                pending = list(connection._queue.queue)
            connection._routing = _native.RoutingInput.start(
                raw._native,
                connection._decoder,
                connection._port,
                connection._channels,
                self.event_limit,
                self.receive_byte_limit,
                pending,
            )
            if connection._routing is not None:
                for _ in pending:
                    connection._queue.get_nowait()
            return connection._routing

    def _end_routing(self, routing: _native.RoutingInput) -> None:
        connection = self._input.connection
        assert connection is not None
        with connection._lock:
            if connection._routing is routing:
                connection._restore_queue()

    def start_recording(
        self,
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
        if self.raw:
            raise midi.StateError("recording requires decoded input (raw=False)")
        if destination is None:
            _native.check_memory_recording_options(
                best_effort, overwrite, descriptor_limit
            )
        self.__enter__()
        connection = self._input.connection
        assert connection is not None
        recorder = connection.attach_recorder(
            destination,
            label=label,
            best_effort=best_effort,
            overwrite=overwrite,
            payload_limit=payload_limit,
            descriptor_limit=descriptor_limit,
            record_limit=record_limit,
            byte_limit=byte_limit,
            metrics=metrics,
        )
        return AttachedRecording(recorder)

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
        if (connection := self._input.connection) is None:
            raise midi.StateError("no recording is attached")
        return connection.stop_recording(timeout=timeout)

    @property
    def _monitor_source(self) -> tuple[str, Clock] | None:
        connection = self._input.connection
        if connection is not None and not connection._all:
            return None
        raw = connection._raw if connection is not None else None
        if raw is None or (source := raw.single_source) is None:
            raise ValueError(
                "monitor requires a single input port matching the selection"
            )
        return source

    @property
    def stream(self) -> str:
        """Stable identifier for this input and its child streams. You can use it
        to configure routes before opening any MIDI ports.
        """
        return self._input.stream

    @property
    def clock(self) -> events.Clock:
        """Clock used for incoming timestamps. Reading the clock opens the input
        if necessary.
        """
        return self._ensure_connection().clock

    @property
    def dropped_packets(self) -> int:
        """Number of packets lost before delivery."""
        connection = self._input.connection
        return 0 if connection is None else connection.dropped_packets

    @property
    def last_packet_time(self) -> float | None:
        """Most recent packet arrival in the application process, before
        filtering and delivery. With subprocess isolation, this measures
        arrival from the worker.
        """
        connection = self._input.connection
        return None if connection is None else connection.last_packet_time

    @property
    def failure(self) -> BaseException | None:
        """Terminal input error, including a failed worker during port discovery.
        Remains available after close.
        """
        state = self._input
        if state.open_failure is not None:
            return state.open_failure
        if (connection := state.connection) is not None:
            return connection.failure
        return self._worker_failure()

    @property
    def recording_report(self) -> archive.RecordingReport | None:
        """Final status of the attached recording, when available."""
        connection = self._input.connection
        return None if connection is None else connection.recording_report

    def __del__(self) -> None:
        try:
            if hasattr(self, "_input"):
                self.close()
        except INPUT_ERRORS as error:
            print(error, file=sys.stderr)


@_help.public_class
class PlaybackOutput(ResourceModel, frozen=True):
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

    encoding: midi.Encoding = Field(default_factory=lambda: midi.Encoding.Midi1Bytes)
    channel: _Channel | None = None
    bpm_override: int | float | None = Field(default=None, alias="bpm", gt=0)
    sequence_event_limit: int = Field(
        default=midi.DEFAULT_SEQUENCE_EVENT_LIMIT, strict=True, gt=0
    )
    sequence_byte_limit: int = Field(
        default=midi.DEFAULT_SEQUENCE_BYTE_LIMIT, strict=True, gt=0
    )

    __slots__ = ("_output", "_playback_clock")
    if TYPE_CHECKING:
        _output: _OutputState
        _playback_clock: ManualClock | None

    _tempo_lock: LockType = PrivateAttr(default_factory=Lock)
    _tempo_expression: tuple[str, Fraction] | None = PrivateAttr(default=None)

    def model_post_init(self, context: object) -> None:
        object.__setattr__(self, "_output", _OutputState(self.encoding))
        object.__setattr__(self, "_playback_clock", None)

    @model_validator(mode="wrap")
    @classmethod
    def _authored_tempo(
        cls, value: object, handler: ModelWrapValidatorHandler[Self]
    ) -> Self:
        output = handler(value)
        if isinstance(value, dict) and isinstance(bpm := value.get("bpm"), str):
            output._tempo_expression = (bpm, _units.beat_period(bpm))
        return output

    @field_serializer("bpm_override")
    def _serialize_tempo(self, value: int | float | None) -> str | int | float | None:
        if (expression := self._tempo_expression) is not None:
            return expression[0]
        return value

    @field_validator("bpm_override", mode="before")
    @classmethod
    def _numeric_bpm(cls, value: object) -> object:
        return None if value is None else _units.numeric_bpm(value)

    @property
    def bpm(self) -> int | float:
        """Tempo in beats per minute for the next send. An output without its own
        tempo uses the global setting or 120 BPM.
        """
        if (tempo := self.bpm_override) is not None:
            return tempo
        return _units.numeric_bpm(_units.default_bpm())

    def __setattr__(self, name: str, value: object) -> None:
        if name == "bpm":
            with self._tempo_lock:
                self.__pydantic_validator__.validate_assignment(
                    self, "bpm_override", value
                )
                self._tempo_expression = (
                    (value, _units.beat_period(value))
                    if isinstance(value, str)
                    else None
                )
        else:
            super().__setattr__(name, value)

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
        | midi.UmpWords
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
        immediate = len(values) == 1 and isinstance(
            values[0], (bytes, messages.Message, midi.UmpWords)
        )
        if (
            immediate
            and type(self) is Output
            and self._playback_clock is None
            and type(metrics) is bool
            and (cancel is None or isinstance(cancel, events.Cancellation))
        ):
            return self._send_immediate(values[0], cancel=cancel, metrics=metrics)
        if not immediate:
            with self._tempo_lock:
                if self.bpm_override is None:
                    beat_period = _units.beat_period(_units.default_bpm())
                elif self._tempo_expression is not None:
                    beat_period = self._tempo_expression[1]
                else:
                    beat_period = _units.beat_period(self.bpm_override)
        send_lock = self._output.send_lock
        sending = False

        def prepare() -> Iterator[tuple[int, object, bool, int | None]]:
            nonlocal sending
            if self._output.closed:
                raise midi.StateError("output is closed")
            if not send_lock.try_begin():
                raise midi.StateError("output is already sending")
            sending = True
            if immediate:
                # Direct scalar arguments are untimed even with source metadata.
                if cancel is not None and cancel.cancelled:
                    return iter(())
                prepared = self._prepare_immediate(values[0])
                if cancel is not None and cancel.cancelled:
                    return iter(())
                self.__enter__()
                return iter(((0, prepared, False, 0), (0, None, False, None)))

            def schedule() -> Iterator[tuple[int, object, bool, int | None]]:
                timeline = _playback.timeline(
                    self,
                    values,
                    origin,
                    mappings,
                    allow_rounding,
                    cancel,
                    beat_period,
                    batch_packets=(
                        cancel is None
                        and not metrics
                        and type(self) is Output
                        and not self.subprocess
                    ),
                )
                for step in timeline:
                    if step[1] is not None:
                        if cancel is not None and cancel.cancelled:
                            return
                        self.__enter__()
                        yield step
                        yield from timeline
                        return
                    yield step

            # Prepare the first sequence before the scheduler starts its clock.
            steps = schedule()
            first = next(steps, None)
            return steps if first is None else chain([first], steps)

        try:
            return _native.output_sequence(
                self._send,
                prepare,
                cancel=cancel,
                metrics=metrics,
                finish=None if immediate else self._finish_mpe,
                clock=self._playback_clock,
            )
        finally:
            if sending:
                send_lock.release()

    def _send_immediate(
        self,
        value: object,
        *,
        cancel: events.Cancellation | None = None,
        metrics: bool = False,
        recover: bool = True,
    ) -> events.PlaybackReport:
        output = self._output
        send_lock = output.send_lock
        sending = False
        try:
            _native.check_thread()
            if output.closed:
                raise midi.StateError("output is closed")
            if not send_lock.try_begin():
                raise midi.StateError("output is already sending")
            sending = True
            if cancel is not None and cancel.cancelled:
                return _native.output_immediate_report(cancelled=True, metrics=metrics)
            if output._native is not None and cancel is None and not metrics:
                with output.connection_lock:
                    if output.closed:
                        raise midi.StateError("output is closed")
                    native = output._native
                    state = output._tracker
                    if state is not None and isinstance(
                        native, _native.OutputConnection
                    ):
                        report = native.try_send_immediate(
                            value, self.channel, self.sequence_byte_limit, state
                        )
                        if report is not None:
                            return report
            prepared = self._prepare_immediate(value)
            with output.connection_lock:
                if cancel is not None and cancel.cancelled:
                    return _native.output_immediate_report(
                        cancelled=True, metrics=metrics
                    )
                connection = self._open_locked()
                if cancel is not None and cancel.cancelled:
                    return _native.output_immediate_report(
                        cancelled=True, metrics=metrics
                    )
                # The immediate deadline starts once the destination is ready.
                deadline = monotonic_ns()
                lateness = monotonic_ns() - deadline
                if (
                    recover
                    and connection._recovering
                    and isinstance(prepared, (bytes, midi.UmpWords))
                ):
                    native = cast(_native.OutputConnection, connection._native)
                    outcome = native.send_immediate(prepared, cancel=cancel)
                else:
                    connection._send(prepared)
                    outcome = _native.DeliveryOutcome.Sent
        except BaseException as error:
            return _native.output_immediate_report(metrics=metrics, error=error)
        else:
            return _native.output_immediate_report(
                lateness,
                outcome=outcome,
                cancelled=cancel is not None and cancel.cancelled,
                metrics=metrics,
            )
        finally:
            if sending:
                send_lock.release()

    def _prepare_immediate(self, value: object) -> object:
        prepared = _playback.prepare_packet(self, value)
        if _native.prepared_size(prepared) > self.sequence_byte_limit:
            raise ValueError("untimed playback exceeds the sequence byte limit")
        return prepared

    def silence(self, channels: Iterable[int] | None = None, *, group: int = 1) -> None:
        """Send All Sound Off on all 16 channels in UMP group 1 by default.

        Keyword arguments

            channels
                Iterable of MIDI channels from 1 to 16. Omit to silence all
                channels.
            group
                UMP group from 1 to 16. The default is group 1.
        """
        _native.check_thread()
        output = self._output
        if not output.send_lock.try_begin():
            raise midi.StateError("output is already sending")
        try:
            if output.closed:
                raise midi.StateError("output is closed")
            packets = _native.silence_packets(
                self.encoding, range(1, 17) if channels is None else channels, group
            )
            with output.connection_lock:
                if output.closed:
                    raise midi.StateError("output is closed")
                if packets:
                    connection = self._open_locked()
                    for packet in packets:
                        connection._send(packet)
        finally:
            output.send_lock.release()

    def _send(self, value: object) -> None:
        with self._output.connection_lock:
            self._open_locked()._send(value)

    def _finish_mpe(self) -> None:
        with self._output.connection_lock:
            if not self._output.closed:
                self._output.finish_mpe()

    def __enter__(self) -> Self:
        _native.check_thread()
        with self._output.connection_lock:
            self._open_locked()
        return self

    def _open_locked(self) -> _OutputState:
        if self._output.closed:
            raise midi.StateError("output is closed")
        return self._connection_locked()

    @abstractmethod
    def _connection_locked(self) -> _OutputState: ...

    def _worker_failure(self) -> Exception | None:
        return cast(Exception | None, self._output.worker_failure)

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        close_context(self.close, exc_value)

    @property
    def closed(self) -> bool:
        """Whether the resource has been closed."""
        native = self._output._native
        return (
            self._output.closed
            or self._worker_failure() is not None
            or (native is not None and native.closed)
        )

    def close(self) -> None:
        """Release held notes, center pitch bend and reset pressure and CC 1, 64,
        66 and 67 to zero where confirmed sends changed them. Track each UMP
        group separately. Leave other controls and programs alone. Close the
        transport even if cleanup fails.
        """
        _native.check_thread()
        output = self._output
        with output.connection_lock:
            if output.closed:
                return
            output.closed = True
            output.send_lock.retire()
        try:
            output.close()
        finally:
            output._failure = self._worker_failure()

    def __del__(self) -> None:
        try:
            if hasattr(self, "_output"):
                self.close()
        except INPUT_ERRORS as error:
            print(error, file=sys.stderr)

    model_config = ConfigDict(serialize_by_alias=True)


@_help.public_class
class Output(_Client, PlaybackOutput, frozen=True):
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

    _native_client: _native.Output | None = PrivateAttr(default=None)

    recover: bool = Field(default=True, strict=True)
    reconnect_window: float | str = 0.5

    @field_validator("reconnect_window", mode="before")
    @classmethod
    def _check_reconnect_window(cls, value: object) -> object:
        if type(value) not in (int, float, str):
            raise ValueError("reconnect window must be seconds or a time expression")
        nanoseconds = _units.duration(cast(float | str, value))
        if not 0 <= nanoseconds <= 2**64 - 1:
            raise ValueError(
                "reconnect window must fit an unsigned nanosecond duration"
            )
        return value

    def model_post_init(self, context: object) -> None:
        # _Client's Pydantic initializer precedes PlaybackOutput in the MRO.
        PlaybackOutput.model_post_init(self, context)
        self._settings = {
            "identity": uuid4().hex,
            "encoding": self.encoding,
            "backend": self.backend,
        }

    def _client_locked(self) -> _native.Output:
        if self._output.closed or self._output._native is not None:
            raise midi.StateError("output is closed or already connected")
        if self._native_client is None:
            self._native_client = _native.Output(**self._native_settings())
        return self._native_client

    def ports(self) -> list[midi.Port]:
        """Scan for available ports. A new scan invalidates this client's older
        snapshots.

        Use the same client to scan and connect. Choose a port by its name
        and pass the port object to connect().
        """
        _native.check_thread()
        with self._output.connection_lock:
            return self._client_locked().ports()

    @property
    def worker_failure(self) -> Exception | None:
        """Terminal worker or broadcast failure, if any, including after close."""
        return self._worker_failure()

    @property
    def recovery(self) -> midi.RecoveryReport:
        """Read cumulative recovery counts, including background replays and
        losses. Available after close.
        """
        output = self._output
        native = output._native
        if output._recovering and native is not None:
            return cast(_native.OutputConnection, native).recovery
        return output._recovery_report or midi.RecoveryReport()

    def _send_strict(self, value: object) -> events.PlaybackReport:
        return self._send_immediate(value, recover=False)

    def _worker_failure(self) -> Exception | None:
        if (failure := super()._worker_failure()) is not None:
            return failure
        if self._native_client is not None and self.subprocess:
            return self._native_client.worker_failure
        return None

    def connect(self, port: midi.Port) -> Self:
        """Open one endpoint from the client's port snapshot.

        Use a port returned by this client's most recent call to ports().
        To follow ports as they appear, configure a name pattern and call open().
        """
        _native.check_thread()
        if not isinstance(port, midi.Port):
            raise TypeError("port must be a discovery snapshot")
        with self._output.connection_lock:
            self._connect_locked(port)
        return self

    def open(self) -> Self:
        """Open the configured destination immediately.

        An output with recovery enabled can open before a device is available.
        Otherwise send() opens the destination when it has something to send.
        """
        return self.__enter__()

    def _connection_locked(self) -> _OutputState:
        if self._output._native is None:
            self._connect_locked(None)
        return self._output

    def _connect_locked(self, port: midi.Port | None) -> None:
        client = self._client_locked()
        connection = self._output
        patterns = self._patterns() if port is None else None
        if port is None and (self.recover or patterns is not None):
            connection._native = client.connect_matching(
                patterns,
                reconnect_window=self.reconnect_window if self.recover else None,
            )
            connection._recovering = self.recover
            connection._tracker = None
            self._native_client = None
        else:
            if port is None:
                port = _native.select_port(client.ports(), None, "output")
            connection._native = client.connect(port)

    def create_virtual(self, name: str) -> Self:
        """Create a named virtual endpoint on a backend that supports it."""
        _native.check_thread()
        validate_open(name)
        with self._output.connection_lock:
            client = self._client_locked()
            self._output._native = client.create_virtual(name)
        return self

    def close(self) -> None:
        """Release held notes, center pitch bend and reset pressure and CC 1, 64,
        66 and 67 to zero where confirmed sends changed them. Track each UMP
        group separately. Leave other controls and programs alone. Close the
        transport even if cleanup fails.
        """
        try:
            super().close()
        finally:
            if self._output.closed:
                self._native_client = None


class _InputTransport:
    _snapshot: tuple[Clock, int, float | None, BaseException | None] | None

    __slots__ = ("_native", "_snapshot", "__weakref__")

    def __init__(
        self, native: _native.InputConnection | _native.AllInputConnection
    ) -> None:
        self._native: _native.InputConnection | _native.AllInputConnection | None = (
            native
        )
        self._snapshot = None

    @property
    def single_source(self) -> tuple[str, Clock] | None:
        if self._native is None:
            return None
        return cast(_native.AllInputConnection, self._native).single_source

    def recording_cutoff(self, complete: Callable[[int, bool], None]) -> None:
        if (native := self._native) is None:
            complete(self.dropped_packets, False)
        else:
            native.recording_cutoff(complete)

    @property
    def closed(self) -> bool:
        return self._native is None or self._native.closed

    @property
    def clock(self) -> Clock:
        if self._snapshot is not None:
            return self._snapshot[0]
        assert self._native is not None
        return self._native.clock

    @property
    def dropped_packets(self) -> int:
        if self._snapshot is not None:
            return self._snapshot[1]
        assert self._native is not None
        return self._native.dropped_packets

    @property
    def worker_failure(self) -> BaseException | None:
        if self._snapshot is not None:
            return self._snapshot[3]
        return None if self._native is None else self._native.worker_failure

    @property
    def last_packet_time(self) -> float | None:
        native = self._native
        if native is not None:
            return native.last_packet_time
        if self._snapshot is not None:
            return self._snapshot[2]
        return None

    def close(self) -> None:
        _native.check_thread()
        if self._native is not None:
            try:
                self._native.close()
            finally:
                self._snapshot = (
                    self._native.clock,
                    self._native.dropped_packets,
                    self._native.last_packet_time,
                    self._native.worker_failure,
                )
                self._native = None


class _OutputState:
    """Mutable state for one output, including before its first send."""

    __slots__ = (
        "_native",
        "closed",
        "send_lock",
        "connection_lock",
        "_tracker",
        "_encoding",
        "_failure",
        "_recovering",
        "_recovery_report",
        "_mpe_pending",
    )

    def __init__(self, encoding: midi.Encoding) -> None:
        # Exclude overlapping sends for the whole playback, but let close()
        # retire the connection while playback waits for a source or deadline.
        self.send_lock = _native.OutputState()
        self.connection_lock = Lock()
        self.closed = False
        self._failure: BaseException | None = None
        self._recovering = False
        self._recovery_report: midi.RecoveryReport | None = None
        self._tracker: _native.OutputState | None = self.send_lock
        self._encoding = encoding
        self._native: _native.OutputConnection | _PacketOutput | None = None
        self._mpe_pending = False

    def _send(self, value: object) -> None:
        _native.check_thread()
        native = self._native
        assert native is not None
        if isinstance(value, bytes) and self._tracker is not None:
            self._tracker.check_packets((value,))
            native.send(value)
            self._tracker.feed(value)
            return
        if isinstance(value, _playback.Simultaneous):
            packets = tuple(value)
            if self._tracker is None:
                try:
                    if cast(_native.OutputConnection, native).try_send_simultaneous(
                        packets, value.dispatch
                    ):
                        value.completed = len(packets)
                        return
                except midi.BroadcastSendError as error:
                    if isinstance(error.__cause__, CompoundSendError):
                        value.completed = error.__cause__.completed_messages or 0
                    raise
            else:
                try:
                    self._tracker.check_packets(packets)
                except OSError:
                    pass
                else:
                    try:
                        native.send_byte_batch(packets, dispatch=value.dispatch)
                    except CompoundSendError as error:
                        value.completed = error.completed_messages or 0
                        for packet in packets[: value.completed]:
                            self._tracker.feed(packet)
                        raise error.__cause__ or midi.SendError(str(error)) from None
                    for packet in packets:
                        self._tracker.feed(packet)
                    value.completed = len(packets)
                    return
            # Preserve the confirmed prefix on broadcasts or a held-note limit.
            for packet in packets:
                dispatch = value.dispatch.start()
                self._send(packet)
                value.dispatch.confirm(dispatch)
                value.completed += 1
            return
        mpe = value if isinstance(value, _playback.MpeStep) else None
        if mpe is not None:
            prepared = mpe.prepared
        elif isinstance(value, (bytes, midi.UmpWords, tuple)):
            prepared = value
        else:
            prepared = _native.prepare_output(self._encoding, value)

        def transmit() -> None:
            if mpe is not None:
                self._mpe_pending = True
                native.send_mpe(*mpe)
            elif isinstance(prepared, tuple):
                native.send_byte_batch(prepared)
            else:
                native.send(prepared)

        if self._tracker is None:
            transmit()
            return
        if isinstance(prepared, tuple):
            self._tracker.check_packets(prepared)
            try:
                transmit()
            except CompoundSendError as error:
                for p in prepared[: error.completed_messages or 0]:
                    self._tracker.feed(p)
                raise
            except (
                _native.WorkerError,
                _native.WorkerTimeoutError,
                _native.NativePanicError,
            ) as error:
                raise CompoundSendError(str(error), None, len(prepared)) from error
            for p in prepared:
                self._tracker.feed(p)
        else:
            if isinstance(prepared, bytes):
                self._tracker.check_packets((prepared,))
                transmit()
                self._tracker.feed(prepared)
            else:
                self._tracker.check_ump(prepared)
                transmit()
                self._tracker.feed_ump(prepared)

    def finish_mpe(self) -> None:
        if self._mpe_pending and self._native is not None:
            self._mpe_pending = False
            self._native.finish_mpe(self._tracker)

    @property
    def worker_failure(self) -> BaseException | None:
        if self._native is not None:
            return self._native.worker_failure
        return self._failure

    def close(self) -> None:
        native = self._native
        if native is None:
            return
        if native.closed or self._tracker is None:
            self._close_transport()
            return
        try:
            failure = None
            try:
                self.finish_mpe()
            except INPUT_ERRORS as error:
                failure = error
            for packet in self._tracker.cleanup():
                try:
                    native.send_cleanup(packet)
                except INPUT_ERRORS as error:
                    if failure is None:
                        failure = error
                    if native.closed:
                        break
            if failure is not None:
                raise failure
        except BaseException as error:
            close_context(self._close_transport, error)
            raise
        self._close_transport()

    def _close_transport(self) -> None:
        if (native := self._native) is not None:
            try:
                native.close()
            finally:
                self._failure = self.worker_failure
                if self._recovering:
                    self._recovery_report = cast(
                        _native.OutputConnection, native
                    ).recovery
                self._native = None


class _InputLifecycle[T]:
    __slots__ = (
        "stream",
        "native_client",
        "initialization",
        "closed",
        "opening",
        "open_failure",
        "connection",
        "worker_failure",
    )

    def __init__(self) -> None:
        self.stream = uuid4().hex
        self.native_client: _native.Input | None = None
        self.initialization = Lock()
        self.closed = False
        self.opening: _InputState[T] | None = None
        self.open_failure: Exception | None = None
        self.connection: _InputState[T] | None = None
        self.worker_failure: BaseException | None = None


class _InputState[T = events.InputItem]:
    """Own the live transport, callback bridge and attached recorder for one Input.

    Input.close() prevents reopening. This state closes the transport, accounts
    for final loss and partial packets, drains callbacks, then stops the recorder.
    A transport close error and a recording cleanup error are reported together.
    """

    _all: bool
    _port: events.PortInfo | None
    _port_name: str
    _port_id: int
    _raw: _InputTransport | None
    _channels: frozenset[int | None] | None
    _stream: str
    _decoder: events.PacketDecoder | None
    _bridge: _native.CallbackBridge | None
    _routing: _native.RoutingInput | None
    _queue: ReceiveQueue[T]
    _lock: LockType
    _recording_changed: Condition
    _closing: bool
    _failure: BaseException | None
    _recorder: archive.Recorder | None
    _recording_in_memory: bool
    _recording_starting: bool
    _known_lost: int
    _next_raw_packet: int
    _ignored_on_close: int
    _recording_report: archive.RecordingReport | None
    _recording_stopping: bool
    _draining_recording: bool
    _callback_cleanup_started: bool
    _close_lock: RLock

    def __init__(self) -> None:
        raise TypeError("connection handles are created by Input")

    @classmethod
    def _create(
        cls,
        client: Input[T],
        callback: Callable[[T], object] | None,
    ) -> _InputState[T]:
        connection = object.__new__(cls)
        connection._raw = None
        connection._routing = None
        channel = client.channel
        connection._channels = (
            None
            if channel is None
            else frozenset([channel] if isinstance(channel, int) else channel)
        )
        connection._stream = client.stream
        connection._decoder = (
            None
            if client.raw
            else events.PacketDecoder(
                stream=connection._stream,
                encoding=client.encoding,
                sysex_limit=client.sysex_limit,
            )
        )
        connection._bridge = (
            None if callback is None else _native.CallbackBridge(callback)
        )
        connection._queue = ReceiveQueue[T](
            client.receive_byte_limit, capacity=client.event_limit, size_of=input_size
        )
        connection._lock = Lock()
        connection._recording_changed = Condition(Lock())
        connection._closing = False
        connection._failure = None
        connection._recorder = None
        connection._recording_in_memory = False
        connection._all = False
        connection._port = None
        connection._port_name = ""
        connection._port_id = 0
        connection._recording_starting = False
        connection._known_lost = 0
        connection._next_raw_packet = 0
        connection._ignored_on_close = 0
        connection._recording_report = None
        connection._recording_stopping = False
        connection._draining_recording = False
        connection._callback_cleanup_started = False
        connection._close_lock = RLock()
        return connection

    @property
    def stream(self) -> str:
        return self._stream

    @property
    def clock(self) -> events.Clock:
        if self._raw is None:
            raise midi.StateError("input is not open yet")
        return self._raw.clock

    @property
    def closed(self) -> bool:
        return (
            self._closing
            or self.failure is not None
            or self._raw is None
            or self._raw.closed
        )

    @property
    def dropped_packets(self) -> int:
        """Observed raw receive drops, including drops followed by silence."""
        return 0 if self._raw is None else self._raw.dropped_packets

    @property
    def failure(self) -> BaseException | None:
        if self._failure is not None:
            return self._failure
        if self._routing is not None and (failure := self._routing.failure) is not None:
            return failure
        if self._bridge is not None and (failure := self._bridge.failure) is not None:
            return failure
        return None if self._raw is None else self._raw.worker_failure

    @property
    def last_packet_time(self) -> float | None:
        return None if self._raw is None else self._raw.last_packet_time

    @property
    def recording_report(self) -> archive.RecordingReport | None:
        return self._recording_report

    def _restore_queue(self) -> None:
        if self._routing is not None:
            pending, lost, failure = self._routing.finish()
            self._routing = None
            self._known_lost += lost
            self._accept(pending)
            if failure is not None:
                self._failure = failure

    def _accept(
        self,
        items: Iterable[events.InputItem | events.ReceivedPacket],
    ) -> None:
        for item in items:
            if isinstance(item, events.StreamDiagnostic) and item.kind == "loss":
                self._known_lost += item.lost
            if (
                self._recorder is not None
                and not self._recording_stopping
                and not isinstance(item, events.ReceivedPacket)
            ):
                self._recorder._record_item(item)
            if self._bridge is None and self._failure is None:
                try:
                    self._queue.put_nowait(cast(T, item))
                except Full:
                    self._failure = midi.ResourceError(
                        "input receive queue overflowed; "
                        "recording has independent admission"
                    )

    def _deliver(self, packet: events.InputItem | events.ReceivedPacket) -> None:
        with self._lock:
            if self._closing:
                self._ignored_on_close += 1
                return
            gap = None
            if (
                self._decoder is None
                and not self._all
                and isinstance(packet, events.ReceivedPacket)
                and packet.sequence is not None
            ):
                if packet.sequence > self._next_raw_packet:
                    gap = _native.input_loss(
                        self._stream,
                        self._next_raw_packet,
                        packet.sequence - self._next_raw_packet,
                    )
                self._next_raw_packet = min(packet.sequence + 1, (1 << 64) - 1)
            if (
                isinstance(packet, events.ReceivedPacket)
                and not self._all
                and self._port is None
                and packet.clock.backend is not None
            ):
                self._port = events.PortInfo(
                    name=self._port_name,
                    backend=packet.clock.backend,
                    backend_id=self._port_id,
                    identity=self._stream,
                )
            items: (
                list[events.InputItem] | list[events.InputItem | events.ReceivedPacket]
            )
            if self._all or self._decoder is None:
                items = [packet]
            else:
                items = self._decoder._feed_with_port(
                    cast(events.ReceivedPacket, packet), self._port
                )
            if self._channels is not None:
                items = [
                    i
                    for i in items
                    if not isinstance(i, messages.Message)
                    or getattr(i, "channel", None) in self._channels
                ]
            if gap is not None:
                items.insert(0, gap)
            self._accept(items)
        self._deliver_callbacks(items)

    def _deliver_callbacks(
        self, items: Iterable[events.InputItem | events.ReceivedPacket]
    ) -> None:
        if self._bridge is not None:
            for item in items:
                if isinstance(item, events.ReceivedPacket):
                    self._bridge.deliver(item)
                else:
                    self._bridge.deliver_typed(item)
                if (failure := self._bridge.failure) is not None:
                    with self._lock:
                        self._failure = failure
                        self._closing = True
                        if self._recorder is not None and not self._recording_stopping:
                            self._recorder.fail(str(failure))
                    self._schedule_callback_close()
                    break

    def _schedule_callback_close(self) -> None:
        with self._lock:
            if (
                self._raw is None
                or self._bridge is None
                or self._bridge.failure is None
                or self._callback_cleanup_started
            ):
                return
            self._callback_cleanup_started = True
        Thread(
            target=self._close_after_callback,
            name="middy callback cleanup",
            daemon=True,
        ).start()

    def _close_after_callback(self) -> None:
        try:
            self.close()
        except INPUT_ERRORS as error:
            print(error, file=sys.stderr)

    def items(self) -> Generator[T]:
        if self._bridge is not None:
            raise midi.StateError("iteration is unavailable in callback mode")
        while True:
            try:
                item = self.receive(timeout=0.05)
            except midi.StateError:
                if self.failure is not None or not (self._closing or self.closed):
                    raise
                return
            if item is not None:
                yield item

    def batches(
        self, max_items: int
    ) -> Generator[list[messages.Message | events.ReceivedPacket]]:
        for item in self.items():
            if not isinstance(item, (messages.Message, events.ReceivedPacket)):
                continue
            batch: list[messages.Message | events.ReceivedPacket] = [item]
            if max_items > 1:
                with self._lock:
                    for ready in self._ready():
                        if isinstance(ready, (messages.Message, events.ReceivedPacket)):
                            batch.append(ready)
                            if len(batch) == max_items:
                                break
            yield batch

    def _ready(self, *, short_only: bool = False) -> Generator[T]:
        while True:
            if short_only:
                with self._queue.mutex:
                    if not self._queue.queue:
                        return
                    item = self._queue.queue[0]
                    if (
                        isinstance(item, events.StreamDiagnostic)
                        or input_size(item) > 3
                    ):
                        return
            try:
                item = self._queue.get_nowait()
            except Empty:
                return
            yield item

    def _trailing_loss(
        self, dropped: int | None = None
    ) -> events.StreamDiagnostic | None:
        if self._all:
            return None
        if dropped is None:
            dropped = self.dropped_packets
        lost = max(0, dropped - self._known_lost) + self._ignored_on_close
        if lost == 0:
            return None
        self._ignored_on_close = 0
        if self._decoder is not None:
            return self._decoder._skip_lost_packets(lost, "input dropped packets")
        diagnostic = _native.input_loss(self._stream, self._next_raw_packet, lost)
        self._next_raw_packet = min(self._next_raw_packet + lost, (1 << 64) - 1)
        return diagnostic

    def receive(
        self,
        *,
        timeout: float | None = None,
        cancel: events.Cancellation | None = None,
    ) -> T | None:
        _native.check_thread()
        if self._bridge is not None:
            raise midi.StateError("receive is unavailable in callback mode")
        deadline = None if timeout is None else monotonic() + timeout
        while True:
            if cancel is not None and cancel.cancelled:
                raise InterruptedError("MIDI receive cancelled")
            with self._lock:
                self._restore_queue()
                try:
                    return self._queue.get_nowait()
                except Empty:
                    pass
                if (failure := self.failure) is not None:
                    raise failure
                if (
                    not self._draining_recording
                    and (loss := self._trailing_loss()) is not None
                ):
                    self._accept([loss])
                    return self._queue.get_nowait()
            if self._closing or self.closed:
                raise midi.StateError("input is closed")
            remaining = 0.05 if deadline is None else min(0.05, deadline - monotonic())
            if remaining <= 0:
                return None
            self._queue.wait_for_item(remaining)

    def attach_recorder(
        self,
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
    ) -> archive.Recorder:
        if self._decoder is None:
            raise midi.StateError("recording requires decoded input (raw=False)")
        _native.check_thread()
        with self._lock:
            self._restore_queue()
            if (
                self._closing
                or (destination is not None and self.closed)
                or self._recorder is not None
                or self._recording_starting
            ):
                raise midi.StateError("recording is already active or input is closed")
            self._recording_starting = True
        try:
            recorder = archive.Recorder._for_input(
                destination,
                clock=self.clock,
                stream=self._stream,
                label=label,
                best_effort=best_effort,
                overwrite=overwrite,
                payload_limit=payload_limit,
                descriptor_limit=descriptor_limit,
                record_limit=record_limit,
                byte_limit=byte_limit,
                metrics=metrics,
            )
            with self._lock:
                closed = self._closing
                if not closed:
                    self._recording_in_memory = destination is None
                    if destination is None:
                        # Memory capture includes events buffered before attachment.
                        with self._queue.mutex:
                            buffered = list(self._queue.queue)
                        for item in buffered:
                            recorder._record_item(item)
                        if (failure := self.failure) is not None:
                            recorder.fail(str(failure))
                    with self._recording_changed:
                        self._recording_stopping = False
                        self._recorder = recorder
            if closed:
                recorder.fail("input closed while recording started")
                recorder.stop()
                raise midi.StateError("input closed while recording started")
            return recorder
        finally:
            with self._lock:
                self._recording_starting = False

    def _final_loss(self, dropped: int) -> events.StreamDiagnostic | None:
        assert self._raw is not None
        diagnostic = self._trailing_loss(dropped)
        if diagnostic is not None:
            self._accept([diagnostic])
        if self._recorder is not None and not self._recording_stopping:
            if self._all and (dropped > self._known_lost or self._ignored_on_close):
                self._recorder.fail("known input loss at recording/close boundary")
            if (failure := self._raw.worker_failure) is not None:
                self._recorder.fail(str(failure))
        self._ignored_on_close = 0
        return diagnostic

    def _end_recording_admission(
        self, recorder: archive.Recorder, dropped: int, pending: bool
    ) -> None:
        with self._lock:
            if self._recorder is not recorder or not self._draining_recording:
                return
            self._final_loss(dropped)
            if pending or (self._decoder is not None and self._decoder.pending):
                recorder.fail("recording ended with an unfinished message")
            self._seal_recording()

    def _seal_recording(self) -> None:
        with self._recording_changed:
            self._recording_stopping = True
            self._draining_recording = False
            self._recording_changed.notify_all()

    def stop_recording(self, *, timeout: float | str = 5.0) -> archive.RecordingReport:
        _native.check_thread()
        timeout = _native.checked_input_seconds(timeout, "timeout")
        deadline = monotonic() + timeout
        # A poll can request its cutoff while delivery holds the decode lock.
        with self._recording_changed:
            recorder = self._recorder
            if recorder is None:
                raise midi.StateError("no recording is attached")
            request = not self._recording_stopping and not self._draining_recording
            if request:
                self._draining_recording = True
        if request:
            assert self._raw is not None
            owner = ref(self)

            def complete(dropped: int, pending: bool) -> None:
                if (state := owner()) is not None:
                    state._end_recording_admission(recorder, dropped, pending)

            # The transport may complete synchronously when no packets are pending.
            self._raw.recording_cutoff(complete)
        with self._recording_changed:
            while self._draining_recording and self._recorder is recorder:
                remaining = deadline - monotonic()
                if remaining <= 0:
                    raise TimeoutError("timed out draining recording input")
                self._recording_changed.wait(min(remaining, TIMEOUT_MAX))
        return self._finish_recording(recorder, max(0.0, deadline - monotonic()))

    def _finish_recording(
        self, recorder: archive.Recorder, timeout: float | str = 5.0
    ) -> archive.RecordingReport:
        report = recorder.stop(timeout=timeout)
        with self._recording_changed:
            if self._recorder is recorder:
                self._recording_report = report
                self._recorder = None
        return report

    def close(self) -> None:
        _native.check_thread()
        with self._close_lock:
            if self._raw is None or self._closing and self._raw.closed:
                return
            with self._lock:
                self._restore_queue()
            self._failure = self.failure
            failure: BaseException | None = None
            try:
                self._raw.close()
            except BaseException as error:
                # Preserve a transport failure if recording cleanup also fails.
                failure = error
                if isinstance(error, Exception) and self._failure is None:
                    self._failure = error
            try:
                with self._lock:
                    self._closing = True
                    final_items: list[events.InputItem] = []
                    loss = self._final_loss(self._raw.dropped_packets)
                    if loss is not None:
                        final_items.append(loss)
                    if self._decoder is not None:
                        truncated = list(self._decoder.finish())
                        self._accept(truncated)
                        final_items.extend(truncated)
                    recorder = self._recorder
                    if recorder is not None:
                        if failure is not None and not self._recording_stopping:
                            recorder.fail(str(failure))
                        self._seal_recording()
                if self._bridge is not None:
                    self._deliver_callbacks(final_items)
                    self._bridge.retire()
                    self._bridge.drain()
                if recorder is not None:
                    self._finish_recording(recorder)
                    assert self._recording_report is not None
                    if (
                        not self._recording_report.complete
                        and not self._recording_in_memory
                    ):
                        raise OSError(self._recording_report.failure)
            except BaseException as error:
                if isinstance(error, Exception) and self._failure is None:
                    self._failure = error
                if failure is not None:
                    raise BaseExceptionGroup(
                        "MIDI close and recording cleanup both failed", [failure, error]
                    ) from None
                raise
            if failure is not None:
                raise failure

    def __enter__(self) -> _InputState[T]:
        if self.closed:
            raise midi.StateError("input is closed")
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        close_context(self.close, exc_value)

    def __del__(self) -> None:
        if (bridge := getattr(self, "_bridge", None)) is not None:
            bridge.retire()
        if (recorder := getattr(self, "_recorder", None)) is not None:
            recorder.fail("input was abandoned during recording")


def close_context(close: Callable[[], None], body_error: BaseException | None) -> None:
    try:
        close()
    except BaseException as close_error:
        if body_error is None:
            raise
        raise BaseExceptionGroup(
            "MIDI context body and close both failed", [body_error, close_error]
        ) from None


def validate_open(
    name: str = "", callback: Callable[..., object] | None = None
) -> None:
    _native.check_thread()
    if not isinstance(name, str):
        raise TypeError("virtual endpoint names must be strings")
    if "\0" in name:
        raise ValueError("virtual endpoint names must not contain NUL")
    if callback is None:
        return
    if not callable(callback):
        raise TypeError("MIDI callback must be callable")
    target = callback
    while isinstance(target, partial):
        target = target.func
    for c in (target, target.__call__):
        if (
            inspect.iscoroutinefunction(c)
            or inspect.isgeneratorfunction(c)
            or inspect.isasyncgenfunction(c)
        ):
            raise TypeError("MIDI callback must be synchronous and not a generator")
    signature_callback = callback
    if isinstance(inspect.getattr_static(type(target), "__call__", None), staticmethod):
        signature_callback = target.__call__
        if isinstance(callback, partial):
            signature_callback = partial(
                signature_callback, *callback.args, **callback.keywords
            )
    try:
        signature = inspect.signature(signature_callback)
    except (TypeError, ValueError):
        return
    try:
        signature.bind(object())
    except TypeError as error:
        raise TypeError(
            "MIDI callback must accept one positional input item"
        ) from error


def _forward_to(
    source: midi.Input | testing.Input,
    output: midi.PlaybackOutput,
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
        [messages.Message], messages.Message | Iterable[messages.Message | None] | None
    ]
    | None = None,
    pair_notes: bool = True,
) -> routing.Report:
    from . import routing

    route = routing.Route(
        name="forward",
        source=source.stream,
        destination="output",
        encoding=source.encoding,
        channel=channel,
        to_channel=to_channel,
        group=group,
        to_group=to_group,
        include_system=include_system,
    )
    router = routing.Router(routes=[route], reconnect_window=reconnect_window)
    if source.encoding != output.encoding:
        cause = ValueError("forwarding requires matching input and output encodings")
        failure = routing.RoutingError(str(cause))
        failure.report = router.snapshot()
        raise failure from cause
    return _native._run_forward(
        router,
        source,
        {"output": output},
        duration=duration,
        cancel=cancel,
        transform=transform,
        pair_notes=pair_notes,
    )


def input_size(item: object) -> int:
    if isinstance(item, events.ReceivedPacket):
        return (
            len(item.packet.words) * 4
            if isinstance(item.packet, midi.UmpWords)
            else len(item.packet)
        )
    return _native.live_size(cast(messages.Message | events.StreamDiagnostic, item))


INPUT_ERRORS = (_native.MidiError, OSError)
