"""Use MIDI Polyphonic Expression to control individual voices on separate
member channels. The zone manager carries controls shared by the zone.
"""

import sys

from . import _core, messages

_core.populate_mpe(sys.modules[__name__])

del sys, _core, messages
