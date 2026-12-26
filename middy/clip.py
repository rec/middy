"""Read and write MIDI Clip 1.0 files. The packet stream includes clock
and configuration messages explicitly.
"""

import sys

from . import _core, events, messages, ump

_core.populate_clip(sys.modules[__name__])

del sys, _core, events, messages, ump
