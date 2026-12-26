"""Translate between MIDI 1 and MIDI 2. Check the status before using the
result, especially when the destination has fewer bits of precision.
The translator cannot infer earlier bank, selector, routing or profile state.
"""

import sys

from . import _core, messages

_core.populate_translation(sys.modules[__name__])

del sys, _core, messages
