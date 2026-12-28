"""Shared inputs for the opt-in release tests."""

import subprocess
import sys
from pathlib import Path

import pytest


def pytest_addoption(parser: pytest.Parser) -> None:
    parser.addoption(
        "--build-release",
        action="store_true",
        help="Build fresh distributions instead of using dist/",
    )
    parser.addoption(
        "--check-index",
        action="store_true",
        help="Also test with published dependency wheels",
    )


@pytest.fixture(scope="session")
def distribution(
    pytestconfig: pytest.Config, tmp_path_factory: pytest.TempPathFactory
) -> Path:
    if not pytestconfig.getoption("--build-release"):
        return pytestconfig.rootpath / "dist"

    path = tmp_path_factory.mktemp("dist")
    subprocess.run(
        [
            "maturin",
            "build",
            "--release",
            "--locked",
            "--sdist",
            "-i",
            sys.executable,
            "--out",
            path,
        ],
        cwd=pytestconfig.rootpath,
        check=True,
    )
    return path
