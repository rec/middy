"""Check workload equivalence and output validation without running timings."""

from collections.abc import Callable
from pathlib import Path

import pytest

from cpu_files import FileSample, build_fixture, measure_middy, measure_mido
from cpu_resources import retain_sample
from cpu_workloads import Case, cases, prepare, verify_mido_stream_limit


@pytest.mark.parametrize("case", [c for c in cases() if c.reason is None])
def test_cpu_workloads_check_wire_results(case: Case) -> None:
    operation = prepare(case)
    assert operation() is not None


@pytest.mark.parametrize(
    "case", [c for c in cases() if c.library == "Mido" and c.reason and c.batch > 1]
)
def test_mido_incompatible_streams(case: Case) -> None:
    verify_mido_stream_limit(case)


@pytest.mark.parametrize("measure", [measure_middy, measure_mido])
@pytest.mark.parametrize(
    "workload", ["smf_read", "smf_write", "smf_read_transpose_write"]
)
def test_smf_workloads_check_notes_metadata_and_timing(
    tmp_path: Path,
    measure: Callable[[str, Path, Path, int], FileSample],
    workload: str,
) -> None:
    source = tmp_path / "source.mid"
    destination = tmp_path / "destination.mid"
    build_fixture(source, pairs=4)
    measure(workload, source, destination, 4)


@pytest.mark.parametrize("library", ["Middy", "Mido"])
def test_memory_workload_retains_separate_messages(library: str) -> None:
    result = retain_sample(library, 3)
    before = result["before_bytes"]
    after = result["peak_bytes"]
    if before is not None and after is not None:
        assert after >= before > 0
