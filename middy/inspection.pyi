"""Inspect recorded or live MIDI traffic. If reading fails, counts cover
the verified prefix. Check completion before comparing totals.
Completion alone says nothing about lost traffic or whether replay is safe.
"""

from collections.abc import Callable
from os import PathLike
from typing import BinaryIO, Literal

from . import archive, events, messages, metrics, midi, notes, smf, testing

def run(
    monitor: Monitor,
    receiver: midi.Input | testing.Input,
    *,
    callback: Callable[[MonitorEntry], None] | None = None,
    duration: float | str | None = None,
    cancel: events.Cancellation | None = None,
    metrics: bool = False,
) -> MonitorReport:
    """Run a fresh monitor without closing its input. Open the input first.
    If it follows ports, exactly one port must match when monitoring starts.
    Silent ports count. The monitor uses that port's stream and clock.
    The optional callback receives typed entries including loss
    notifications. Callbacks must not reenter the monitor.

    Known loss resets interpretation and monitoring continues. Terminal
    failures raise an error. Take a snapshot to inspect progress afterward.

    Keyword arguments

        callback
            Function called for each monitor entry. Keep it short and do not
            reenter the monitor.
        duration
            How long to run, in seconds or as a time expression. Omit to run
            until stopped.
        cancel
            Pass a Cancellation object. Call its cancel() method to stop the
            operation.
        metrics
            Collect additional timing and resource measurements.

    Returns

        A MonitorReport. Compare the number of messages that passed the
        filters with any loss reported by the input.

    See also

        Monitor.feed, Monitor.snapshot, inspect_file
    """

class Monitor:
    """Filter incoming traffic and optionally retain interpretations and
    timing metrics.

    Keyword arguments

        stream
            Identifier linking observations from the same source.
        clock
            Clock that defines the origin and units of the timestamps.
        encoding
            Wire representation, either MIDI 1 bytes or UMP words.
        types
            Message kinds to include in monitoring.
        channel
            MIDI channel from 1 to 16 when assigned.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        detail_limit
            Maximum number of detailed entries to retain.
    """
    def __init__(
        self,
        *,
        stream: str,
        clock: events.Clock,
        encoding: midi.Encoding = midi.Encoding.Midi1Bytes,
        types: list[str] = [],
        channel: int | None = None,
        group: int | None = None,
        detail_limit: int = 128,
    ) -> None: ...
    def feed(self, item: events.InputItem) -> MonitorEntry | None:
        """Process one item and return an entry when it passes the monitor
        filters.
        """
    def observe_drops(self, total: int) -> MonitorEntry | None:
        """Supply the cumulative transport drop count and report changes."""
    def snapshot(self) -> MonitorReport:
        """Return the current observations without clearing them."""

class MonitorEntry:
    """One message, diagnostic or transport loss update. The monitor keeps no
    payload history.
    """
    @property
    def kind(self) -> Literal["event", "diagnostic", "loss_counter"]:
        """Category of this entry or timing problem."""
    @property
    def message(self) -> messages.Message | None:
        """Message that passed the filter, when present."""
    @property
    def diagnostic(self) -> events.StreamDiagnostic | None:
        """Input diagnostic associated with this entry."""
    @property
    def transport_drop_total(self) -> int | None:
        """Cumulative packet loss reported by the transport."""
    @property
    def observations(self) -> list[events.Observation]:
        """Interpretations produced by this input item."""
    @property
    def note_state(self) -> list[notes.ChannelState]:
        """Note and pedal counts observed up to this point."""

class MonitorReport:
    """Inspection results with filter counts, loss and delivery measurements."""
    @property
    def inspection(self) -> Report:
        """Inspection totals for the monitored traffic."""
    @property
    def filtered(self) -> int:
        """Input items excluded by the monitor's filters."""
    @property
    def diagnostics(self) -> int:
        """Number of stream diagnostics encountered."""
    @property
    def transport_drops(self) -> int:
        """Packet losses reported by the transport."""
    @property
    def interrupted(self) -> bool:
        """Whether monitoring was interrupted before normal completion."""
    @property
    def delivery(self) -> metrics.DeliveryReport | None:
        """Interarrival measurements when metrics are enabled."""

