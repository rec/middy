# 🐶 `middy`: A fast and full-featured MIDI library for Python and Rust 🐶

Send, receive, record and replay MIDI in Python and Rust on macOS, Linux and
Windows. Both APIs support MIDI 1, SysEx, tuning, MPE and MIDI 2.0 packets.
Live MIDI 2.0 requires a UMP backend. Windows currently uses WinMM for MIDI 1.

[User guide](https://github.com/rec/middy/blob/main/doc/index.md) ·
[Python examples](https://github.com/rec/middy/blob/main/doc/examples.md) ·
[Rust examples](https://github.com/rec/middy/blob/main/doc/rust-examples.md) ·
[Migration from v0.4.0](https://github.com/rec/middy/blob/main/doc/migration.md)

## Install for Python

Use standard GIL-enabled CPython 3.13 or later. Choose a binary wheel for your
platform and Python version. This command requires wheels for all dependencies
and will stop if any are missing. You don't need a Rust compiler.

```sh
python -m pip install --only-binary=:all: middy
```

Install `middy[ufor]` to convert uFor tunings or export Scala scales to MIDI
Tuning Standard SysEx. Install `middy[cli]` for the `middy` command or
`middy[cli,ufor]` for `middy ufor-export`.
[Tuning guide](https://github.com/rec/middy/blob/main/doc/tuning.md)

## Install for Rust

From your application directory, add the Rust crate from a local checkout.
Adjust the path to point to the `crates/middy` directory in that checkout.

```sh
cargo add middy --path ../middy/crates/middy
```

Rust applications use the native toolkit directly. You'll need Rust 1.87+,
CMake 3.22+ and a C++20 compiler. See the
[platform requirements](https://github.com/rec/middy/blob/main/README.ai.md#build-and-qualification).

## Play middle C

Connect a synthesizer. This Python example lists the outputs and asks for
the name of the one to play. Copy a name exactly as printed.

```python
import middy as md

output = md.Output()
ports = output.ports()
for port in ports:
    print(port.name)
if not ports:
    raise SystemExit("No MIDI outputs found")
name = input("Output name? ")
matches = [port for port in ports if port.name == name]
if len(matches) != 1:
    raise SystemExit("Choose a name that identifies exactly one output")
with output.connect(matches[0]):
    output.send(md.Note("500 ms", 60))
```

For the API reference, browse the
[Python type stubs](https://github.com/rec/middy/tree/main/middy) or run
`cargo doc -p middy --no-deps --open` from the Middy checkout.
