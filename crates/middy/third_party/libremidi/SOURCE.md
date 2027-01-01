# Vendored libremidi source

Both Rust and Python build the native transport from this snapshot of the
[`middy` branch](https://github.com/rec/libremidi/tree/middy) of
`git@github.com:rec/libremidi.git`. Building middy requires no Git checkout
of libremidi. The branch is rebased periodically. Use the tag to reproduce
this version after a rebase.

- Revision: `0d987c4e5b9f46061fab9cdadd2399cb15ab2d50`
- Tag: [middy-0d987c4](https://github.com/rec/libremidi/tree/middy-0d987c4)
- Upstream: [celtera/libremidi at 511120b](https://github.com/celtera/libremidi/commit/511120bf9cb7b5630012a6b606e260847ccc5283)

## Changes carried on the branch

1. [1d02c26](https://github.com/rec/libremidi/commit/1d02c261ed512c844ebd341ed677a636c3c053ef)
   Read and write CoreMIDI names as UTF-8, respecting the length of string views.
2. [6e6d32f](https://github.com/rec/libremidi/commit/6e6d32fa3db79e5ff336c5f98765a4a0ec4856f9)
   Report the failing CoreMIDI property query’s status and object ID.
3. [7dc3fdf](https://github.com/rec/libremidi/commit/7dc3fdf01f0ed2dcd46284053c48b0d7c02e2b28)
   Keep the CoreMIDI notification client alive and track virtual endpoint creation and disposal.
4. [ddb70c6](https://github.com/rec/libremidi/commit/ddb70c604b5839b3527a62652fa8cf5ecc96627e)
   Check WinMM capability queries and reject stale port snapshots.
5. [e3ea95b](https://github.com/rec/libremidi/commit/e3ea95b8bbe374f898ee9bc0ba3e1c44c8be7c49)
   Retain WinMM buffers until release and drain callbacks on WinMM and Windows MIDI Services input.
6. [851085e](https://github.com/rec/libremidi/commit/851085e1205fd094ab9f10d2c5a506602c3c9324)
   Report terminal ALSA input errors and check for shutdown even under sustained traffic.
7. [fdb63cc](https://github.com/rec/libremidi/commit/fdb63cc32a16bb8ebfbd1f3847b3ae645166edfd)
   Keep C handles retryable when close or failed-open cleanup fails.
8. [0d987c4](https://github.com/rec/libremidi/commit/0d987c4e5b9f46061fab9cdadd2399cb15ab2d50)
   Check ALSA sequencer MIDI 1 and UMP writes and stop on uncertain delivery.

The CoreMIDI notification client and its thread live until process exit.
Keep the library loaded for that lifetime. Creation and disposal wait up to
two seconds for an acknowledgement. Retrying after a late acknowledgement
does not repeat a successful native disposal.

For CoreMIDI byte and UMP ports, WinMM ports and Windows MIDI Services input,
the C API can return an error with a live handle, even after a failed open.
Keep the handle and callback context alive until the corresponding free
operation succeeds. Direct C++ destruction cannot provide this guarantee.

## Updating the snapshot

Make changes in the fork. Rebase `middy` onto `celtera/libremidi`'s
`master`, dropping fixes already incorporated upstream. Review the series
with `git range-diff` and run the backend tests. Give the tested tip a new
permanent tag and push the branch and tag. Leave older tags in place.

From the middy project root, set `fork` to the local libremidi checkout
and `tag` to the new tag. Export the same paths each time.

```sh
mkdir -p target
vendor=crates/middy/third_party/libremidi
git -C "$fork" archive --format=tar --output="$PWD/target/libremidi.tar" "$tag" \
  CMakeLists.txt LICENSE.md README.md cmake include src \
  tests/include_catch.hpp tests/unit tests/integration
tar -xf target/libremidi.tar -C "$vendor"
```

Remove files deleted upstream. Compare the staged paths and blob IDs with
`git ls-tree -r` for the tag. Only this file and `.gitattributes` are local.
Update the revision here and in [the notices](../../THIRD_PARTY_NOTICES.md).

Run the device-free native targets in [CI](../../../../.github/workflows/ci.yml)
and the Python and Rust suites with `just test`. The native tests use Catch2.
The full upstream test corpus and examples are omitted. Production builds
disable those tests and examples.
