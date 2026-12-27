"""Request and capture opaque System Exclusive dumps from instruments."""

from __future__ import annotations

import sys
from time import monotonic_ns
from typing import TYPE_CHECKING

from . import _core, _help, events, sysex

if TYPE_CHECKING:
    from . import midi, testing

_core.populate_sysex(sys.modules[__name__])

del sys


@_help.function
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

    Choose a model with models(). For a manual transfer, start capture
    before sending the dump from the instrument's front panel.

    Keyword arguments

        output
            Output used to request the dump. Omit for a transfer started on
            the instrument.
        model
            Selected instrument model, when known.
        scope
            Portion of the instrument memory requested for capture.
        device_id
            Device number to address. Omit to use the detected or model-
            specific default.
        timeout
            Maximum wait in seconds or a time expression such as '500 ms'.
        silence
            Quiet interval used to detect the end of incoming traffic.
        identity_timeout
            Time allowed for device identification within the overall
            timeout.
        message_limit
            Maximum number of messages to retain.
        byte_limit
            Byte budget for the operation.
        payload_limit
            Maximum size of one payload in bytes.
        cancel
            Pass a Cancellation object. Call its cancel() method to stop the
            operation.

    Returns

        A DumpReport. Check status and complete before saving messages
        with md.write(report.messages, 'backup.syx'). Manual dumps require
        independent verification.

    See also

        models, universal.identify, write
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
