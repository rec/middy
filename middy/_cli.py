"""Pydantic command definitions and presentation over the shared native APIs."""

import json
import sys
from pathlib import Path
from typing import Annotated, Literal, Self

import tyro
from pydantic import BaseModel, Field, model_validator
from reccy.configuration import units

from . import inspection, notes


class FileOptions(BaseModel, frozen=True):
    format: Literal["archive", "smf", "syx", "clip"]
    output: Literal["text", "json"] = "text"
    payload_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=1_048_576, gt=0)
    detail_limit: int = Field(default=128, gt=0)
    preserve_unknown: bool = False


class Inspect(FileOptions, frozen=True):
    """Summarize file records, sources and timing diagnostics."""

    source: tyro.conf.Positional[Path]


class Validate(FileOptions, frozen=True):
    """Print a compact completeness and capture-quality verdict."""

    source: tyro.conf.Positional[Path]


class Compare(FileOptions, frozen=True):
    """Compare same-format records without automatic alignment."""

    left: tyro.conf.Positional[Path]
    right: tyro.conf.Positional[Path]
    source_map: dict[str, str] = Field(default_factory=dict)
    clock_map: dict[str, str] = Field(default_factory=dict)
    ignore_timestamps: bool = False
    tick_tolerance: Annotated[
        int, units.unit_validator("tick"), tyro.conf.arg(constructor=str)
    ] = Field(default=0, ge=0)

    @model_validator(mode="after")
    def check_timing_policy(self) -> Self:
        if self.ignore_timestamps and self.tick_tolerance:
            raise ValueError("tick tolerance cannot accompany ignored timestamps")
        return self


class Monitor(BaseModel, frozen=True):
    """Passively monitor one input selected by its exact, unique port name."""

    port: tyro.conf.Positional[str] = Field(min_length=1)
    encoding: Literal["bytes", "ump"]
    backend: (
        Literal[
            "CoreMidi",
            "CoreMidiUmp",
            "AlsaSeq",
            "AlsaSeqUmp",
            "AlsaRaw",
            "AlsaRawUmp",
            "WinMm",
            "WindowsMidiServices",
        ]
        | None
    ) = None
    output: Literal["text", "json"] = "text"
    run_in_subprocess: bool = True
    subprocess_worker: Literal["python", "rust"] = "python"
    subprocess_executable: Path | None = None
    metrics: bool = False
    duration: (
        Annotated[float, units.unit_validator("second"), tyro.conf.arg(constructor=str)]
        | None
    ) = Field(default=None, gt=0, allow_inf_nan=False)
    types: list[str] = Field(default_factory=list)
    channel: int | None = Field(default=None, ge=1, le=16)
    group: int | None = Field(default=None, ge=1, le=16)
    history_limit: int = Field(default=128, gt=0)
    preview_bytes: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=64, gt=0)
    event_limit: int = Field(default=128, gt=0)
    receive_byte_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=8_388_608, gt=0)
    sysex_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=1_048_576, gt=0)
    detail_limit: int = Field(default=128, gt=0)

    @model_validator(mode="after")
    def check_group(self) -> Self:
        if self.encoding == "bytes" and self.group is not None:
            raise ValueError("a group filter requires UMP encoding")
        return self


class RouteOptions(BaseModel, frozen=True):
    encoding: Literal["bytes", "ump"]
    destinations: list[str] = Field(min_length=1, max_length=128)
    channel: int | None = Field(default=None, ge=1, le=16)
    group: int | None = Field(default=None, ge=1, le=16)
    remap_channel: int | None = Field(default=None, ge=1, le=16)
    remap_group: int | None = Field(default=None, ge=1, le=16)
    include_nonchannel: tyro.conf.DisallowNone[bool | None] = None
    """Include MIDI Clock, SysEx and other messages without a channel.
    By default these pass unless --channel is set.
    """
    event_limit: int = Field(default=128, gt=0)
    byte_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=8_388_608, gt=0)
    output: Literal["text", "json"] = "text"

    @model_validator(mode="after")
    def check_routes(self) -> Self:
        if any(not d for d in self.destinations) or len(set(self.destinations)) != len(
            self.destinations
        ):
            raise ValueError("destinations must be nonempty and distinct")
        if self.encoding == "bytes" and (
            self.group is not None or self.remap_group is not None
        ):
            raise ValueError("group selection/remapping requires UMP")
        return self


