"""Run middy's command-line tools."""

import sys

from . import _help


@_help.function
def main(args: list[str] | None = None) -> None:
    """Parse the supplied arguments or the process command line and exit with
    the command's status.

    Install middy[cli] to use the command line. Run middy --help to list
    commands and middy followed by a command name and --help for its options.

    Keyword arguments

        args
            List of arguments without the executable name. Omit to read the
            process command line.
    """
    try:
        from ._cli import run
    except ModuleNotFoundError as error:
        if error.name not in {"tyro", "pydantic"}:
            raise
        sys.exit("Install middy[cli] to use the middy command")
    sys.exit(run(args))
