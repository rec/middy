# 🐶 `middy`: A fast, full-featured MIDI library for Python and Rust 🐶

## What is it?

`middy` is a library to send, receive, record and replay MIDI, in Python and in Rust, on
Linux, MacOS, and Windows.

`middy` handles MIDI 1, MIDI 2, MPE (polyphonic expression), MTS (tuning) and SysEx. It
is designed to make simple things easy, and harder things straight-forward.

```python
import middy as md

# Play C4 for 0.5 seconds
md.Output().send(md.TimedNote(0.5, 'C4'))
```

## Why this and not `mido` or `python-rtmidi`?

I have used the excellent `mido` library for a very long time, but I had a lot of ideas,
I wanted to experiment with MIDI 2, and I also wanted a MIDI library that worked
similarly in Rust and Python for my other computer music contraptions - thus `middy`.

Under the covers, it uses the well-known and well-tested C++ libremidi library for
handling specific platforms and hardware, so cross-platform compatibility is good.

How does it compare with `mido` and `python-rtmidi` for speed and memory?
That depends on what you're doing. See the [benchmarks](https://github.com/rec/middy/blob/main/benchmark/README.md).

If you wobble the USB port a little by mistake, `middy` can reconnect and
play the last half second of channel messages. This works in your own
send loop as well as in [routing and forwarding](doc/input.md#when-a-device-goes-offline).
Scheduled playback still reports an error if it can't send on time.

And it has a lot more features than `mido`:

* Recording and playback
* Lots of named things:
  * Notes (C4 instead of 60)
  * Midi messages (NoteOn, ControlChange, ... instead of Message)
  * New convenience classes: Chord, Rest, TimedNote
* MPE, MTS, General MIDI, MIDI-CI
* MIDI 2
* Note lengths, rests and gaps in beats at your chosen tempo
* Strong typing for all API functions
* A test harness for developers using `middy` for their own programs
* More...

NOTE: this is an ALPHA RELEASE. While it is hoped that the API will remain stable, there
may be significant changes in APIs depending on critiques and issues found during the
alpha period.

## A note on AI usage

This document was written by a human, but the library's Python and Rust code is entirely
written by a coding assistant, guided by yours truly.

I've been writing MIDI programs for over forty years now, so I didn't do this lightly,
and I spent considerable effort on the API, architecture, naming, functionality,
testing, and teasing out errors and waste, but aside from a few examples, every
character of the Rust and Python was written by the coding assistant.

I believe the quality, performance and reliability of this program are fairly high.
Please [file an issue](https://github.com/rec/middy/issues/new) for any bugs, problems,
performance defects, badly-named or poorly-documented API items, feature suggestions,
comments or complaints.

[Python examples](https://github.com/rec/middy/blob/main/doc/examples.md)

[Rust examples](https://github.com/rec/middy/blob/main/doc/rust-examples.md)

[User guide](https://github.com/rec/middy/blob/main/doc/index.md)

## How's the code?

```python
import middy as md

def play_c4(duration: float | str) -> None:
    md.Output().send(md.TimedNote(duration, 'C4'))

play_c4(0.5)
play_c4('500 ms')
play_c4('1 / 2')

def transpose_up_one_octave() -> None:
    with md.Output() as o, md.Input() as source:
        for msg in source:
            o.send(msg.transpose('1 octave'))  # 12 also works

def split_on_c4() -> None:
    with md.Output() as o, md.Input(channel=(1, None)) as source:
        o.send(md.ProgramChange(34, channel=2), md.ProgramChange(81, channel=3))

        for msg in source:
            if (note := getattr(msg, 'note', None)) is not None:
                channel = 2 if note < md.notes.C4 else 3
                o.send(msg.replace(channel=channel))
            elif getattr(msg, 'channel', None) is not None:
                o.send(msg.replace(channel=2), msg.replace(channel=3))
            else:
                o.send(msg)
```

```rust,no_run
use middy::{events::Payload, notes, AnyMessage, Input, Message, Output, ProgramChange, TimedNote};
use std::time::Duration;

fn play_c4(duration: Duration) {
    let note = TimedNote::new(duration, "C4").unwrap();
    Output::new().send(note).unwrap();
}

fn main() {
    play_c4(Duration::from_secs_f64(0.5));
    play_c4(Duration::from_millis(500));
    play_c4(Duration::from_secs(1) / 2);
}

fn transpose_up_one_octave() {
    let mut o = Output::new();
    for msg in Input::new() {
        o.send(msg.unwrap().transpose(12)).unwrap();
    }
}

fn split_on_c4() {
    let mut o = Output::new();
    let bass = ProgramChange::new(34).unwrap().with_channel(2).unwrap();
    let lead = ProgramChange::new(81).unwrap().with_channel(3).unwrap();
    o.send((bass, lead)).unwrap();

    for msg in Input::new().with_channels([Some(1), None]).unwrap() {
        let Payload::Message(msg) = msg.unwrap() else { continue };
        let note = match &msg {
            AnyMessage::NoteOn(m) => m.note(),
            AnyMessage::NoteOff(m) => m.note(),
            AnyMessage::PolyPressure(m) => m.note(),
            _ if msg.channel().is_none() => {
                o.send(msg).unwrap();
                continue;
            }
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

## Install for Python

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