class RoutePreview(RouteOptions, frozen=True):
    """Preview one archive source routed to destination labels; opens no ports."""

    source: tyro.conf.Positional[Path]
    stream: str = Field(min_length=1)
    payload_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=1_048_576, gt=0)
    detail_limit: int = Field(default=128, gt=0)
    preview_bytes: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=64, gt=0)


class Patch(RouteOptions, frozen=True):
    """Forward one exact input to exact output names using fixed routes."""

    port: tyro.conf.Positional[str] = Field(min_length=1)
    backend: (
        Literal[
            "CoreMidi",
            "CoreMidiUmp",
            "AlsaSeq",
            "AlsaSeqUmp",
            "AlsaRaw",
            "AlsaRawUmp",
            "WinMm",
            "WindowsMidiServices",
        ]
        | None
    ) = None
    run_in_subprocess: bool = True
    subprocess_worker: Literal["python", "rust"] = "python"
    subprocess_executable: Path | None = None
    duration: (
        Annotated[float, units.unit_validator("second"), tyro.conf.arg(constructor=str)]
        | None
    ) = Field(default=None, gt=0, allow_inf_nan=False)
    receive_byte_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=8_388_608, gt=0)
    sysex_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=1_048_576, gt=0)


class Ports(BaseModel, frozen=True):
    """List a complete input/output discovery snapshot, without opening endpoints."""

    encoding: Literal["bytes", "ump"]
    backend: (
        Literal[
            "CoreMidi",
            "CoreMidiUmp",
            "AlsaSeq",
            "AlsaSeqUmp",
            "AlsaRaw",
            "AlsaRawUmp",
            "WinMm",
            "WindowsMidiServices",
        ]
        | None
    ) = None
    run_in_subprocess: bool = True
    subprocess_worker: Literal["python", "rust"] = "python"
    subprocess_executable: Path | None = None
    port_limit: int = Field(default=256, gt=0)
    detail_limit: int = Field(default=128, gt=0)
    output: Literal["text", "json"] = "text"


class WatchPorts(Ports, frozen=True):
    """Poll discovery; print the baseline and changes, with bounded history."""

    interval: Annotated[
        float, units.unit_validator("second"), tyro.conf.arg(constructor=str)
    ] = Field(default=1.0, gt=0, allow_inf_nan=False)
    duration: (
        Annotated[float, units.unit_validator("second"), tyro.conf.arg(constructor=str)]
        | None
    ) = Field(default=None, gt=0, allow_inf_nan=False)
    history_limit: int = Field(default=128, gt=0)


class TransferPreview(BaseModel, frozen=True):
    """Validate and preview a complete bounded MIDI 1 SysEx file; opens no ports."""

    source: tyro.conf.Positional[Path]
    gap: Annotated[
        float, units.unit_validator("second"), tyro.conf.arg(constructor=str)
    ] = Field(ge=0, le=18_446_744_073.709)
    message_limit: int = Field(default=256, gt=0)
    byte_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=8_388_608, gt=0)
    payload_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=1_048_576, gt=0)
    detail_limit: int = Field(default=128, gt=0)
    preview_bytes: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=64, gt=0)
    output: Literal["text", "json"] = "text"


class TransferSend(TransferPreview, frozen=True):
    """Send a validated SysEx file to one exact, unique MIDI 1 output name."""

    port: str = Field(min_length=1)
    backend: Literal["CoreMidi", "AlsaSeq", "AlsaRaw", "WinMm"] | None = None
    run_in_subprocess: bool = True
    subprocess_worker: Literal["python", "rust"] = "python"
    subprocess_executable: Path | None = None