def inspect_file(
    source: str | PathLike[str] | BinaryIO,
    *,
    format: Literal["archive", "smf", "syx", "clip"],
    payload_limit: int | str = 1_048_576,
    preserve_unknown: bool = False,
    detail_limit: int = 128,
) -> Report:
    """Read a file and summarize its records, message types, timing and
    losses.

    >>> import middy as md

    >>> md.write([md.SysEx(bytes([125, 1]))], 'patch.syx')
    >>> report = md.inspection.inspect_file('patch.syx', format='syx')
    >>> assert report.complete and report.records == 1

    Read the completion flag and any failure before relying on the counts.

    Keyword arguments

        format
            Choose 'archive', 'smf', 'syx' or 'clip' to match the input.
        payload_limit
            Maximum size of one payload in bytes.
        preserve_unknown
            Whether to keep unknown records as opaque data.
        detail_limit
            Maximum number of detailed entries to retain.
    """

class Report:
    """Counts and bounded timing details for the observed input."""
    @property
    def note_state(self) -> notes.Report:
        """Note and pedal counts observed up to this point."""
    @property
    def source_counts(self) -> dict[str, int]:
        """Record counts grouped by source."""
    @property
    def timing_segments(self) -> list[TimingSegment]:
        """Retained continuous timing intervals by source."""
    @property
    def timing_diagnostics(self) -> list[TimingDiagnostic]:
        """Retained problems in timestamp order or continuity."""
    @property
    def timestamp_regressions(self) -> int:
        """Number of backward timestamp steps across segments."""
    @property
    def omitted_segments(self) -> int:
        """Timing segments beyond the detail limit."""
    @property
    def omitted_diagnostics(self) -> int:
        """Count of diagnostics beyond the retained detail limit."""
    @property
    def complete(self) -> bool:
        """Whether processing reached a successful end."""
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""
    @property
    def records(self) -> int:
        """Number of records processed."""
    @property
    def message_counts(self) -> dict[str, int]:
        """Message counts grouped by type."""
    @property
    def clocks(self) -> list[events.Clock]:
        """Clock declarations encountered."""
    @property
    def streams(self) -> list[archive.Stream]:
        """Stream declarations encountered."""
    @property
    def smf_header(self) -> smf.Header | None:
        """Standard MIDI File header, when present."""
    @property
    def track_records(self) -> dict[int, int]:
        """Record counts by track number."""
    @property
    def gap_records(self) -> int:
        """Count of explicit loss records."""
    @property
    def lost_events(self) -> int:
        """Total loss reported by gaps."""
    @property
    def discontinuities(self) -> int:
        """Explicit breaks in stream continuity."""
    @property
    def untimed_events(self) -> int:
        """Events without a timestamp."""
    @property
    def opaque_records(self) -> int:
        """Records with uninterpreted payloads."""

class TimingSegment:
    """Timing statistics for one continuous portion of a source's history."""
    @property
    def source(self) -> str:
        """Source stream associated with this timing observation."""
    @property
    def clock_identity(self) -> str | None:
        """Clock used by this segment, when known."""
    @property
    def number(self) -> int:
        """Segment identifier within the timing history."""
    @property
    def events(self) -> int:
        """Events counted in this segment."""
    @property
    def untimed(self) -> int:
        """Segment events without a timestamp."""
    @property
    def first(self) -> int | None:
        """First timestamp observed in ticks."""
    @property
    def last(self) -> int | None:
        """Last timestamp observed in ticks."""
    @property
    def minimum(self) -> int | None:
        """Smallest timestamp in ticks."""
    @property
    def maximum(self) -> int | None:
        """Largest timestamp in ticks."""
    @property
    def regressions(self) -> int:
        """Backward timestamp steps within the segment."""

