"""Structured progress for compound messages and broadcasts."""

from __future__ import annotations

from typing import TYPE_CHECKING, cast

from . import _help
from .midi import MidiError, SendError

if TYPE_CHECKING:
    from .events import PortInfo


@_help.public_class
class NoteRangeError(MidiError, ValueError):
    """A transposition in fail mode would move a note outside the selected
    range.
    """

    @property
    def number(self) -> int:
        """Requested MIDI number before applying the range policy."""
        return cast(int, self.args[1])

    @property
    def min(self) -> int:
        """Lowest permitted note number."""
        return cast(int, self.args[2])

    @property
    def max(self) -> int:
        """Highest permitted note number."""
        return cast(int, self.args[3])

    def __str__(self) -> str:
        return str(self.args[0]) if self.args else ""


@_help.public_class
class WorkerTimeoutError(MidiError, TimeoutError):
    """A MIDI worker operation exceeded its deadline."""


@_help.public_class
class BroadcastSendError(SendError):
    """Broadcast interrupted at one port. Check completed ports before
    retrying.
    """

    def __init__(
        self,
        message: str,
        completed_ports: list[PortInfo],
        failed_port: PortInfo,
        total_ports: int,
    ) -> None:
        super().__init__(message, completed_ports, failed_port, total_ports)

    @property
    def completed_ports(self) -> list[PortInfo]:
        """Ports reached before the failed broadcast send."""
        return list(cast("list[PortInfo]", self.args[1]))

    @property
    def failed_port(self) -> PortInfo:
        """Port where the broadcast stopped."""
        return cast("PortInfo", self.args[2])

    @property
    def total_ports(self) -> int:
        """Number of destinations selected for the broadcast."""
        return cast(int, self.args[3])

    def __str__(self) -> str:
        return str(self.args[0])


@_help.public_class
class CompoundSendError(SendError):
    """A compound send failed. Some component messages may have reached the
    device.
    """

    def __init__(
        self, message: str, completed_messages: int | None, total_messages: int
    ) -> None:
        super().__init__(message, completed_messages, total_messages)

    @property
    def completed_messages(self) -> int | None:
        """Number of component sends known to have succeeded, when available."""
        return cast(int | None, self.args[1])

    @property
    def total_messages(self) -> int:
        """Number of component messages in the original send."""
        return cast(int, self.args[2])

    def __str__(self) -> str:
        return str(self.args[0])
