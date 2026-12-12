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
