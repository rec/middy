"""Run middy's command-line tools."""

import sys


def main(args: list[str] | None = None) -> None:
    """Parse the supplied arguments or the process command line and exit with
    the command's status.
    """
    try:
        from ._cli import run
    except ModuleNotFoundError as error:
        if error.name not in {"tyro", "pydantic"}:
            raise
        sys.exit("Install middy[cli] to use the middy command")
    sys.exit(run(args))
