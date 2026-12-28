"""Discover MIDI-CI peers and exchange management messages. A MUID identifies
one participant during a session. This module covers discovery and
endpoint management in MIDI-CI 1.2.1. Profiles and Property Exchange
are outside its scope.
"""

from __future__ import annotations

import sys
from time import monotonic_ns
from typing import TYPE_CHECKING

from . import _core, _help, ci, events, messages

if TYPE_CHECKING:
    from . import midi, testing

_core.populate_ci(sys.modules[__name__])

del sys, messages


@_help.function
def browse(
    browser: ci.Browser,
    receiver: midi.Input | testing.Input,
    output: midi.PlaybackOutput,
    *,
    cancel: events.Cancellation | None = None,
    payload_limit: int | str = 1_048_576,
    byte_limit: int | str = 8_388_608,
) -> ci.BrowseReport:
    """Run a fresh browser. The caller owns the connections and serializes
    access. An ungrouped route uses MIDI 1 bytes. A route with an explicit
    group uses UMP SysEx7. The report counts complete action handoffs and
    identifies a partial or interrupted send as uncertain. Cancelling between
    packets sets uncertain_token for that action. Cancelling before its first
    packet leaves it unset.

    Pass a new Browser, its input and the output for the route. Use a
    dedicated receiver so another consumer cannot take a discovery reply.

    Keyword arguments

        cancel
            Pass a Cancellation object. Call its cancel() method to stop the
            operation.
        payload_limit
            Maximum size of one payload in bytes.
        byte_limit
            Byte budget for the operation.

    Returns

        A BrowseReport. Check status and uncertain_token before deciding
        whether to start another discovery.

    See also

        Browser, Session, Route
    """
    return _core.run_ci(
        browser,
        receiver,
        output,
        events.Cancellation() if cancel is None else cancel,
        monotonic_ns,
        payload_limit,
        byte_limit,
    )
