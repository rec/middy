"""Install the same release wheel in clean environments outside the checkout."""

import subprocess
import sys
from pathlib import Path

import pytest

PROJECT = Path(__file__).resolve().parents[2]
TESTS = PROJECT / "test"


@pytest.fixture(scope="session")
def wheel(distribution: Path) -> Path:
    wheels = list(distribution.glob("*.whl"))
    assert len(wheels) == 1, f"Expected one wheel in {distribution}, found {wheels}"
    return wheels[0]


@pytest.fixture(scope="session")
def requirements(tmp_path_factory: pytest.TempPathFactory) -> tuple[Path, Path]:
    directory = tmp_path_factory.mktemp("requirements")
    base = directory / "base.txt"
    extras = directory / "extras.txt"
    for path, options in ((base, []), (extras, ["--all-extras"])):
        run(
            "uv",
            "export",
            "--frozen",
            "--no-emit-project",
            "--no-dev",
            "--no-hashes",
            *options,
            "--output-file",
            path,
            cwd=PROJECT,
        )
    return base, extras


@pytest.fixture(params=["3.13", "3.14"])
def python(request: pytest.FixtureRequest, tmp_path: Path) -> Path:
    env = tmp_path / "venv"
    run("uv", "venv", env, "--python", request.param, cwd=tmp_path)
    return env / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")


def test_installed_wheel(
    python: Path, wheel: Path, requirements: tuple[Path, Path], tmp_path: Path
) -> None:
    base, extras = requirements
    install = ["uv", "pip", "install", "--python", python]
    check = ["uv", "pip", "check", "--python", python]
    run(*install, "--no-deps", wheel, "-r", base, cwd=tmp_path)
    run(*install, "pytest", "pytest-xdist", cwd=tmp_path)
    run(*check, cwd=tmp_path)
    run(
        python,
        "-P",
        "-m",
        "pytest",
        "-n",
        "0",
        TESTS / "test_tuning.py",
        TESTS / "test_cli.py",
        cwd=tmp_path,
    )

    run(*install, "--no-deps", "-r", extras, cwd=tmp_path)
    run(*check, cwd=tmp_path)
    # These two tests use the source checkout and run separately in CI.
    run(
        python,
        "-P",
        "-m",
        "pytest",
        TESTS,
        "--ignore",
        TESTS / "test_public_symbols.py",
        "--ignore",
        TESTS / "test_callbacks.py",
        cwd=tmp_path,
    )


def test_published_dependencies(
    pytestconfig: pytest.Config, python: Path, wheel: Path, tmp_path: Path
) -> None:
    if not pytestconfig.getoption("--check-index"):
        pytest.skip("Use --check-index to check published dependencies")
    run(
        "uv",
        "pip",
        "install",
        "--python",
        python,
        "--only-binary",
        ":all:",
        "--index-url",
        "https://pypi.org/simple",
        f"{wheel}[ufor]",
        "pytest",
        cwd=tmp_path,
    )
    run("uv", "pip", "check", "--python", python, cwd=tmp_path)
    run(
        python,
        "-P",
        "-m",
        "pytest",
        "-o",
        "addopts=",
        TESTS / "test_ufor_tuning.py",
        f"{TESTS / 'test_isolation.py'}::"
        "test_python_bootstrap_runs_the_rust_worker_without_native_initialization",
        cwd=tmp_path,
    )


def run(*args: str | Path, cwd: Path) -> None:
    print("+", *args, flush=True)
    subprocess.run(args, cwd=cwd, check=True)
