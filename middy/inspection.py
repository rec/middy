"""Inspect recorded or live MIDI traffic. If reading fails, counts cover
the verified prefix. Check completion before comparing totals.
Completion alone says nothing about lost traffic or whether replay is safe.
"""

from __future__ import annotations

import sys
from collections.abc import Callable
from time import monotonic_ns
from typing import TYPE_CHECKING

from . import _core, archive, events, notes, smf

if TYPE_CHECKING:
    from . import inspection, midi, testing


def run(
    monitor: inspection.Monitor,
    receiver: midi.Input | testing.Input,
    *,
    callback: Callable[[inspection.MonitorEntry], None] | None = None,
    duration: float | str | None = None,
    cancel: events.Cancellation | None = None,
    metrics: bool = False,
) -> inspection.MonitorReport:
    """Run a fresh monitor without closing its input. Use a single connected
    input. The optional callback receives typed entries including loss
    notifications. Callbacks must not reenter the monitor.

    Known loss resets interpretation and monitoring continues. Terminal
    failures raise an error. Take a snapshot to inspect progress afterward.
    """
    from ._clients import Input

    if isinstance(receiver, Input) and receiver._follows_ports():
        raise ValueError("monitor requires a single input opened with connect(port)")
    return _core.run_monitor(
        monitor,
        receiver,
        callback,
        duration,
        events.Cancellation() if cancel is None else cancel,
        monotonic_ns,
        metrics,
    )


_core.populate_inspection(sys.modules[__name__])

del sys, archive, notes, smf
