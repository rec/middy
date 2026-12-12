# Vendored libremidi source

Repository: `git@github.com:rec/libremidi.git`

Revision: `a3d7d168615675f1257b5f5bc480cae2e75b5510`

Imported 2026-10-16 from the fork's `codex/checked-winmm-discovery` branch, based
on `master` at `53a94516cc280fa63f6de12bfe279ba3c26d02b9`. This is a commit pin,
not the previously audited upstream v5.4.3 release archive. The fork already
contained other changes at base `996a73c216756de2dd6d58e66245ecae4830f9ff`.

Local Middy changes after this pin check WinMM snapshots, input buffers,
output ownership and error propagation. ALSA input reports terminal errors
and checks shutdown during sustained traffic. The WinMM fixtures cover
stale snapshots, invalid buffers, failed submission, release and close.

The fork fixes are separate commits:

- [a3d7d16](https://github.com/rec/libremidi/commit/a3d7d168615675f1257b5f5bc480cae2e75b5510):
  replace the callback-free keeper with one process-lifetime notification-loop
  thread and private client, including discovery-only use. Ordinary operations
  remain on their per-client owner threads. A fixed 256-event sequence history
  acknowledges virtual endpoint creation/disposal, with steady-clock two-second
  waits. History overflow fails explicitly; old notifications cannot satisfy a
  later operation. The internal callback retains no application pointers.
  Successful native disposal is recorded before waiting, so a late acknowledgement
  cannot cause a second SDK disposal. Checked C API cleanup retains failed objects
  as before; direct C++ teardown remains outside that guarantee. Keep the linked
  library loaded until process exit, because the private loop and client persist.
  Startup failure can be retried on a later explicit request; a failed/stopped
  running loop is not restarted automatically. Existing keeper/teardown targets
  now deliver fake notifications through the actual private run loop and cover
  stale acknowledgements, timeout, overflow and delayed disposal acknowledgement.

- [faf5b3b](https://github.com/rec/libremidi/commit/faf5b3bf724b2de162a8bdacf2f57b2687d9a790):
  preserve the failing CoreMIDI integer-property query's OSStatus and report it
  with the object handle during discovery. Failed reads still return no port;
  no retries, skipped errors or changed discovery policy are introduced.

- [69e060e61b2d4962f283a9838f3307edb050a9bd](https://github.com/rec/libremidi/commit/69e060e61b2d4962f283a9838f3307edb050a9bd):
  reject failed integer-property queries; report a discovery error and omit
  the port rather than inventing an ID.
- [bf6f3cbfb50d8e22649511b1adb4e7e8eb012be9](https://github.com/rec/libremidi/commit/bf6f3cbfb50d8e22649511b1adb4e7e8eb012be9):
  convert name properties to checked, length-aware UTF-8 data with automatic
  Core Foundation ownership; remove the fixed buffer and C-string assumption.

- [debce21b71838cf205749ceafd9a17da397af823](https://github.com/rec/libremidi/commit/debce21b71838cf205749ceafd9a17da397af823):
  propagate endpoint/port disposal failure, retain callback-bearing ports after
  failed connection setup, and preserve the input handle through the C API until
  checked cleanup succeeds. A failed `midi_in_new` may return a non-null handle;
  callers must retain both it and callback context until `midi_in_free` succeeds.
  Direct C++ destruction is outside this checked C API contract.
- [56eedef9c6b6d8a5a4cc5bed0d4bd2cdaf08d209](https://github.com/rec/libremidi/commit/56eedef9c6b6d8a5a4cc5bed0d4bd2cdaf08d209):
  scope the explicit pre-delete close to CoreMIDI. Other backends retain their
  existing destructor behavior; this patch does not certify their teardown.

- [0932a62c05117a8f9b9d9b86ebac326c059531ba](https://github.com/rec/libremidi/commit/0932a62c05117a8f9b9d9b86ebac326c059531ba):
  extend checked input deletion to WinMM and Windows MIDI Services. A shared
  callback-lifetime guard rejects self-close, suppresses retired delivery and
  retains the object until active callbacks finish. WinMM can finish cleanup
  after its device handle has closed; MIDI Services records revoked/disconnected
  state and clears its endpoint only after draining, making success idempotent.

- [07c7cfb1237be1ddeaa097a81f79cc9456c087ee](https://github.com/rec/libremidi/commit/07c7cfb1237be1ddeaa097a81f79cc9456c087ee):
  add the Windows-only `winmm_teardown_test` with test-local fake device calls.
  It covers failed close, successful native close with an active callback,
  repeated timeout, rejected reopen and callback self-close. This target has
  not been compiled or run on this Mac; Windows validation is required.

- [b6a0d29](https://github.com/rec/libremidi/commit/b6a0d29):
  check CoreMIDI byte/UMP output endpoint and port disposal before C API deletion.
  Failed disposal preserves the handle, flags and callback context; failed open
  uses the same checked rollback. Failed output-port creation no longer disposes
  the client ahead of its destructor. Client-level disposal errors, other output
  backends and direct C++ destruction remain outside this check.
- [53a9451](https://github.com/rec/libremidi/commit/53a9451):
  initialize WinMM's output handle and all short-message DWORD bytes. The
  Windows-only output test covers unopened/failed-open destruction and zero
  padding for one-, two- and three-byte packets. It has not run on Windows yet.

- [b6c7dfe](https://github.com/rec/libremidi/commit/b6c7dfe699eb9f46ebf14ba8336e12d2f6579205):
  check WinMM capability-query results before reading any returned metadata,
  report failed queries and omit affected ports. Duplicate names are counted
  from successful snapshots, eliminating repeated native queries. An atomic
  reporting guard suppresses reentrant/concurrent error hooks without waiting
  on user code or sharing a non-atomic recursion flag. The ANSI and Unicode
  `winmm_discovery` regression targets cover failed queries with untouched
  outputs, successful metadata, duplicate names, recovery and error-hook
  reentrancy/concurrency. They still require Windows compilation/execution.
  Microsoft's [input](https://learn.microsoft.com/en-us/windows/win32/api/mmeapi/nf-mmeapi-midiingetdevcapsa)
  and [output](https://learn.microsoft.com/en-us/windows/win32/api/mmeapi/nf-mmeapi-midioutgetdevcapsw)
  contracts require checking the returned error code.

- [189334f](https://github.com/rec/libremidi/commit/189334fdac4292605f6eecf650efbc06f857fe2a):
  retain one private callback-free CoreMIDI keeper client for process lifetime,
  before creating owned MIDI 1/UMP or notification clients. This follows
  [Apple's last-client disposal warning](https://developer.apple.com/documentation/coremidi/midiclientdispose%28_%3A%29).
  Mutex-protected initialization retries a failed keeper creation on a later
  request; a failed ordinary creation does not discard a successful keeper.
  Normal clients/ports still close, borrowed contexts remain caller-owned,
  and uncreated zero clients are not disposed. The small keeper state has no
  static destructor or application callback context. Its client is reclaimed by
  OS process cleanup, not counted as an application connection. There is one
  extra native client per middy MIDI-using process; other loaded MIDI libraries
  may have their own clients. It does not recover a keeper after server failure.
  The sanitized coremidi_keeper_test covers creation failure/retry, concurrent
  MIDI 1/UMP creation and reopening, observers and borrowed-context ownership.

The local UTF-8 name conversion patch is described below. Included
paths are `CMakeLists.txt`, `cmake/`, `include/`, `src/`, `LICENSE.md`, `README.md`,
`tests/include_catch.hpp`, `tests/unit/`, and `tests/integration/`. Upstream
examples, documentation, CI files, and the large MIDI file test corpus are
omitted. These sources support the planned native build and the focused
CoreMIDI regression target; this subset does not promise the full upstream
test suite or examples. Tests remain disabled for production builds.
`SOURCE.md` and `.gitattributes` are import metadata; the latter preserves
upstream line endings and whitespace without relaxing checks on our metadata.

The upstream license texts are retained in [LICENSE.md](LICENSE.md). Preserve
their notices when linking this source into distributed wheels and binaries.

## Regression checks

Local patch: `include/libremidi/system_error2.hpp` uses a class template for
the error resource callbacks. This keeps the dependent copy and move
exception specifications available as class constants and avoids MSVC 19.52
rejecting the member-template type in those specifications. Callback selection
and exception guarantees are preserved.

Local patch: `backends/coremidi/helpers.hpp` interprets names supplied to
`toCFString` as UTF-8 instead of ASCII. Middy's
`high_level_virtual_ports_preserve_messages_and_terminal_close` regression uses
accented text and an emoji through virtual-port creation, discovery and connection
for both byte and UMP transports and both port directions.

`tests/unit/coremidi_properties.cpp` supplies deterministic CoreMIDI property
getter stubs. A failed integer query does not write its output. String values
are real Core Foundation objects; conversion tests cover long ASCII, multibyte
UTF-8, embedded NUL, empty values and an unpaired UTF-16 surrogate. The observer
failure path is tested without creating MIDI clients or querying devices.

The property target passes 30 assertions in four test cases. The teardown target
passes 83 assertions in five test cases, using fake CoreMIDI clients, ports and
endpoints. It checks failure retention, repeated explicit cleanup, a still-live
callback after failure, successful deletion, and both failed-open rollback paths.
The portable callback-lifetime target adds 14 assertions in three cases for
self-close, nested/overlapping callbacks, drain failure and reopening after drain.
All three targets pass on macOS arm64, and all three also pass with AddressSanitizer and UndefinedBehaviorSanitizer. These checks
exercise property handling, CoreMIDI disposal faults and the shared lifetime
logic. They do not compile or execute the Windows backend headers: native WinMM
and Windows MIDI Services build/test qualification remains outstanding. They do
not establish whole-backend safety or hardware I/O.

Example focused build from the project root:

```sh
cmake -S crates/middy/third_party/libremidi -B target/libremidi-properties -G Ninja \
  -DLIBREMIDI_TESTS=ON -DLIBREMIDI_NO_BOOST=ON \
  -DLIBREMIDI_NO_JACK=ON -DLIBREMIDI_NO_PIPEWIRE=ON \
  -DLIBREMIDI_NO_NETWORK=ON -DLIBREMIDI_NO_KEYBOARD=ON \
  -DCMAKE_BUILD_TYPE=Debug -DCMAKE_OSX_DEPLOYMENT_TARGET=11.0
cmake --build target/libremidi-properties --target coremidi_properties_test coremidi_teardown_test callback_lifetime_test
ctest --test-dir target/libremidi-properties \
  -R '^(coremidi_properties|coremidi_teardown|callback_lifetime)_test$' --output-on-failure
```

The existing upstream test configuration obtains Catch2 when tests are enabled.
Production builds disable tests and avoid test-dependency downloads. The Rust
and Python transport replacement is implemented; native platform qualification
remains separate from source vendoring and software regression checks.
