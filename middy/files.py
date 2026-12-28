"""Detect input formats from file contents and select output formats from
filenames. SYX output keeps MIDI 1 SysEx messages and discards timing and
other traffic. It rejects UMP SysEx7 and SysEx8 packets, recorded gaps
and discontinuities.
Use .mid or .midi for Standard MIDI Files, .clip or .midi2 for clips,
.syx for SysEx and .middy for archives.

`payload_limit` bounds each variable-length payload in bytes. For a Standard
MIDI File, this includes the entire header payload, including its six required
bytes. Archive writers require at least 15 bytes for the trailer.
Fixed-size UMP packets in MIDI Clip files are exempt.
"""

import sys

from . import _core

_core.populate_file_io(sys.modules[__name__])

del sys, _core
