"""Encode and decode MIDI 1 byte streams, including running status and
interleaved real-time messages. Standard MIDI Files have separate rules.
Use one decoder per independent source. The byte rules follow the MIDI
1.0 Detailed Specification 4.2.1, including Appendix A on running status.

>>> import middy as md

>>> packet = md.midi1.encode(md.NoteOn("C4", 90, channel=1))
>>> assert packet == bytes([0x90, 60, 90])
"""

import sys

from . import _core, messages

_core.populate_codecs(sys.modules[__name__])

del sys, _core, messages
