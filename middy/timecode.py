"""Decode MIDI Time Code positions from full-frame messages or a sequence
of quarter frames.
"""

import sys

from . import _core, messages

_core.populate_timecode(sys.modules[__name__])

del sys, _core, messages
