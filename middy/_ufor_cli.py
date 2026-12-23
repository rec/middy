"""Offline tuning source resolution and bulk-dump export."""

from __future__ import annotations

import sys

from . import files, midi1, tuning
from ._cli import UforExport, emit


def run_ufor(config: UforExport) -> int:
    try:
        tuning_type = tuning._ufor_tuning_type()
    except ModuleNotFoundError as error:
        if error.name != "ufor":
            raise
        print(str(error), file=sys.stderr)
        return 2

    text = config.source.read_text()
    if config.source_format == "tuning-json":
        source = tuning_type.model_validate_json(text)
    else:
        from ufor import scala

        assert config.root_note is not None and config.root_frequency is not None
        source = tuning_type(
            source=scala.parse_scala(text, name=config.source.stem),
            root_note=config.root_note,
            root_frequency=config.root_frequency,
        )
    notes = list(range(config.first_note, config.last_note + 1))
    try:
        dump = tuning.bulk_dump(
            source,
            notes=notes,
            device_id=config.device_id,
            program=config.program,
            name=config.name,
            bank=config.bank,
        )
    except ArithmeticError as error:
        raise ValueError(f"cannot convert tuning: {error}") from error
    converted = sum(isinstance(p, tuning.Pitch) for p in dump.table.values)
    data: dict[str, object] = {
        "selected_keys": len(notes),
        "converted_keys": converted,
    }
    wire = midi1.encode(dump)
    with files.Writer(config.destination) as destination:
        destination.write(dump)
    data.update(
        {
            "kind": "ufor_export",
            "exported": True,
            "destination": str(config.destination),
            "message_count": 1,
            "wire_bytes": len(wire),
            "preserved_keys": 128 - converted,
        }
    )
    emit(data, config.output)
    return 0
