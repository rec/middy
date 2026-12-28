"""Associate MIDI data with its source and clock. A timestamp counts ticks
on a particular clock. Use an explicit mapping to compare different clocks.
"""

import sys
from collections.abc import Iterable, Iterator
from typing import TYPE_CHECKING

from . import _core, _help, messages, ump

_core.populate_events(sys.modules[__name__])

del sys, _core, ump

if TYPE_CHECKING:
    from .events import StreamDiagnostic

type InputItem = messages.Message | StreamDiagnostic


@_help.function
def with_gap[T](items: Iterable[T], gap: float | str) -> Iterator[T | messages.Rest]:
    """Yield each untimestamped item followed by a delay, including the last.

    Python raises ValueError when the iterator reaches a timestamped message.
    Rust keeps the iterator generic and checks timestamps when playback consumes
    it. Both reject the sequence before sending any of its messages.

    >>> import middy as md

    >>> messages = [md.Start(), md.Stop()]
    >>> sequence = list(md.events.with_gap(messages, '10 ms'))
    >>> assert len(sequence) == 4 and isinstance(sequence[-1], md.Rest)
    """
    rest = messages.Rest(gap)
    for i in items:
        if isinstance(i, messages.Message) and i.timestamp is not None:
            raise ValueError("with_gap requires untimestamped items")
        yield i
        yield rest
