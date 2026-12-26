"""Interpret controller changes and high-resolution velocity in stream
order. Use a separate interpreter for each source and reset it after loss.
"""

import sys

from . import _core, messages

_core.populate_controls(sys.modules[__name__])

del sys, _core, messages