class SysexReceive(BaseModel, frozen=True):
    """Record MIDI 1 for a duration, then export SysEx messages to a new file."""

    destination: tyro.conf.Positional[Path]
    port: str = Field(min_length=1)
    duration: Annotated[
        float, units.unit_validator("second"), tyro.conf.arg(constructor=str)
    ] = Field(gt=0, le=18_446_744_073.709)
    byte_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=8_388_608, gt=0)
    payload_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=1_048_576, gt=0)
    receive_byte_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=8_388_608, gt=0)
    backend: Literal["CoreMidi", "AlsaSeq", "AlsaRaw", "WinMm"] | None = None
    run_in_subprocess: bool = True
    subprocess_worker: Literal["python", "rust"] = "python"
    subprocess_executable: Path | None = None
    output: Literal["text", "json"] = "text"


class TuningPreview(BaseModel, frozen=True):
    """Preview one unicast MIDI 1 tuning-dump request without opening ports."""

    device_id: int = Field(ge=0, le=126)
    program: int = Field(ge=0, le=127)
    bank: int | None = Field(default=None, ge=0, le=127)
    timeout: Annotated[
        float, units.unit_validator("second"), tyro.conf.arg(constructor=str)
    ] = Field(gt=0, le=18_446_744_073.709)
    output: Literal["text", "json"] = "text"


class TuningQuery(TuningPreview, frozen=True):
    """Request one tuning dump, then save the matched raw reply to a new file."""

    destination: tyro.conf.Positional[Path]
    input_port: str = Field(min_length=1)
    output_port: str = Field(min_length=1)
    backend: Literal["CoreMidi", "AlsaSeq", "AlsaRaw", "WinMm"] | None = None
    run_in_subprocess: bool = True
    subprocess_worker: Literal["python", "rust"] = "python"
    subprocess_executable: Path | None = None
    receive_byte_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=8_388_608, gt=0)
    payload_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=1_048_576, gt=0)


class UforExport(BaseModel, frozen=True):
    """Convert tuning notes to a new bulk-dump SYX file."""

    source: tyro.conf.Positional[Path]
    source_format: Literal["tuning-json", "scala"]
    root_note: int | None = Field(default=None, ge=0, le=127)
    root_frequency: str | None = Field(default=None, min_length=1)
    first_note: int = Field(default=0, ge=0, le=127)
    last_note: int = Field(default=127, ge=0, le=127)
    output: Literal["text", "json"] = "text"

    destination: tyro.conf.Positional[Path]
    device_id: int = Field(ge=0, le=126)
    program: int = Field(default=0, ge=0, le=127)
    name: str = Field(max_length=16, pattern=r"^[\x00-\x7f]*$")
    bank: int | None = Field(default=None, ge=0, le=127)

    @model_validator(mode="after")
    def check_source(self) -> Self:
        if self.first_note > self.last_note:
            raise ValueError("first note must not exceed last note")
        if self.source_format == "scala":
            if self.root_note is None or self.root_frequency is None:
                raise ValueError("Scala requires explicit root note and root frequency")
        elif self.root_note is not None or self.root_frequency is not None:
            raise ValueError("Tuning JSON supplies its own reference settings")
        return self


