# 🐶 `middy`: A fast, full-featured MIDI library for Python and Rust 🐶

`middy` sends, receives, records and replays MIDI in Python and Rust. Both APIs
support MIDI 1, MIDI 2, MPE (polyphonic expression), MTS (tuning) and SysEx.

The API is designed to make simple things easy, and harder things straight-forward.

[User guide](https://github.com/rec/middy/blob/main/doc/index.md) ·
[Python examples](https://github.com/rec/middy/blob/main/doc/examples.md) ·
[Rust examples](https://github.com/rec/middy/blob/main/doc/rust-examples.md) ·
[Migration guide](https://github.com/rec/middy/blob/main/doc/migration.md) ·
[Test without MIDI equipment](https://github.com/rec/middy/blob/main/doc/testing.md) · [Benchmarks](https://github.com/rec/middy/blob/main/benchmark/README.md)

## Install for Python

Use GIL-enabled CPython 3.13 or later. We build and test separate wheels
for CPython 3.13, 3.14 and 3.15 on Linux x86-64, macOS on Intel and
Apple Silicon, and Windows x86-64.
To install from wheels, run

```sh
python -m pip install --only-binary=:all: middy
```

Install `middy[cli]` for the command line or `middy[ufor]` for
[uFor tuning conversion](https://github.com/rec/middy/blob/main/doc/tuning.md).

To build from a source checkout, install the
[build requirements](#build-requirements) and run `python -m pip install .`
from the repository root.

## Install for Rust

From your Rust application directory, point Cargo at the crate in a local
middy checkout. Adjust the path to match your checkout.

```sh
cargo add middy --path ../middy/crates/middy
```

## Build requirements

Source builds for both languages need Rust 1.87+, CMake 3.22+ and a C++20
compiler. On macOS install the Command Line Tools. On Windows use the MSVC
C++ tools. On Linux install the ALSA development headers and `pkg-config`.

## Platform support

Live MIDI uses CoreMIDI on macOS 11+, ALSA on Linux and WinMM on Windows.
Live MIDI 2 requires a native UMP backend and endpoint. Windows uses MIDI 1
for live connections and supports UMP encoding, decoding and file operations.

On Linux, install `libasound.so.2` even when using a wheel. ALSA sequencer
connections also need access to `/dev/snd/seq`.

## In code

```python
import middy as md

def play_c4(duration: float | str) -> None:
    md.Output().send(md.TimedNote(duration, 'C4'))

play_c4(0.5)
play_c4('500 ms')
play_c4('1 / 2 second')


def transpose_up_one_octave() -> None:
    with md.Output() as o, md.Input() as source:
        for msg in source:
            o.send(msg.transpose('1 octave'))  # 12 also works

def split_on_c4() -> None:
    with md.Output() as o, md.Input(channel=1) as source:
        o.send(md.ProgramChange(34, channel=2), md.ProgramChange(81, channel=3))

        for msg in source:
            if (note := getattr(msg, 'note', None)) is not None:
                o.send(msg.replace(channel=2 if note < md.notes.C4 else 3))
            elif getattr(msg, 'channel', None) is not None:
                o.send(msg.replace(channel=2), msg.replace(channel=3))
            else:
                o.send(msg)
```

```rust,no_run
use middy::{events::Payload, notes, AnyMessage, Input, Message, TimedNote, Output, ProgramChange};
use std::time::Duration;

fn play_c4(duration: Duration) {
    let note = TimedNote::new(duration, "C4").unwrap();
    Output::new().send(note).unwrap();
}

play_c4(Duration::from_secs_f64(0.5));
play_c4(Duration::from_millis(500));
play_c4(Duration::from_secs(1) / 2);

fn transpose_up_one_octave() {
    let mut o = Output::new();
    for msg in Input::new() {
        o.send(msg.unwrap().transpose(12).unwrap()).unwrap();
    }
}

fn split_on_c4() {
    let mut o = Output::new();
    let bass = ProgramChange::new(34).unwrap().with_channel(2).unwrap();
    let lead = ProgramChange::new(81).unwrap().with_channel(3).unwrap();
    o.send((bass, lead)).unwrap();

    for msg in Input::new().with_channel(1).unwrap() {
        let Payload::Message(msg) = msg.unwrap() else { continue };
        let note = match &msg {
            AnyMessage::NoteOn(m) => m.note(),
            AnyMessage::NoteOff(m) => m.note(),
            AnyMessage::PolyPressure(m) => m.note(),
            _ => {
                let bass = msg.clone().with_channel(2).unwrap();
                let lead = msg.with_channel(3).unwrap();
                o.send((bass, lead)).unwrap();
                continue;
            }
        };
        let channel = if note < notes::C4 { 2 } else { 3 };
        o.send(msg.with_channel(channel).unwrap()).unwrap();
    }
}
```