class TimingDiagnostic:
    """Timing problem associated with a source and record position."""
    @property
    def source(self) -> str:
        """Source stream associated with this timing observation."""
    @property
    def record(self) -> int:
        """Record position where the problem was detected, when available."""
    @property
    def kind(self) -> str:
        """Category of this entry or timing problem."""

def compare_files(
    left: str | PathLike[str] | BinaryIO,
    right: str | PathLike[str] | BinaryIO,
    *,
    format: Literal["archive", "smf", "syx", "clip"],
    source_map: dict[str, str] | None = None,
    clock_map: dict[str, str] | None = None,
    ignore_timestamps: bool = False,
    tick_tolerance: int | str = 0,
    payload_limit: int | str = 1_048_576,
    detail_limit: int = 128,
    preserve_unknown: bool = False,
) -> ComparisonReport:
    """Compare records from two sources and retain a bounded set of
    differences.

    >>> import middy as md

    >>> patch = md.SysEx(bytes([125, 1]))
    >>> md.write([patch], 'original.syx')
    >>> md.write([patch], 'copy.syx')
    >>> comparison = md.inspection.compare_files(
    ...     'original.syx', 'copy.syx', format='syx'
    ... )
    >>> assert comparison.equal

    Keyword arguments

        format
            Choose 'archive', 'smf', 'syx' or 'clip' to match the input.
        source_map
            Match stream identifiers in the left archive to identifiers in
            the right archive.
        clock_map
            Correspondence between clock identities in the two sources.
        ignore_timestamps
            Exclude timestamp differences from the comparison.
        tick_tolerance
            Maximum permitted difference in tick positions.
        payload_limit
            Maximum size of one payload in bytes.
        detail_limit
            Maximum number of detailed entries to retain.
        preserve_unknown
            Whether to keep unknown records as opaque data.
    """

class ComparisonReport:
    """Comparison outcome with separate completion and failure details for
    each file.
    """
    @property
    def equal(self) -> bool:
        """Whether the inputs compared equal under the selected rules."""
    @property
    def left_complete(self) -> bool:
        """Whether the first source completed successfully."""
    @property
    def right_complete(self) -> bool:
        """Whether the second source completed successfully."""
    @property
    def left_failure(self) -> str | None:
        """Error encountered while reading the first source, if any."""
    @property
    def right_failure(self) -> str | None:
        """Error encountered while reading the second source, if any."""
    @property
    def left_records(self) -> int:
        """Records read from the first source."""
    @property
    def right_records(self) -> int:
        """Records read from the second source."""
    @property
    def differences(self) -> int:
        """Total mismatches, including those beyond the example limit."""
    @property
    def examples(self) -> list[Difference]:
        """Retained sample differences."""

class Difference:
    """Location and explanation of one mismatch."""
    @property
    def record(self) -> int | None:
        """Zero-based record position. An absent position identifies the SMF
        header.
        """
    @property
    def reason(self) -> str:
        """Explanation of the reported outcome."""

class Observer:
    """Accumulate an inspection report from caller-supplied input.

    Keyword arguments

        stream
            Identifier linking observations from the same source.
        clock
            Clock that defines the origin and units of the timestamps.
        detail_limit
            Maximum number of detailed entries to retain.
    """
    def channel_states(
        self, *, channel: int, group: int | None = None
    ) -> list[notes.ChannelState]:
        """Read note observations for one source, group and channel.

        Keyword arguments

            channel
                MIDI channel from 1 to 16 when assigned.
            group
                UMP group from 1 to 16 when present. Ungrouped MIDI has no
                group.
        """
    def __init__(
        self, *, stream: str, clock: events.Clock, detail_limit: int = 128
    ) -> None: ...
    def feed(self, item: events.InputItem) -> None:
        """Add one message or diagnostic to the inspection totals."""
    def loss_counter_changed(self) -> None:
        """Break observation history without adding asynchronous losses to
        potentially overlapping sequence gaps.
        """
    def snapshot(self) -> Report:
        """Return the current observations without clearing them."""
