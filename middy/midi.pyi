"""Decoded or raw MIDI input and message output over the shared Rust transport."""

from collections.abc import Callable, Generator, Iterable, Iterator
from os import PathLike
from pathlib import Path
from types import TracebackType
from typing import ClassVar, Literal, overload

from . import archive, events, messages, metrics
from ._resource import ResourceModel

__version__: str

def set_scan_interval(interval: float | str) -> None: ...
def scan_status() -> list[ScanStatus]: ...

class ScanStatus:
    @property
    def backend(self) -> Backend: ...
    @property
    def input(self) -> bool: ...
    @property
    def last_success_age(self) -> float | None: ...
    @property
    def error(self) -> str | None: ...
    @property
    def worker_program(self) -> Path | None: ...
    @property
    def worker_args(self) -> list[str] | None: ...
    @property
    def worker_timeout(self) -> float | None: ...

class Encoding:
    Midi1Bytes: ClassVar[Encoding]
    Ump: ClassVar[Encoding]

class Backend:
    CoreMidi: ClassVar[Backend]
    CoreMidiUmp: ClassVar[Backend]
    AlsaSeq: ClassVar[Backend]
    AlsaSeqUmp: ClassVar[Backend]
    AlsaRaw: ClassVar[Backend]
    AlsaRawUmp: ClassVar[Backend]
    WinMm: ClassVar[Backend]
    WindowsMidiServices: ClassVar[Backend]

class TimestampMode:
    Absolute: ClassVar[TimestampMode]
    Off: ClassVar[TimestampMode]

class UmpPacket:
    def __init__(self, *, words: list[int] | tuple[int, ...]) -> None: ...
    @property
    def words(self) -> tuple[int, ...]: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

def compiled_backends() -> list[Backend]: ...

class MidiError(RuntimeError): ...
class CapabilityError(MidiError): ...
class InitError(MidiError): ...
class PortInfoError(MidiError): ...
class ConnectError(MidiError): ...
class SendError(MidiError): ...

class BroadcastSendError(SendError):
    def __init__(
        self,
        message: str,
        completed_ports: list[events.PortInfo],
        failed_port: events.PortInfo,
        total_ports: int,
    ) -> None: ...
    @property
    def completed_ports(self) -> list[events.PortInfo]: ...
    @property
    def failed_port(self) -> events.PortInfo: ...
    @property
    def total_ports(self) -> int: ...

class CompoundSendError(SendError):
    def __init__(
        self, message: str, completed_messages: int | None, total_messages: int
    ) -> None: ...
    @property
    def completed_messages(self) -> int | None: ...
    @property
    def total_messages(self) -> int: ...

class StateError(MidiError): ...
class CallbackThreadError(MidiError): ...
class NativePanicError(MidiError): ...
class ResourceError(MidiError): ...
class WorkerError(MidiError): ...
class WorkerTimeoutError(MidiError, TimeoutError): ...

class Port:
    @property
    def name(self) -> str: ...
    @property
    def backend(self) -> Backend: ...
    @property
    def backend_id(self) -> int: ...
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
    """Iteration raises OSError after the retained records if capture is incomplete."""

    records: list[_Record]
    report: archive.RecordingReport
    def __init__(
        self, *, records: list[_Record], report: archive.RecordingReport
    ) -> None: ...
    def __iter__(self) -> Iterator[_Record]: ...

class AttachedRecording:
    @property
    def records(self) -> list[_Record] | None: ...
    def take_records(self) -> list[_Record] | None: ...
    @property
    def failure(self) -> str | None: ...
    @property
    def pressure(self) -> metrics.Pressure | None: ...

class Input[T = events.InputItem](ResourceModel):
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
        self,
        duration: float | str,
    ) -> Recording: ...
    def ports(self) -> list[Port]: ...
    @property
    def worker_failure(self) -> Exception | None: ...
    def connect(
        self, port: Port, callback: Callable[[T], object] | None = None
    ) -> Input[T]: ...
    def open(self, callback: Callable[[T], object] | None = None) -> Input[T]: ...
    def create_virtual(
        self, name: str, callback: Callable[[T], object] | None = None
    ) -> Input[T]: ...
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
    def items(self) -> Generator[T]: ...
    @property
    def stream(self) -> str: ...
    @property
    def clock(self) -> events.Clock: ...
    @property
    def closed(self) -> bool: ...
    @property
    def dropped_packets(self) -> int: ...
    @property
    def last_packet_time(self) -> float | None: ...
    @property
    def failure(self) -> BaseException | None: ...
    @property
    def recording_report(self) -> archive.RecordingReport | None: ...
    def receive(
        self,
        *,
        timeout: float | str | None = None,
        cancel: events.Cancellation | None = None,
    ) -> T | None: ...
    def start_recording(
        self,
        destination: str | PathLike[str] | None = None,
        *,
        label: str = "",
        best_effort: bool = False,
        overwrite: bool = False,
        payload_limit: int | str = 1_048_576,
        descriptor_limit: int = 4_096,
        record_limit: int = 128,
        byte_limit: int | str = 8_388_608,
        metrics: bool = False,
    ) -> AttachedRecording: ...
    def stop_recording(
        self, *, timeout: float | str = 5.0
    ) -> archive.RecordingReport: ...
    def close(self) -> None: ...

class Output(ResourceModel, frozen=False):
    @property
    def channel(self) -> int | None: ...
    @property
    def bpm(self) -> int | float | None: ...
    @bpm.setter
    def bpm(self, value: int | float | str | None) -> None: ...
    @property
    def sequence_limit(self) -> int: ...
    @property
    def sequence_byte_limit(self) -> int: ...
    @property
    def port(self) -> str | tuple[str, ...] | None: ...
    @property
    def encoding(self) -> Encoding: ...
    @property
    def backend(self) -> Backend | None: ...
    @property
    def subprocess(self) -> bool: ...
    @property
    def subprocess_worker(self) -> Literal["python", "rust"]: ...
    @property
    def subprocess_executable(self) -> str | None: ...
    @property
    def timeout(self) -> float: ...
    def __init__(
        self,
        *,
        channel: int | None = None,
        bpm: int | float | str | None = None,
        sequence_limit: int = 65_536,
        sequence_byte_limit: int = 67_108_864,
        port: str | Iterable[str] | None = None,
        encoding: Encoding = Encoding.Midi1Bytes,
        backend: Backend | None = None,
        subprocess: bool = False,
        subprocess_worker: Literal["python", "rust"] = "python",
        subprocess_executable: str | PathLike[str] | None = None,
        timeout: float | str = 5.0,
    ) -> None: ...
    def send(
        self,
        *values: messages.NoteOnOff
        | messages.Chord
        | messages.Rest
        | messages.Message
        | bytes
        | bytearray
        | memoryview
        | UmpPacket
        | Iterable[object],
        origin: events.Timestamp | None = None,
        mappings: list[events.ClockMapping]
        | tuple[events.ClockMapping, ...]
        | None = None,
        cancel: events.Cancellation | None = None,
        allow_rounding: bool = False,
        metrics: bool = False,
    ) -> events.PlaybackReport: ...
    def silence(
        self, channels: Iterable[int] | None = None, *, group: int = 1
    ) -> None: ...
    def ports(self) -> list[Port]: ...
    @property
    def worker_failure(self) -> Exception | None: ...
    def connect(self, port: Port) -> Output: ...
    def open(self) -> Output: ...
    def create_virtual(self, name: str) -> Output: ...
    def __enter__(self) -> Output: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None: ...
    @property
    def closed(self) -> bool: ...
    def close(self) -> None: ...
