"""Read and write Standard MIDI Files. Preserve track numbers and absolute
ticks when editing events. Use Timeline to convert ticks to elapsed time.
"""

import sys

from . import _core, events, messages

_core.populate_smf(sys.modules[__name__])

del sys, _core, events, messages
