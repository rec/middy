"""Opt-in checks for the wheel and source distribution."""

import sys
import tarfile
import tomllib
from email.parser import BytesParser
from pathlib import Path
from zipfile import ZipFile

from packaging.requirements import Requirement


def test_wheels_include_typed_api_and_matching_version_metadata(
    distribution: Path,
) -> None:
    project = Path(__file__).resolve().parents[2]
    version = tomllib.loads((project / "Cargo.toml").read_text())["package"]["version"]
    python_tag = f"cp{sys.version_info.major}{sys.version_info.minor}"
    prefix = f"{python_tag}-{python_tag}-"
    wheels = list(distribution.glob(f"middy-{version}-*.whl"))
    assert wheels, f"No middy {version} wheel in {distribution}"
    for w in wheels:
        assert w.name.startswith(f"middy-{version}-{prefix}"), w.name
        with ZipFile(w) as archive:
            wheel = BytesParser().parsebytes(
                archive.read(f"middy-{version}.dist-info/WHEEL")
            )
            tags = wheel.get_all("Tag", [])
            assert tags and all(t.startswith(prefix) for t in tags)
            names = archive.namelist()
            assert "middy/midi.pyi" in names
            assert {
                "middy/_core.pyi",
                "middy/messages.py",
                "middy/messages.pyi",
                "middy/midi.py",
                "middy/events.py",
                "middy/events.pyi",
                "middy/midi1.py",
                "middy/midi1.pyi",
                "middy/controls.py",
                "middy/controls.pyi",
                "middy/_ufor_cli.py",
                "middy/tuning.py",
                "middy/tuning.pyi",
                "middy/_tuning_cli.py",
                "middy/gm.py",
                "middy/ump.py",
                "middy/ump.pyi",
                "middy/gm.pyi",
                "middy/universal.py",
                "middy/universal.pyi",
                "middy/mpe.py",
                "middy/mpe.pyi",
                "middy/timecode.py",
                "middy/timecode.pyi",
                "middy/ci.py",
                "middy/ci.pyi",
                "middy/testing.py",
                "middy/testing.pyi",
                "middy/metrics.py",
                "middy/metrics.pyi",
                "middy/_ci_cli.py",
                "middy/inspection.py",
                "middy/inspection.pyi",
                "middy/notes.py",
                "middy/notes.pyi",
                "middy/routing.py",
                "middy/routing.pyi",
                "middy/topology.py",
                "middy/topology.pyi",
                "middy/discovery.py",
                "middy/_transfer_cli.py",
                "middy/_topology_cli.py",
                "middy/_routing_cli.py",
                "middy/_patch.py",
                "middy/cli.py",
                "middy/_cli.py",
                "middy/_monitor.py",
                "middy/smf.py",
                "middy/smf.pyi",
                "middy/sysex.py",
                "middy/sysex.pyi",
                "middy/clip.py",
                "middy/clip.pyi",
                "middy/archive.py",
                "middy/archive.pyi",
                "middy/_errors.py",
            } <= set(names)
            assert "middy/py.typed" in names
            assert {
                "middy/_clients.py",
                "middy/_transport.py",
                "middy/_worker.py",
                "middy/_native.pyi",
            } <= set(names)
            assert archive.read("middy/__init__.py")
            assert any(
                n.startswith("middy/_core.") and n.endswith((".so", ".pyd"))
                for n in names
            )
            (metadata_name,) = (n for n in names if n.endswith(".dist-info/METADATA"))
            metadata = BytesParser().parsebytes(archive.read(metadata_name))
            entry_points = archive.read(
                metadata_name.rsplit("/", 1)[0] + "/entry_points.txt"
            ).decode()
            assert "middy=middy.cli:main" in entry_points.replace(" ", "")
            assert metadata["Name"] == "middy"
            assert metadata["Version"] == version
            assert metadata["Requires-Python"] == ">=3.13"
            for minor in (13, 14, 15):
                assert (
                    f"Programming Language :: Python :: 3.{minor}"
                    in metadata.get_all("Classifier", [])
                )
            requirements = [
                Requirement(r) for r in metadata.get_all("Requires-Dist", [])
            ]
            assert {r.name for r in requirements} == {
                "ufor",
                "pydantic",
                "tyro",
                "reccy",
            }
            assert set(metadata.get_all("Provides-Extra", [])) == {"cli", "ufor"}
            ufor = next(r for r in requirements if r.name == "ufor")
            assert str(ufor.specifier) == ">=0.4.0"
            for python in ["3.11", "3.13", "3.15"]:
                for extra, optional in [
                    ("", set()),
                    ("cli", {"tyro"}),
                    ("ufor", {"ufor"}),
                ]:
                    environment = {
                        "extra": extra,
                        "python_version": python,
                        "python_full_version": f"{python}.0",
                    }
                    assert {
                        r.name
                        for r in requirements
                        if r.marker is None or r.marker.evaluate(environment)
                    } == {"pydantic", "reccy"} | optional
            assert metadata["License-Expression"] == "MIT"
            notices = (
                "LICENSE",
                "crates/middy/THIRD_PARTY_NOTICES.md",
                "crates/middy/third_party/libremidi/LICENSE.md",
                "crates/middy/third_party/libremidi/SOURCE.md",
            )
            for path in notices:
                member = metadata_name.rsplit("/", 1)[0] + "/licenses/" + path
                assert archive.read(member) == (project / path).read_bytes()
            assert (
                archive.read("middy/midi.pyi")
                == (project / "middy" / "midi.pyi").read_bytes()
            )
            if "manylinux" in w.name:
                assert not any(".libs/libasound" in n for n in names)


