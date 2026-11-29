# Middy code audit

## Release qualification

**Verify public installation of middy with uFor.** At the November 29 audit,
PyPI listed a CPython 3.13 macOS arm64 wheel and an sdist for middy 0.3.0.
The wheel required `ufor>=0.2.0`, and the public index offered only 0.1.0.
Checkout tests used a Git pin. After a compatible uFor
wheel is available, verify installation on all release matrix targets and
check that their wheels actually reach the package index. The release
workflow uploads CI artifacts. Public wheel inventory needs its own check.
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
