"""Preserve MIDI messages, clocks, stream declarations and gaps in a middy
archive. Check the completion status before treating a capture as complete.
Archive version 2 uses big-endian fields and CRC-32/ISO-HDLC frames.
"""

import sys

from . import _core, events, messages, ump

_core.populate_archive(sys.modules[__name__])

del sys, _core, events, messages, ump
