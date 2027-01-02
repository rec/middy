# Play notes in Rust

[Add the Rust crate](../README.md#install-for-rust) and check the
[native build requirements](../README.md#build-requirements).
This program plays middle C for half a second on the first MIDI output.

```rust,no_run
use middy::{TimedNote, Output};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut out = Output::new();
    out.send(TimedNote::new(Duration::from_millis(500), "C4")?)?;
    out.close()?;
    Ok(())
}
```

To choose a synth, replace `Output::new()` with
`Output::new().with_port("Synth")?`. Every matching output receives the notes.
To connect before sending, use `let mut out = out.open()?;` for the
configured destinations or `let mut out = out.connect(&port)?;` for one
endpoint from `out.ports()?`. Both methods take ownership of the original
output and return the connected output.

You can specify middle C as `60`, `"C4"` or `middy::notes::C4`.
If your keyboard calls middle C C3, use a `NoteNamer` to read and display its names.

```rust
use middy::{Note, NoteNamer};

fn main() -> Result<(), middy::messages::ValueError> {
    let keyboard = NoteNamer::new(3, true, false)?;
    let note = keyboard.parse("Db3")?;
    assert_eq!(note.transpose(12), Some(keyboard.parse("Db4")?));
    assert_eq!(note, Note::new(61)?);
    assert_eq!(note.name(), "Db3");
    assert_eq!(note.to_string(), "C♯4");
    assert_eq!(keyboard.name(&note), "Db3");
    Ok(())
}
```

## Forward keyboard messages to a synth

Replace `Keyboard` and `Synth` with the names of your input and output.
Keep the synth's returning MIDI traffic out of the input to avoid feedback.
The program forwards for ten seconds, then closes both connections.
Followed ports can [reconnect during routing](input.md#when-a-device-goes-offline).

```rust,no_run
use middy::{routing::ForwardOptions, Input, Output};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut source = Input::new().with_port("Keyboard")?.open()?;
    let mut destination = Output::new().with_port("Synth")?.open()?;
    let report = source.forward_to(&mut destination, ForwardOptions {
        duration: Some(Duration::from_secs(10)),
        ..Default::default()
    })?;
    println!("Forwarded {}, replayed {}, dropped {}", report.confirmed, report.replayed, report.dropped);
    let input_cleanup = source.close();
    destination.close()?;
    input_cleanup?;
    Ok(())
}
```

## Play in beats

Each note in this sequence lasts one
beat. At 120 beats per minute the three notes take a second and a half.

```rust,no_run
use middy::{notes, Beats, TimedNote, Output};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut out = Output::new();
    for key in [notes::C4, notes::D4, notes::E4] {
        out.send(TimedNote::new(Beats::from(1), key)?)?;
    }
    out.close()?;
    Ok(())
}
```

Use `Beats::new(1, 2)?` for half a beat. Use `Duration` when the note
length should stay the same as the tempo changes.
Call `out.set_bpm(60)?` between sends to make each beat last one second.
After `out.clear_bpm()`, the output follows the global tempo again.
Use `middy::set_bpm(90)?` to change it and `middy::clear_bpm()` to restore
120 BPM. Read `out.bpm()` for the tempo of the next send and
`out.bpm_override()` for the optional tempo set on the output.

## MIDI 1 pitch bend

```rust
use middy::controls;

fn main() {
    assert_eq!(controls::normalize_pitch_bend(8191), Ok(1.0));
    assert_eq!(controls::pitch_bend_from_normalized(-1.0), Ok(-8192));
    assert_eq!(controls::pitch_bend_from_ratio(1, 2), Ok(4096));
}
```
