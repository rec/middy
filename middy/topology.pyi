"""Compare successive port lists. Identical endpoint descriptions can occur
more than once, so changes retain counts.
"""

from typing import Literal

from . import midi

class Endpoint:
    """Description of one port including direction, backend and encoding.

    Keyword arguments

        backend
            MIDI implementation used to communicate with the operating
            system.
        encoding
            Wire representation, either MIDI 1 bytes or UMP words.
        direction
            Whether MIDI enters or leaves the client through this endpoint.
        backend_id
            Numeric identifier assigned by the backend.
        name
            Human-readable name supplied by the device or backend.
    """
    @staticmethod
    def from_port(port: midi.Port) -> Endpoint:
        """Copy the identifying information from a discovered port."""
    def __init__(
        self,
        *,
        backend: str,
        encoding: midi.Encoding,
        direction: Literal["input", "output"],
        backend_id: int,
        name: str,
    ) -> None: ...
    @property
    def backend(self) -> str:
        """MIDI implementation used to communicate with the operating system."""
    @property
    def encoding(self) -> midi.Encoding:
        """Wire representation, either MIDI 1 bytes or UMP words."""
    @property
    def direction(self) -> str:
        """Whether MIDI enters or leaves the client through this endpoint."""
    @property
    def backend_id(self) -> int:
        """Numeric identifier assigned by the backend."""
    @property
    def name(self) -> str:
        """Human-readable name supplied by the device or backend."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class PortCount:
    """Number of ports with the same endpoint description."""
    @property
    def endpoint(self) -> Endpoint:
        """Description shared by the counted ports."""
    @property
    def count(self) -> int:
        """Number of matching endpoints represented by this entry."""

class Change:
    """Addition or removal of one or more matching ports."""
    @property
    def kind(self) -> str:
        """Whether matching ports appeared or disappeared."""
    @property
    def endpoint(self) -> Endpoint:
        """Description shared by the counted ports."""
    @property
    def count(self) -> int:
        """Number of matching endpoints represented by this entry."""

class Delta:
    """Changes between two successive generations."""
    @property
    def generation(self) -> int:
        """Sequence number of the scan."""
    @property
    def added(self) -> int:
        """Total ports added during this scan."""
    @property
    def removed(self) -> int:
        """Total ports removed during this scan."""
    @property
    def changes(self) -> list[Change]:
        """Retained changes grouped by endpoint."""
    @property
    def omitted_changes(self) -> int:
        """Changes omitted because the detail limit was reached."""

class Report:
    """Current port counts with a bounded history of changes."""
    @property
    def generation(self) -> int:
        """Sequence number of the scan."""
    @property
    def port_count(self) -> int:
        """Total observed ports, including duplicates."""
    @property
    def ports(self) -> list[PortCount]:
        """Current counts grouped by endpoint."""
    @property
    def last(self) -> Delta | None:
        """Most recent delta, if a scan has been observed."""
    @property
    def history(self) -> list[Delta]:
        """Retained changes from earlier scans."""
    @property
    def omitted_history(self) -> int:
        """Deltas omitted from the bounded history."""
    @property
    def stopped(self) -> bool:
        """Whether the tracker has stopped accepting scans."""
    @property
    def reason(self) -> str | None:
        """Explanation of the reported outcome."""

class Tracker:
    """Compare caller-supplied scans within the configured port and detail
    limits.

    The first scan sets the baseline. Each later report compares a complete
    scan with the preceding one.

    >>> import middy as md

    >>> tracker = md.topology.Tracker()
    >>> keyboard = md.topology.Endpoint(
    ...     backend='test', encoding=md.Encoding.Midi1Bytes,
    ...     direction='input', backend_id=1, name='Keyboard'
    ... )
    >>> tracker.observe([keyboard])
    >>> assert tracker.observe([]).last.removed == 1

    Keyword arguments

        port_limit
            Maximum number of ports per scan.
        detail_limit
            Maximum number of detailed entries to retain.
        history_limit
            Maximum number of changes retained in the history.
    """
    def __init__(
        self,
        *,
        port_limit: int = 256,
        detail_limit: int = 128,
        history_limit: int = 128,
    ) -> None: ...
    def observe(self, ports: list[Endpoint]) -> Report:
        """Supply a complete port list for the next scan. A rejected scan leaves
        the previous observation intact.
        """
    def stop(self, reason: str) -> None:
        """End tracking and record why it stopped."""
    def snapshot(self) -> Report:
        """Return the current observations without clearing them."""
