"""Associate MIDI data with its source and clock. A timestamp counts ticks
on a particular clock. Use an explicit mapping to compare different clocks.
"""

import sys
from collections.abc import Iterable, Iterator
from typing import TYPE_CHECKING

from . import _core, messages, ump

_core.populate_events(sys.modules[__name__])

del sys, _core, ump

if TYPE_CHECKING:
    from .events import StreamDiagnostic

type InputItem = messages.Message | StreamDiagnostic


def with_gap[T](items: Iterable[T], gap: float | str) -> Iterator[T | messages.Rest]:
    """Yield each untimestamped item followed by a delay, including the last."""
    rest = messages.Rest(gap)
    for i in items:
        if isinstance(i, messages.Message) and i.timestamp is not None:
            raise ValueError("with_gap requires untimestamped items")
        yield i
        yield rest