class CiBrowse(BaseModel, frozen=True):
    """Run one CI management discovery scan, then inquire about format-2 endpoints."""

    input_port: str = Field(min_length=1)
    output_port: str = Field(min_length=1)
    encoding: Literal["bytes", "ump"]
    manufacturer: str
    family: int = Field(ge=0, le=16383)
    model: int = Field(ge=0, le=16383)
    revision: str
    group: int | None = Field(default=None, ge=1, le=16)
    output_path: int = Field(default=0, ge=0, le=127)
    function_block: int | None = Field(default=None, ge=0, le=31)
    backend: (
        Literal[
            "CoreMidi",
            "CoreMidiUmp",
            "AlsaSeq",
            "AlsaSeqUmp",
            "AlsaRaw",
            "AlsaRawUmp",
            "WinMm",
            "WindowsMidiServices",
        ]
        | None
    ) = None
    run_in_subprocess: bool = True
    subprocess_worker: Literal["python", "rust"] = "python"
    subprocess_executable: Path | None = None
    discovery_timeout: Annotated[
        float, units.unit_validator("second"), tyro.conf.arg(constructor=str)
    ] = Field(default=3.0, ge=3.0, le=18_446_744_073.709)
    endpoint_timeout: Annotated[
        float, units.unit_validator("second"), tyro.conf.arg(constructor=str)
    ] = Field(default=1.0, gt=0, le=18_446_744_073.709)
    timeout: Annotated[
        float, units.unit_validator("second"), tyro.conf.arg(constructor=str)
    ] = Field(default=30.0, gt=0, le=18_446_744_073.709)
    peer_limit: int = Field(default=16, gt=0)
    exchange_limit: int = Field(default=16, gt=0)
    detail_limit: int = Field(default=128, gt=0)
    event_limit: int = Field(default=128, gt=0)
    max_sysex: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=1_048_576, ge=128, le=268435455)
    byte_limit: Annotated[
        int, units.unit_validator("byte"), tyro.conf.arg(constructor=str)
    ] = Field(default=8_388_608, gt=0)
    output: Literal["text", "json"] = "text"

    @model_validator(mode="after")
    def check_scan(self) -> Self:
        from . import ci

        ci.Identity(
            manufacturer=bytes.fromhex(self.manufacturer),
            family=self.family,
            model=self.model,
            revision=bytes.fromhex(self.revision),
        )
        if (self.encoding == "ump") != (self.group is not None):
            raise ValueError("UMP requires an explicit group; MIDI 1 has no group")
        if self.encoding == "bytes" and self.function_block is not None:
            raise ValueError("MIDI 1 has no UMP Function Block")
        if self.timeout <= self.discovery_timeout:
            raise ValueError("overall timeout must exceed discovery duration")
        return self


def run(args: list[str] | None = None) -> int:
    try:
        command = tyro.cli(
            Inspect
            | Validate
            | Compare
            | Monitor
            | RoutePreview
            | Patch
            | Ports
            | WatchPorts
            | TransferPreview
            | TransferSend
            | SysexReceive
            | TuningPreview
            | TuningQuery
            | UforExport
            | CiBrowse,
            args=args,
            prog="middy",
        )
        command = type(command).model_validate(units.runtime_dump(command))
        if isinstance(command, UforExport):
            from ._ufor_cli import run_ufor

            return run_ufor(command)
        if isinstance(command, TuningPreview):
            from ._tuning_cli import run_query

            return run_query(command)
        if isinstance(command, CiBrowse):
            from ._ci_cli import run_browse

            return run_browse(command)
        if isinstance(command, SysexReceive):
            from ._transfer_cli import run_receive

            return run_receive(command)
        if isinstance(command, TransferPreview):
            from ._transfer_cli import run_transfer

            return run_transfer(command)
        if isinstance(command, Ports):
            from ._topology_cli import run_discovery

            return run_discovery(command)
        if isinstance(command, RoutePreview):
            from ._routing_cli import run_preview

            return run_preview(command)
        if isinstance(command, Patch):
            from ._patch import run_patch

            return run_patch(command)
        if isinstance(command, Monitor):
            from ._monitor import run_monitor

            return run_monitor(command)
        if isinstance(command, Compare):
            report = inspection.compare_files(
                command.left,
                command.right,
                format=command.format,
                source_map=command.source_map,
                clock_map=command.clock_map,
                ignore_timestamps=command.ignore_timestamps,
                tick_tolerance=command.tick_tolerance,
                payload_limit=command.payload_limit,
                detail_limit=command.detail_limit,
                preserve_unknown=command.preserve_unknown,
            )
            data: dict[str, object] = {
                n: getattr(report, n)
                for n in (
                    "equal",
                    "left_complete",
                    "right_complete",
                    "left_records",
                    "right_records",
                    "differences",
                )
            }
            data["left_problem"] = report.left_failure
            data["right_problem"] = report.right_failure
            data["examples"] = [
                {"record": d.record, "reason": d.reason} for d in report.examples
            ]
            status = (
                2
                if not report.left_complete or not report.right_complete
                else int(not report.equal)
            )
        else:
            report = inspection.inspect_file(
                command.source,
                format=command.format,
                payload_limit=command.payload_limit,
                detail_limit=command.detail_limit,
                preserve_unknown=command.preserve_unknown,
            )
            quality = {
                n: getattr(report, n)
                for n in (
                    "gap_records",
                    "lost_events",
                    "discontinuities",
                    "timestamp_regressions",
                    "opaque_records",
                )
            }
            data = {
                "complete": report.complete,
                "problem": report.failure,
                "quality_problems": quality,
            }
            if isinstance(command, Inspect):
                data.update(inspection_data(report))
            status = 2 if not report.complete else int(any(quality.values()))
        emit(data, command.output)
        return status
    except (OSError, ValueError) as error:
        print(str(error), file=sys.stderr)
        return 2


