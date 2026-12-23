# 🐶 `middy`: A fast and full-featured MIDI library for Python and Rust 🐶

Send, receive, record and replay MIDI in Python and Rust on macOS, Linux and
Windows. Both APIs support MIDI 1, SysEx, tuning, MPE and MIDI 2.0 packets.
Live MIDI 2.0 requires a UMP backend. Windows currently uses WinMM for MIDI 1.

## Install for Python

With Python 3.13 or later, use a binary wheel when one is available for your
platform and Python version. This command requires wheels for all dependencies
and will stop if any are missing. You don't need a Rust compiler.

```sh
python -m pip install --only-binary=:all: middy
```

Install `middy[ufor]` to convert uFor tunings or export Scala scales to MIDI
Tuning Standard SysEx. [Tuning guide](doc/tuning.md)

## Play middle C

Connect a synthesizer and select its output port by the name shown by
`output.ports()`. The example expects a single output.

```python
import middy as md

output = md.Output()
port, = output.ports()
with output.connect(port):
    output.send(md.Note("500 ms", 60))
```

Continue with the [Python examples](doc/examples.md) or
[Rust examples](doc/rust-examples.md). For source builds and platform
requirements, see the [contributor guide](README.ai.md#build-and-qualification).
