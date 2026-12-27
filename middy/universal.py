"""Construct and recognize universal System Exclusive messages for device
identification, master volume and master tuning.
"""

from __future__ import annotations

import sys
from time import monotonic_ns
from typing import TYPE_CHECKING

from . import _core, _help, events, messages, universal

if TYPE_CHECKING:
    from . import midi, testing

_core.populate_universal(sys.modules[__name__])

del sys, messages


@_help.function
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

    Use a dedicated input connected to the instrument's reply port.
    The default device ID requests identification from all devices.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        timeout
            Maximum wait in seconds or a time expression such as '500 ms'.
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

        An IdentityReport. Check the status and the number of replies
        before assuming which device responded.

    See also

        IdentityRequest, IdentityReply, decode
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
