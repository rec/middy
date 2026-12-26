"""Reconstruct the last observed MIDI state from an ordered input stream.
Keep a tracker per source. A missing value means there is no retained
observation for that address.
"""

import sys

from . import _core, controls, events, mpe, timecode, tuning

_core.populate_universe(sys.modules[__name__])

del sys, _core, controls, events, mpe, timecode, tuning