def inspection_data(report: inspection.Report) -> dict[str, object]:
    data: dict[str, object] = {
        n: getattr(report, n)
        for n in (
            "complete",
            "records",
            "message_counts",
            "source_counts",
            "track_records",
            "gap_records",
            "lost_events",
            "discontinuities",
            "untimed_events",
            "opaque_records",
            "timestamp_regressions",
            "omitted_segments",
            "omitted_diagnostics",
        )
    }
    data["problem"] = report.failure
    data["clocks"] = [
        {
            "identity": c.identity,
            "tick_numerator": c.tick_numerator,
            "tick_denominator": c.tick_denominator,
            "origin": c.origin,
            "resolution_ticks": c.resolution_ticks,
            "backend": None if c.backend is None else str(c.backend),
            "mode": None if c.mode is None else str(c.mode),
        }
        for c in report.clocks
    ]
    data["streams"] = [
        {"id": s.id, "label": s.label, "clock_identity": s.clock_identity}
        for s in report.streams
    ]
    header = report.smf_header
    data["smf_header"] = (
        None
        if header is None
        else {
            "format": header.format,
            "tracks": header.tracks,
            "division": header.division,
            "extra": header.extra.hex(),
        }
    )
    data["timing_segments"] = [
        {
            n: getattr(s, n)
            for n in (
                "source",
                "clock_identity",
                "number",
                "events",
                "untimed",
                "first",
                "last",
                "minimum",
                "maximum",
                "regressions",
            )
        }
        for s in report.timing_segments
    ]
    data["timing_diagnostics"] = [
        {"source": d.source, "record": d.record, "kind": d.kind}
        for d in report.timing_diagnostics
    ]
    data["note_state"] = note_state_data(report.note_state)
    return data


def note_state_data(report: notes.Report) -> dict[str, object]:
    return {
        "boundaries": report.boundaries,
        "omitted_events": report.omitted_events,
        "channels": [channel_state_data(c) for c in report.channels],
    }


def channel_state_data(channel: notes.ChannelState) -> dict[str, object]:
    return {
        n: getattr(channel, n)
        for n in (
            "source",
            "group",
            "channel",
            "sustain",
            "sostenuto",
            "uncertain",
            "unmatched_releases",
        )
    } | {
        "protocol": f"midi{channel.version}",
        "notes": [
            {"note": n.note.number, "held": n.held, "released": n.released}
            for n in channel.notes
        ],
    }


def emit(data: dict[str, object], output: Literal["text", "json"]) -> None:
    if output == "json":
        print(json.dumps(data, sort_keys=True, allow_nan=False))
    else:
        for k, v in data.items():
            print(f"{k}: {json.dumps(v, sort_keys=True, allow_nan=False)}")
