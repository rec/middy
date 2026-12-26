"""Match incoming messages to named destinations. A queued delivery stays
pending until the caller confirms it or reports failure.
"""

import sys

from . import _core, events

_core.populate_routing(sys.modules[__name__])

del sys, _core, events
