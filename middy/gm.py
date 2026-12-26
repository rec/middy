"""Look up General MIDI patches and percussion by name or MIDI number.
Program numbers use the wire convention from 0 to 127.
Opening a port never selects a mode or bank. GM1 programs have no
standardized bank address.
"""

import sys

from . import _core, messages

_core.populate_gm(sys.modules[__name__])

del sys, _core, messages
