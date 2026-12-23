"""Caller-driven discovery polling. Import and construction start no clients."""

from __future__ import annotations

from os import PathLike
from typing import Literal, Self

from pydantic import Field, PrivateAttr, field_validator

from . import _core, _units, midi, topology
from ._resource import ResourceModel


class Poller(ResourceModel, frozen=True):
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
        try:
            return self._state.poll(self._ports)
        finally:
            if self.closed:
                self.close()

    def snapshot(self) -> topology.Report:
        return self._state.snapshot()

    @property
    def closed(self) -> bool:
        return self._state.closed

    def close(self) -> None:
        """Release owned client references through their existing retirement path."""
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
