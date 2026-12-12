# Middy audit follow-up

The [original audit](https://github.com/rec/middy/blob/2d39d69/plan/issues.md)
describes the failure cases. The numbers below refer to that revision.

| Findings | Resolution |
| --- | --- |
| 1, 5, 12 | Recording validates limits and declarations before truncation, allocates queue space on demand and drains accepted records before writing the trailer. |
| 2, 4, 10 | WinMM checks the selected snapshot, validates returned buffers, bounds the SysEx release wait and reports unresolved native ownership. |
| 3, 7, 8 | Input orders overlapping callbacks by admission, propagates native failures and checks for shutdown during sustained ALSA traffic. |
| 6, 17, 21 | Python retires late opens, freezes filter collections and shares worker setup. Both APIs use one live recording implementation for port and clock changes. |
| 9 | Worker replies have separate aggregate limits for control data and packet payloads. |
| 11, 16, 18, 22 | File views reject reentrant access and validate options before taking the cursor. Path reads are buffered. Stream adapters and overwrite policies are separate from the format bindings. |
| 13, 14 | SysEx receive measures selected wire data, applies the requested payload limit and publishes the completed file exclusively. |
| 15 | Direct Python reader copies check recovery status. The [copy guide](../README.ai.md#recording-and-copying) covers strict Rust copies and explicit salvage in both languages. Generic iterators cannot convey a separate reader status. |
| 19, 20 | Matching routes share event classification. Archive checksums use a lookup table. Complete seven-bit SysEx dumps avoid decoder simulation. |
| 23–26 | The guides cover bounded memory, single-source replay, clock mapping, verified backups and current API names. |

## Qualification

The [platform qualification plan](qualification.md#open-gates) tracks the
remaining device checks. On Linux, exercise interrupted reads, queue overruns
and shutdown under continuous traffic. On Windows, check unplugging a selected
port and closing after a stalled transfer. A driver call that never returns
can still block in-process operation. Use subprocess isolation when a deadline
must survive a blocked driver.
