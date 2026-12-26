"""Request and capture opaque System Exclusive dumps from instruments."""

from __future__ import annotations

import sys
from time import monotonic_ns
from typing import TYPE_CHECKING

from . import _core, events, sysex

if TYPE_CHECKING:
    from . import midi, testing

_core.populate_sysex(sys.modules[__name__])

del sys


def dump_sysex(
    receiver: midi.Input | testing.Input,
    output: midi.Output | testing.Output | None = None,
    *,
    model: str | None = None,
    scope: str = "all",
    device_id: int | None = None,
    timeout: float | str = 120.0,
    silence: float | str = 1.0,
    identity_timeout: float | str = 1.0,
    message_limit: int = 4096,
    byte_limit: int | str = 8_388_608,
    payload_limit: int | str = 1_048_576,
    cancel: events.Cancellation | None = None,
) -> sysex.DumpReport:
    """Request a dump or capture one triggered from the front panel without an
    output. Omit the model to discover exactly one supported identity using
    the output. An explicit model skips discovery and is required for manual
    capture.

    Connections stay open. Capture discards buffered events before reading.
    Manual capture cannot verify model identity or dump completeness.
    Do not receive concurrently on this input. Multiple identity replies
    never select a model. Inspect the result before saving a dump.
    """
    return _core.run_sysex_dump(
        receiver,
        output,
        model,
        scope,
        device_id,
        timeout,
        silence,
        identity_timeout,
        message_limit,
        byte_limit,
        payload_limit,
        events.Cancellation() if cancel is None else cancel,
        monotonic_ns,
    )
