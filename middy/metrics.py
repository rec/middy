"""Measure delivery intervals and queue pressure without storing each sample."""

import sys

from . import _core

_core.populate_metrics(sys.modules[__name__])

del sys, _core
