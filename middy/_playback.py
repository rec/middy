"""Adapt Python playback sources to the Rust deadline scheduler."""

from __future__ import annotations

from collections.abc import Iterable, Iterator
from fractions import Fraction
from itertools import chain
from typing import TYPE_CHECKING, NamedTuple, cast

from . import _native, _units, archive, events, messages, midi

if TYPE_CHECKING:
    from ._clients import PlaybackOutput


class MpeStep(NamedTuple):
    message: messages.Message
    prepared: bytes | midi.UmpPacket | tuple[bytes, ...]
    start: int | None
    end: bool


def timeline(
    output: PlaybackOutput,
    values: Iterable[object],
    origin: events.Timestamp | None,
    mappings: list[events.ClockMapping] | tuple[events.ClockMapping, ...] | None,
    allow_rounding: bool,
    cancel: events.Cancellation | None,
    beat_period: Fraction,
) -> Iterator[tuple[int, object, bool, int | None]]:
    elapsed = Fraction(0)
    pending: list[object] = []
    timing = _native.SourceTiming(output.sequence_limit)
    for v in values:
        if cancel is not None and cancel.cancelled:
            return
        if v is None:
            continue
        if isinstance(
            v,
            (
                messages.Message,
                events.Clock,
                archive.Stream,
                archive.Metadata,
                archive.Gap,
                archive.Discontinuity,
                archive.Opaque,
                messages.NoteOnOff,
                messages.Chord,
                messages.Rest,
                bytes,
                bytearray,
                memoryview,
                midi.UmpPacket,
                int,
                float,
                str,
            ),
        ):
            if not timing.accept(False if _playable(v) else None):
                continue
            pending.append(v)
            if len(pending) > output.sequence_limit:
                raise ValueError("untimed playback exceeds the sequence limit")
            continue
        if pending:
            plan, elapsed = _prepare_sequence(output, pending, elapsed, beat_period)
            yield from _batch(plan)
            plan.clear()
            pending.clear()
        timing = _native.SourceTiming(output.sequence_limit)
        source = _source_items(output, cast(Iterable[object], v), cancel)
        try:
            first = next(source)
        except StopIteration:
            continue
        items = chain((first,), source)
        if not isinstance(first, messages.Message) or first.timestamp is None:
            plan, elapsed = _prepare_sequence(output, items, elapsed, beat_period)
            if cancel is not None and cancel.cancelled:
                return
            yield from _batch(plan)
            plan.clear()
            continue
        base = elapsed
        planner = events.PlaybackPlan(
            origin=origin or first.timestamp,
            mappings=mappings,
            allow_rounding=allow_rounding,
        )
        for m in cast(Iterable[messages.Message], items):
            resolved = _native.resolve_output_channel(m, output.channel)
            planned = planner.deadline(cast(messages.Message, resolved))
            error = planned.rounding_error_ns
            offset_ns = planned.delay_ns - Fraction(error.numerator, error.denominator)
            elapsed = base + offset_ns / 1_000_000_000
            deadline_ns = elapsed * 1_000_000_000
            deadline = round(deadline_ns)
            if deadline > 2**64 - 1:
                raise ValueError("delay exceeds scheduler range")
            prepared = _native.prepare_output(output.encoding, resolved)
            yield (
                deadline,
                prepared,
                deadline_ns.denominator != 1,
                None,
            )
    if pending:
        plan, elapsed = _prepare_sequence(output, pending, elapsed, beat_period)
        yield from _batch(plan)


def _batch(
    plan: list[tuple[int, object, bool]],
) -> Iterator[tuple[int, object, bool, int | None]]:
    end = plan[-1][0]
    for index, (deadline, value, rounded) in enumerate(plan):
        yield deadline, value, rounded, end if index == 0 else None


def _source_items(
    output: PlaybackOutput,
    source: Iterable[object],
    cancel: events.Cancellation | None,
) -> Iterator[object]:
    timing = _native.SourceTiming(output.sequence_limit)
    for item in source:
        if cancel is not None and cancel.cancelled:
            return
        if item is None:
            continue
        timestamped = (
            isinstance(item, messages.Message) and item.timestamp is not None
            if _playable(item)
            else None
        )
        if timing.accept(timestamped):
            yield item


def _playable(item: object) -> bool:
    if isinstance(item, events.StreamDiagnostic):
        raise OSError(
            f"{item.stream}: {item.kind} at packet {item.packet} "
            f"(lost {item.lost}): {item.reason}"
        )
    if isinstance(item, archive.Gap):
        raise ValueError("cannot replay across input loss")
    if isinstance(item, archive.Discontinuity):
        raise ValueError("cannot replay across a discontinuity")
    if isinstance(item, archive.Opaque):
        raise ValueError("cannot replay an unknown archive record")
    return not isinstance(item, (events.Clock, archive.Stream, archive.Metadata))


def _prepare_sequence(
    output: PlaybackOutput,
    values: Iterable[object],
    elapsed: Fraction,
    beat_period: Fraction,
) -> tuple[list[tuple[int, object, bool]], Fraction]:
    timeline: list[tuple[int, object, bool]] = []
    remaining_bytes = output.sequence_byte_limit
    for index, v in enumerate(values):
        if index >= output.sequence_limit:
            raise ValueError("untimed playback exceeds the sequence limit")
        deadline = round(elapsed * 1_000_000_000)
        rounded = (elapsed * 1_000_000_000).denominator != 1
        if isinstance(v, (messages.NoteOnOff, messages.Chord)):
            planned, duration, members = _native.schedule_notes(
                v,
                beat_period,
                output.channel,
                output.sequence_limit - len(timeline),
                output.encoding,
            )
            for index, (offset, message) in enumerate(planned):
                at_ns = (elapsed + Fraction(*offset)) * 1_000_000_000
                prepared = _native.prepare_output(output.encoding, message)
                remaining_bytes -= _native.prepared_size(prepared)
                if remaining_bytes < 0:
                    raise ValueError("untimed playback exceeds the sequence byte limit")
                value: object = prepared
                if members:
                    value = MpeStep(
                        message,
                        prepared,
                        members if index == 0 else None,
                        index + 1 == len(planned),
                    )
                timeline.append(
                    (
                        round(at_ns),
                        value,
                        at_ns.denominator != 1,
                    )
                )
            elapsed += Fraction(*duration)
        elif isinstance(v, messages.Rest):
            elapsed += _units.sequence_duration(v.duration, beat_period)
        elif isinstance(v, (int, float, str)):
            raise TypeError("use Rest(duration) for playback delays")
        else:
            v = _native.resolve_output_channel(v, output.channel)
            prepared = _native.prepare_output(output.encoding, v)
            remaining_bytes -= _native.prepared_size(prepared)
            if remaining_bytes < 0:
                raise ValueError("untimed playback exceeds the sequence byte limit")
            timeline.append((deadline, prepared, rounded))
        if round(elapsed * 1_000_000_000) > 2**64 - 1:
            raise ValueError("delay exceeds scheduler range")
        if len(timeline) > output.sequence_limit:
            raise ValueError("untimed playback exceeds the sequence limit")
    timeline.append((round(elapsed * 1_000_000_000), None, False))
    return timeline, elapsed
