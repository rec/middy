"""Discover ports, receive messages or raw packets and send timed sequences.
Choose a backend and wire encoding before opening a connection.
"""

import sys

from . import _core

_core.populate_midi(sys.modules[__name__])

del sys, _core
