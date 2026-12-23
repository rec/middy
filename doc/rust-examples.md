# Play notes in Rust

With the `middy` crate in your project, play middle C for half a second on
the first MIDI output.

```rust
use middy::{Note, Output};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Output::new().send(Note::new(Duration::from_millis(500), 60)?)?;
    Ok(())
}
```

To choose a synth, replace `Output::new()` with
`Output::new().with_port("Synth")?`. Every matching output receives the notes.
Call `open()?` to connect to the configured destination before sending, or
`connect(&port)?` to open a single endpoint from `ports()?`.

`middy::notes::number("C4", None)?` returns 60. If your keyboard calls middle C
C3, use `middy::notes::number("C3", Some(3))?` and `middy::notes::name(60, Some(3))?`.

## Play in beats

Replace the send line in `main` with this sequence. Each note lasts one
beat. At 120 beats per minute the three notes take a second and a half.

```rust
use middy::Beats;

let mut out = Output::new().with_bpm(120)?;
for key in [60, 62, 64] {
    out.send(Note::new(Beats::from(1), key)?)?;
}
out.close()?;
```

Use `Beats::new(1, 2)?` for half a beat. Use `Duration` when the note
length should stay the same as the tempo changes.

## MIDI 1 pitch bend

```rust
use middy::controls;

assert_eq!(controls::normalize_pitch_bend(8191), Ok(1.0));
assert_eq!(controls::pitch_bend_from_normalized(-1.0), Ok(-8192));
assert_eq!(controls::pitch_bend_from_ratio(1, 2), Ok(4096));
```
