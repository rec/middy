"""Detect input formats from file contents and select output formats from
filenames. SYX output keeps SysEx messages, discards timing and other
traffic and rejects recorded gaps and discontinuities.
Use .mid or .midi for Standard MIDI Files, .clip or .midi2 for clips,
.syx for SysEx and .middy for archives.
"""

import sys

from . import _core

_core.populate_file_io(sys.modules[__name__])

del sys, _core
