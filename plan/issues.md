# Middy code audit

## Release qualification

**Verify public installation of Middy 0.3.1.** uFor 0.2.1 provides the tuning
API Middy requires. The public uFor wheel passed the tuning and worker smoke
tests on macOS arm64 and Linux. On Windows, the public reccy 0.2.0 wheel reads
Pint's UTF-8 unit definitions with the system encoding and fails to initialize
tuning. The locked reccy source already reads those files as UTF-8. Repeat
the wheel-only matrix with a public reccy release containing that fix, then
check the public wheel inventory after publication.
[Candidate CI](https://github.com/rec/middy/actions/runs/46420310722)
[Middy index](https://pypi.org/simple/middy/)
· [uFor index](https://pypi.org/simple/ufor/)
· [Wheel-only workflow check](../.github/workflows/ci.yml#L171)

## Deferred platform checks

Qualify real-driver callback retirement, thread and handle pressure, service
failure, hot-plug recovery, and physical MIDI 1 and UMP on the target backends.
Retaining native state until process exit after a failed teardown is the
accepted contract. Simulated tests establish behavior within the fixture.
Track pending host and route checks in the [qualification plan](qualification.md#open-gates).

## Additional work beyond the prompt

None.
