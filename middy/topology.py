"""Compare successive port lists. Identical endpoint descriptions can occur
more than once, so changes retain counts.
"""

import sys

from . import _core

_core.populate_topology(sys.modules[__name__])

del sys, _core
