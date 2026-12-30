"""Client for the independent, process-owned CoreMIDI endpoints."""

from __future__ import annotations

import subprocess
from pathlib import Path
from time import monotonic_ns
from types import TracebackType

ROOT = Path(__file__).resolve().parents[1]
INSTRUMENT = ROOT / "target/benchmark-native/release/middy-native-bench"
type Arrival = tuple[int, bytes]
type Transmission = tuple[int, int, int]  # sequence, deadline, actual send


class Instrument:
    def __init__(self) -> None:
        self.process: subprocess.Popen[str]
        self.source: str
        self.destination: str

    def __enter__(self) -> Instrument:
        self.process = subprocess.Popen(
            [str(INSTRUMENT)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
        )
        try:
            match self._read().split():
                case ["READY", source, destination] if (
                    all(
                        name.startswith("middy-bench-")
                        for name in (source, destination)
                    )
                    and source != destination
                ):
                    self.source, self.destination = source, destination
                case other:
                    raise RuntimeError(f"Invalid CoreMIDI endpoints: {other}")
            before = monotonic_ns()
            self._write("clock")
            native_ns = self._count("CLOCK")
            after = monotonic_ns()
            if not before <= native_ns <= after:
                raise RuntimeError(
                    "The CoreMIDI instrument uses a different host clock"
                )
        except BaseException:
            self.process.kill()
            self.process.communicate()
            raise
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        try:
            if self.process.poll() is None:
                self._write("quit")
                self.process.wait(timeout=2)
        except (BrokenPipeError, subprocess.TimeoutExpired):
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait(timeout=2)
        finally:
            assert self.process.stdin is not None and self.process.stdout is not None
            self.process.stdin.close()
            self.process.stdout.close()

    def baseline(self) -> None:
        self._write("baseline 1")
        self._expect("OK")

    def schedule(
        self,
        count: int,
        interval_ns: int,
        start_ns: int,
        mode: str,
        *,
        defer_trace: bool = False,
    ) -> None:
        command = "schedule" if defer_trace else "send"
        self._write(f"{command} {count} {interval_ns} {start_ns} {mode}")
        if defer_trace:
            self._expect("OK")

    def sent(self, *, deferred: bool = False) -> list[Transmission]:
        if deferred:
            self._write("sent")
        result = []
        for _ in range(self._count("SENT")):
            sequence, scheduled, actual = map(int, self._read().split())
            result.append((sequence, scheduled, actual))
        self._expect("END")
        return result

    def wait(self, count: int, timeout: float = 0.25) -> int:
        self._write(f"wait {count} {round(timeout * 1e9)}")
        return self._count("COUNT")

    def drain(self) -> list[Arrival]:
        self._write("drain")
        result = []
        for _ in range(self._count("RECEIVED")):
            timestamp, status, first, second = map(int, self._read().split())
            data = (
                bytes((status,)) if status >= 0xF8 else bytes((status, first, second))
            )
            result.append((timestamp, data))
        self._expect("END")
        return result

    def _count(self, expected: str) -> int:
        prefix, _, count = self._read().partition(" ")
        if prefix != expected:
            raise RuntimeError(f"Expected {expected}; received {prefix} {count}")
        return int(count)

    def _expect(self, expected: str) -> None:
        actual = self._read()
        if actual != expected:
            raise RuntimeError(f"Expected {expected}; received {actual}")

    def _read(self) -> str:
        assert self.process.stdout is not None
        if line := self.process.stdout.readline():
            return line.rstrip("\n")
        raise RuntimeError(
            f"CoreMIDI instrument exited with status {self.process.poll()}"
        )

    def _write(self, command: str) -> None:
        assert self.process.stdin is not None
        self.process.stdin.write(command + "\n")
        self.process.stdin.flush()