def test_source_distribution_contains_build_typing_and_test_sources(
    distribution: Path,
) -> None:
    project = Path(__file__).resolve().parents[2]
    version = tomllib.loads((project / "Cargo.toml").read_text())["package"]["version"]
    sources = list(distribution.glob(f"middy-{version}.tar.gz"))
    assert sources, f"No middy {version} source distribution in {distribution}"
    for s in sources:
        with tarfile.open(s) as archive:
            names = {n.partition("/")[2] for n in archive.getnames()}
            assert {
                "Cargo.toml",
                "Cargo.lock",
                "pyproject.toml",
                "README.md",
                "doc/migration.md",
                "doc/rust-examples.md",
                "doc/input.md",
                "doc/archive-format.md",
                "doc/files.md",
                "doc/testing.md",
                "test/test_guide_examples.py",
                "crates/middy/examples/qualification.rs",
                "crates/middy/examples/qualification_transport.rs",
                "test/qualification/measure.py",
                "test/qualification/native.py",
                "test/qualification/startup.py",
                "test/qualification/access.py",
                "test/native/coremidi_access.cpp",
                "test/native/middy_reopen.py",
                "crates/middy/third_party/libremidi/include/libremidi/backends/coremidi/notifications.hpp",
                "crates/middy/third_party/libremidi/tests/unit/coremidi_keeper.cpp",
                "crates/middy/third_party/libremidi/tests/unit/winmm_discovery.cpp",
                "LICENSE",
                "crates/middy/LICENSE",
                "crates/middy/third_party/libremidi/SOURCE.md",
                "crates/middy/THIRD_PARTY_NOTICES.md",
                "middy/midi.pyi",
                "middy/py.typed",
                "middy/_clients.py",
                "middy/_transport.py",
                "middy/_worker.py",
                "middy/_native.pyi",
                "src/ci.rs",
                "src/inspection.rs",
                "src/notes.rs",
                "src/routing.rs",
                "src/topology.rs",
                "crates/middy/src/topology.rs",
                "crates/middy/tests/tuning_query.rs",
                "middy/_tuning_cli.py",
                "test/test_tuning_query.py",
                "test/test_tuning_cli.py",
                "middy/_ufor_cli.py",
                "test/test_ufor_cli.py",
                "test/test_with_gap.py",
                "test/test_capture_cli.py",
                "middy/_transfer_cli.py",
                "test/test_transfer_cli.py",
                "crates/middy/tests/topology.rs",
                "test/test_topology.py",
                "test/test_discovery.py",
                "crates/middy/src/routing.rs",
                "crates/middy/tests/routing.rs",
                "test/test_routing.py",
                "test/test_patch.py",
                "crates/middy/src/notes.rs",
                "crates/middy/tests/notes.rs",
                "test/test_notes.py",
                "test/test_note_inspection.py",
                "src/comparison.rs",
                "crates/middy/src/comparison.rs",
                "crates/middy/src/inspection_timing.rs",
                "crates/middy/tests/comparison.rs",
                "crates/middy/src/inspection_timing_tests.rs",
                "middy/cli.py",
                "middy/_cli.py",
                "test/test_cli.py",
                "test/test_monitor.py",
                "middy/_monitor.py",
                "test/test_comparison.py",
                "crates/middy/src/inspection.rs",
                "crates/middy/tests/inspection.rs",
                "test/test_inspection.py",
                "crates/middy/src/ci.rs",
                "crates/middy/src/testing.rs",
                "crates/middy/tests/testing.rs",
                "src/testing.rs",
                "src/metrics.rs",
                "crates/middy/src/metrics.rs",
                "crates/middy/tests/metrics.rs",
                "middy/metrics.py",
                "middy/metrics.pyi",
                "test/test_metrics.py",
                "test/test_testing.py",
                "crates/middy/tests/ci_browser.rs",
                "test/test_ci_browser.py",
                "crates/middy/tests/ci.rs",
                "crates/middy/tests/fixtures/ci.txt",
                "test/test_ci.py",
                "test/native/middy_ci_loopback.py",
                "src/files.rs",
                "src/archive.rs",
                "src/event_values.rs",
                "src/live.rs",
                "src/recording.rs",
                "src/playback.rs",
                "src/file_timing.rs",
                "src/event_views.rs",
                "crates/middy/src/smf.rs",
                "crates/middy/src/sysex.rs",
                "crates/middy/src/clip.rs",
                "crates/middy/src/archive.rs",
                "crates/middy/src/events.rs",
                "crates/middy/src/live.rs",
                "crates/middy/src/recording.rs",
                "crates/middy/src/playback.rs",
                "crates/middy/src/file_timing.rs",
                "crates/middy/src/event_views.rs",
                "crates/middy/tests/files.rs",
                "crates/middy/tests/archive.rs",
                "crates/middy/tests/fixtures/archive-v2.txt",
                "crates/middy/tests/live.rs",
                "crates/middy/tests/file_timing.rs",
                "crates/middy/tests/event_views.rs",
                "test/test_files.py",
                "test/test_archive.py",
                "test/test_live.py",
                "test/test_file_timing.py",
                "test/test_event_views.py",
                "test/native/middy_typed_loopback.py",
                "test/native/middy_sysex_loopback.py",
                "src/lib.rs",
                "src/messages.rs",
                "src/midi1.rs",
                "src/controls.rs",
                "src/tuning.rs",
                "src/profiles.rs",
                "src/profile_engines.rs",
                "src/ump.rs",
                "src/packets.rs",
                "src/ports.rs",
                "src/transport_tests.rs",
                "middy/events.py",
                "middy/events.pyi",
                "middy/midi1.py",
                "middy/midi1.pyi",
                "middy/controls.py",
                "middy/controls.pyi",
                "middy/tuning.py",
                "middy/tuning.pyi",
                "middy/gm.py",
                "middy/ump.py",
                "middy/ump.pyi",
                "middy/gm.pyi",
                "middy/universal.py",
                "middy/universal.pyi",
                "middy/mpe.py",
                "middy/mpe.pyi",
                "middy/timecode.py",
                "middy/timecode.pyi",
                "middy/ci.py",
                "middy/ci.pyi",
                "middy/testing.py",
                "middy/testing.pyi",
                "middy/_ci_cli.py",
                "middy/smf.py",
                "middy/smf.pyi",
                "middy/sysex.py",
                "middy/sysex.pyi",
                "middy/clip.py",
                "middy/clip.pyi",
                "middy/archive.py",
                "middy/archive.pyi",
                "middy/_errors.py",
                "crates/middy/Cargo.toml",
                "crates/middy/build.rs",
                "crates/middy/native/CMakeLists.txt",
                "crates/middy/native/bridge.h",
                "crates/middy/native/bridge.cpp",
                "crates/middy/native/publish.cpp",
                "crates/middy/src/transport/mod.rs",
                "crates/middy/src/midi1.rs",
                "crates/middy/src/controls.rs",
                "crates/middy/src/tuning.rs",
                "crates/middy/src/gm.rs",
                "crates/middy/src/gm_extensions.rs",
                "crates/middy/src/ump.rs",
                "crates/middy/src/ump_values.rs",
                "crates/middy/src/ump_stream.rs",
                "crates/middy/src/translation.rs",
                "crates/middy/src/ump_helpers.rs",
                "crates/middy/tests/ump.rs",
                "crates/middy/tests/fixtures/ump.txt",
                "test/test_ump.py",
                "crates/middy/src/velocity.rs",
                "crates/middy/tests/profile_engines.rs",
                "crates/middy/tests/fixtures/profile-engines.txt",
                "test/test_profile_engines.py",
                "crates/middy/src/gm_tables.rs",
                "crates/middy/src/mpe.rs",
                "crates/middy/src/universal.rs",
                "crates/middy/src/timecode.rs",
                "crates/middy/tests/profiles.rs",
                "crates/middy/tests/fixtures/profiles.txt",
                "test/test_profiles.py",
                "crates/middy/tests/tuning.rs",
                "crates/middy/tests/fixtures/tuning.txt",
                "test/test_ufor_tuning.py",
                "test/test_tuning.py",
                "crates/middy/tests/controls.rs",
                "crates/middy/tests/fixtures/commands.txt",
                "test/test_controls.py",
                "crates/middy/tests/byte_codec.rs",
                "crates/middy/tests/fixtures/midi1.txt",
                "test/test_codecs.py",
                "crates/middy/src/transport/native.rs",
                "crates/middy/src/transport/ingress.rs",
                "crates/middy/src/transport/worker.rs",
                "crates/middy/src/transport/ffi.rs",
                "crates/middy/tests/coremidi_boundary.rs",
                "crates/middy/tests/macos_loopback.rs",
                "crates/middy/tests/coremidi-fixture/Cargo.toml",
                "crates/middy/tests/coremidi-fixture/build.rs",
                "crates/middy/tests/coremidi-fixture/src/lib.rs",
                "crates/middy/tests/coremidi-fixture/coremidi.cpp",
                "crates/middy/third_party/libremidi/include/libremidi/libremidi-c.cpp",
                "crates/middy/third_party/libremidi/LICENSE.md",
                "crates/middy/src/lib.rs",
                "crates/middy/src/messages.rs",
                "src/lifecycle.rs",
                "test/native/middy_callbacks.py",
                "crates/middy/tests/support/subprocess_worker.rs",
                "test/native/middy_messages.py",
                "test/test_isolation.py",
            } <= names
            assert not any(n.startswith(("target/", ".venv/", ".git/")) for n in names)
