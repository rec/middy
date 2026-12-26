"""Build immutable MIDI messages and timed sequences. Channel numbers run
from 1 through 16. An output can supply a missing channel. A message's
timestamp, port, stream and packet span describe its origin and do not
affect its wire encoding, equality or hashing. Transposition and builders
preserve that information. Assign a channel before encoding directly.
"""

import sys

from . import _core

_core.populate_messages(sys.modules[__name__])

del sys, _core
