"""Encode and decode Universal MIDI Packets as sequences of 32-bit words.
Use a Decoder for chunks that may split packets and an Assembler for
data carried by multiple packets.
Choose byte order explicitly when converting words for a transport or file.
"""

import sys

from . import _core, messages

_core.populate_ump(sys.modules[__name__])

del sys, _core, messages
