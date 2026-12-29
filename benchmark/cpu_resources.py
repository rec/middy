"""Fresh-process wall time and process high-water resident memory."""

import sys
from time import perf_counter_ns


def peak_rss_bytes() -> int | None:
    if sys.platform == "win32":
        return _windows_peak_working_set()
    if sys.platform == "darwin" or sys.platform.startswith("linux"):
        import resource

        peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        return peak if sys.platform == "darwin" else peak * 1024
    return None


def import_sample(module_name: str) -> dict[str, int | str]:
    if module_name in sys.modules:
        raise RuntimeError(f"{module_name} was loaded before the import measurement")
    start = perf_counter_ns()
    module = __import__(module_name)
    elapsed = perf_counter_ns() - start

    from pathlib import Path

    package_file = module.__file__
    if package_file is None:
        raise RuntimeError(f"Expected a package file for {module_name}")
    module_path = Path(package_file).absolute()
    if not module_path.is_relative_to(Path(sys.prefix).absolute()):
        raise RuntimeError(
            f"Expected a package installed in {sys.prefix}: {module_path}"
        )
    return {
        "elapsed_ns": elapsed,
        "module_path": str(module_path.relative_to(sys.prefix)),
    }


def retain_sample(library: str, count: int) -> dict[str, int | None]:
    from functools import partial

    if library == "Middy":
        from middy import NoteOn, midi1

        build = partial(NoteOn, 60, 100, channel=1)
        before = peak_rss_bytes()
        retained = [build() for _ in range(count)]
        peak = peak_rss_bytes()
        assert midi1.encode(retained[0]) == b"\x90\x3c\x64"
        assert retained[0] == retained[-1]
    elif library == "Mido":
        import mido

        build = partial(mido.Message, "note_on", note=60, velocity=100, channel=0)
        before = peak_rss_bytes()
        retained = [build() for _ in range(count)]
        peak = peak_rss_bytes()
        assert bytes(retained[0].bytes()) == b"\x90\x3c\x64"
        assert retained[0] == retained[-1]
    else:
        raise ValueError(f"Unknown retention library: {library}")
    assert len(retained) == count and retained[0] is not retained[1]
    return {"before_bytes": before, "peak_bytes": peak}


def _windows_peak_working_set() -> int:
    if sys.platform != "win32":
        raise RuntimeError("The Windows memory counter requires Windows")

    from ctypes import (
        POINTER,
        Structure,
        WinDLL,
        byref,
        c_size_t,
        get_last_error,
        sizeof,
    )
    from ctypes.wintypes import BOOL, DWORD, HANDLE

    class ProcessMemoryCounters(Structure):
        _fields_ = [
            ("cb", DWORD),
            ("PageFaultCount", DWORD),
            ("PeakWorkingSetSize", c_size_t),
            ("WorkingSetSize", c_size_t),
            ("QuotaPeakPagedPoolUsage", c_size_t),
            ("QuotaPagedPoolUsage", c_size_t),
            ("QuotaPeakNonPagedPoolUsage", c_size_t),
            ("QuotaNonPagedPoolUsage", c_size_t),
            ("PagefileUsage", c_size_t),
            ("PeakPagefileUsage", c_size_t),
        ]

    kernel = WinDLL("kernel32", use_last_error=True)
    process_handle = kernel.GetCurrentProcess
    process_handle.argtypes = []
    process_handle.restype = HANDLE
    memory_info = kernel.K32GetProcessMemoryInfo
    memory_info.argtypes = [HANDLE, POINTER(ProcessMemoryCounters), DWORD]
    memory_info.restype = BOOL
    counters = ProcessMemoryCounters()
    counters.cb = sizeof(counters)
    if not memory_info(process_handle(), byref(counters), counters.cb):
        raise OSError(get_last_error(), "GetProcessMemoryInfo failed")
    return counters.PeakWorkingSetSize


def main() -> None:
    workload, library, *detail = sys.argv[1:]
    if workload == "cold_import":
        result = import_sample(library)
    elif workload == "retain_million":
        result = retain_sample(library, int(detail[0]))
    else:
        from pathlib import Path

        from cpu_files import measure_middy, measure_mido

        source, destination, pairs = detail
        measure = {"Middy": measure_middy, "Mido": measure_mido}[library]
        sample = measure(workload, Path(source), Path(destination), int(pairs))
        result = sample._asdict()

    import json

    print(json.dumps(result))


if __name__ == "__main__":
    main()
