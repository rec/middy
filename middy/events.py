"""Event sequences, immutable receive packets and clock metadata."""

import sys
from collections.abc import Iterator

from . import _core, messages, ump

_core.populate_events(sys.modules[__name__])

del sys, _core, ump


def with_gap[T](items: Iterator[T], gap: float | str) -> Iterator[T | messages.Rest]:
    """Yield each item followed by a contextual or explicitly unit-bearing delay."""
    rest = messages.Rest(gap)
    for i in items:
        yield i
        yield rest
