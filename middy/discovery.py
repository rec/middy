"""Poll for port changes on demand. Construction starts no MIDI clients."""

from __future__ import annotations

from os import PathLike
from typing import TYPE_CHECKING, Literal, Self

from pydantic import Field, PrivateAttr, field_validator

from . import _core, _help, _units, midi, topology
from ._resource import ResourceModel


@_help.public_class
class Poller(ResourceModel, frozen=True):
    """Compare input and output scans with the previous generation. Configure
    the encoding, backend and history limits before polling. Scans run in
    subprocesses by default.

    >>> import middy as md

    >>> with md.discovery.Poller(encoding=md.Encoding.Midi1Bytes) as ports:
    ...     assert ports.snapshot().generation == 0

    Call poll() to scan for ports. Read snapshot() between scans to inspect
    the most recent result without contacting the backend.

    Keyword arguments

        encoding
            Wire representation, either MIDI 1 bytes or UMP words.
        backend
            MIDI implementation used to communicate with the operating
            system.
        subprocess
            Run native MIDI operations in a separate process.
        subprocess_worker
            Choose the 'python' or 'rust' worker.
        subprocess_executable
            Path to the worker executable, if supplied.
        timeout
            Maximum wait in seconds or a time expression such as '500 ms'.
        port_limit
            Maximum number of ports per scan.
        detail_limit
            Maximum number of changes retained for one scan.
        history_limit
            Maximum number of deltas kept in the report.
    """

    encoding: midi.Encoding
    backend: midi.Backend | None = None
    subprocess: bool = True
    subprocess_worker: Literal["python", "rust"] = "python"
    subprocess_executable: str | PathLike[str] | None = None
    timeout: float = Field(default=5.0, gt=0, allow_inf_nan=False)
    port_limit: int = Field(default=256, gt=0)
    detail_limit: int = Field(default=128, gt=0)
    history_limit: int = Field(default=128, gt=0)

    _state: _core.DiscoveryPollState = PrivateAttr()
    _input: midi.Input | None = PrivateAttr(default=None)
    _output: midi.Output | None = PrivateAttr(default=None)

    if TYPE_CHECKING:

        def __init__(
            self,
            *,
            encoding: midi.Encoding,
            backend: midi.Backend | None = None,
            subprocess: bool = True,
            subprocess_worker: Literal["python", "rust"] = "python",
            subprocess_executable: str | PathLike[str] | None = None,
            timeout: float | str = 5.0,
            port_limit: int = 256,
            detail_limit: int = 128,
            history_limit: int = 128,
        ) -> None: ...

    @field_validator("port_limit", "detail_limit", "history_limit", mode="before")
    @classmethod
    def _limits(cls, value: object) -> object:
        if type(value) is not int:
            raise ValueError("expected a built-in integer")
        return value

    @field_validator("timeout", mode="before")
    @classmethod
    def _seconds(cls, value: object) -> object:
        if isinstance(value, bool) or not isinstance(value, (int, float, str)):
            raise ValueError("timeout must be seconds or a unit expression")
        return _units.real(value, "second")

    def model_post_init(self, context: object) -> None:
        self._state = _core.DiscoveryPollState(
            self.encoding, self.port_limit, self.detail_limit, self.history_limit
        )

    def poll(self) -> topology.Report:
        """Scan for ports and return the updated topology report. A failed scan
        preserves the last complete snapshot.
        """
        try:
            return self._state.poll(self._ports)
        finally:
            if self.closed:
                self.close()

    def snapshot(self) -> topology.Report:
        """Return the last report without scanning the system again."""
        return self._state.snapshot()

    @property
    def closed(self) -> bool:
        """Whether the resource has been closed."""
        return self._state.closed

    def close(self) -> None:
        """Release the owned input and output clients."""
        self._state.close()
        self._input = None
        self._output = None

    def __enter__(self) -> Self:
        if self.closed:
            raise ValueError("discovery poller is closed")
        return self

    def __exit__(self, *args: object) -> None:
        self.close()

    def _ports(self, direction: str) -> list[midi.Port]:
        if direction == "input":
            if self._input is None:
                self._input = midi.Input(
                    encoding=self.encoding,
                    backend=self.backend,
                    subprocess=self.subprocess,
                    subprocess_worker=self.subprocess_worker,
                    subprocess_executable=self.subprocess_executable,
                    timeout=self.timeout,
                )
            return self._input.ports()
        if self._output is None:
            self._output = midi.Output(
                encoding=self.encoding,
                backend=self.backend,
                subprocess=self.subprocess,
                subprocess_worker=self.subprocess_worker,
                subprocess_executable=self.subprocess_executable,
                timeout=self.timeout,
            )
        return self._output.ports()
