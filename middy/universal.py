"""Construct and recognize universal System Exclusive messages for device
identification, master volume and master tuning.
"""

from __future__ import annotations

import sys
from time import monotonic_ns
from typing import TYPE_CHECKING

from . import _core, events, messages, universal

if TYPE_CHECKING:
    from . import midi, testing

_core.populate_universal(sys.modules[__name__])

del sys, messages


def identify(
    receiver: midi.Input | testing.Input,
    output: midi.Output | testing.Output,
    *,
    device_id: int = 127,
    timeout: float | str = 1.0,
    message_limit: int = 4096,
    byte_limit: int | str = 8_388_608,
    payload_limit: int | str = 1_048_576,
    cancel: events.Cancellation | None = None,
) -> universal.IdentityReport:
    """Send one identity request and collect raw replies through the timeout.
    The connections stay open. Buffered input is discarded. Repeated replies
    are retained. The operation neither selects a device model nor retries.
    """
    return _core.run_identify(
        receiver,
        output,
        device_id,
        timeout,
        message_limit,
        byte_limit,
        payload_limit,
        events.Cancellation() if cancel is None else cancel,
        monotonic_ns,
    )
