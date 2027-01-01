# Remaining work

## Platform qualification

Agree on the host, workload and permitted endpoints before testing. Start with
device-free tests. Get separate approval for software loopback, physical traffic
and fault injection. Use unique test endpoints and a recovery procedure for
each named device. Never send an unsolicited reset, tuning change or restore.

| Target | Checks still needed |
| --- | --- |
| macOS CoreMIDI | Test MIDI 1 and UMP on the target OS versions and architectures. Check device removal, reopen and resource use across repeated connections. |
| Windows WinMM | Arrange a loopback route. Check stale port selection, unplugging and close after a stalled SysEx transfer. |
| Windows MIDI Services | Pin the SDK and build tools, then qualify native UMP before enabling the backend. |
| Linux ALSA | Test sequencer and raw separately. Check interrupted reads, overruns and shutdown under continuous traffic. Qualify UMP separately where available. |

For each backend, test capture, replay, loss reporting and close. Check SysEx
and tuning queries against the supported device and firmware. Record what
happens after disconnect, reconnect, driver failure and an uncertain send.

## Linux procedure

1. Record OS, kernel, architecture, libc, ALSA, toolchain and Python versions.
   Check free space, ALSA headers, `libasound.so.2` and permissions on
   `/dev/snd/seq`. Report missing prerequisites before changing the host.
2. Install the [build requirements](../README.md#build-requirements) and
   use Python 3.13. Run `uv sync --locked --no-editable --all-extras` and
   `just test` to run the Python and Rust tests sequentially.
   Build the release examples and collect the baseline below.
3. Once authorized, run the supervised MIDI 1 sequencer cases in
   [measure.py](../test/qualification/measure.py) for Rust, both Python modes,
   typed capture and SysEx. Check UMP capabilities before `ump_ci` and `reopen`.
4. Record the interface, cable route, ports and duration for physical tests.
   Report successes, failures, skips and timeouts separately for each route.

## Resource budgets

Run these device-free workloads on each target host.

```sh
cargo build --locked --release -p middy --examples
target/release/examples/qualification
uv run --no-sync pytest -s -n 0 test/qualification/measure.py -k 'not native'
```

Record the revision, build profile, host load, stream count, rate, maximum
payload and recording duration. Separate startup from sustained use. Measure
CPU, memory, threads, handles, storage, latency, dropped events and recording
completion across the entire process tree. Include isolated workers and
resources retained after close. Record sampling intervals and missing data.

Agree on application limits from the baseline. Repeat under normal load and
overload, and compare the results with those limits.

## Release checks

1. Decide which archive versions to support before promising compatibility.
2. Run `just check-release` on the target host with the
   [build requirements](../README.md#build-requirements) and uv installed.
   It builds a wheel for each of CPython 3.13, 3.14 and 3.15, checks the
   artifacts and tests each wheel outside the checkout on its matching interpreter.
   It checks locked dependencies and fresh installs with published dependency
   wheels. It leaves `dist/` untouched and publishes nothing.
   Check linked libraries, notices and provenance.
3. Run [CI](../.github/workflows/ci.yml) with `check_index` enabled for the
   candidate commit. Require wheel-only installation on every target before
   publication. Record the commit, filenames and results.
4. After publication, verify fresh wheel-only installs from the index. If a
   platform fails, pause distribution, identify affected artifacts, yank the
   affected version and verify the replacement before publishing it.
5. On each libremidi update, rebase the fork's `middy` branch onto upstream,
   [tag and vendor the tested revision](../crates/middy/third_party/libremidi/SOURCE.md),
   update notices and rerun the backend regressions.

## Additional work beyond the prompt

None.
