"""Run embedded-Python tests against the installed middy package."""

import os
import subprocess
import sys
from sysconfig import get_path

if __name__ == "__main__":
    result = subprocess.run(
        ["cargo", "test", "--locked", "-p", "middy-python", "--", "--test-threads=1"],
        env={
            **os.environ,
            "PYO3_PYTHON": sys.executable,
            "PYTHONPATH": get_path("platlib"),
        },
        check=False,
    )
    sys.exit(result.returncode)
