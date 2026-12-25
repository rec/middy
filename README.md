# 🐶 `middy`: A fast, full-featured MIDI library for Python and Rust 🐶

`middy` is a new MIDI library for both Python and Rust that supports MIDI 1 and 2,
MPE (poly expression), MTS (tuning), SysEx and more, on macOS, Linux and Windows.

The API is designed to make simple things easy, and harder things straight-forward.

In Python, you can experiment from the command line:

```python
import middy as md

o = md.Output()

# all these work.
o.send(md.NoteOnOff(0.5, 60))
o.send(md.NoteOnOff('500 ms', 60))
o.send(md.NoteOnOff('1/2 second', 60))
```

Continue with the [Python examples](doc/examples.md) or
[Rust examples](doc/rust-examples.md). For source builds and platform
requirements, see the [contributor guide](README.ai.md#build-and-qualification).
