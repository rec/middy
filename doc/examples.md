# Play notes in Python

Install middy with Python 3.13 or later.

```sh
python -m pip install --only-binary=:all: middy
```

Play middle C for half a second on the first output. The note ends automatically.

```python
import middy as md

md.Output().send(md.Note('500 ms', 60))  # 0.5 also works
```

`md.notes.number("C4")` returns 60. If your keyboard calls middle C C3,
use `md.notes.number("C3", middle_c=3)` and `md.notes.name(60, middle_c=3)`.

To choose a synth, use `md.Output(port='Synth')`. Every output with
`Synth` in its name receives the notes. Use `out.open()` to connect before
sending or `out.connect(port)` to select one endpoint from `out.ports()`.

## Play in beats

With a tempo, numbers count beats. A duration like `'500 ms'` still measures time.

```python
import middy as md

md.Output(bpm=120).send(
    md.Note(1, 60),  # 1 beat
    md.Note(0.5, 62),
    md.Note(0.5, 64),
    md.Rest('1 beat'),
    md.Note(2, 64),
)
```

## Set the pitch bend range

On synths that support registered parameter 0, set how far the wheel bends a note.

```python
import middy as md

with md.Output() as out:
    out.send(md.ParameterSet(0, 2 << 7))  # Pitch-bend range: 2 semitones.
```

## MIDI 1 pitch bend

Signed wheel values run from -8192 to 8191. Both reach full scale.
Half steps round toward the higher wheel value.

```python
from middy import controls

assert controls.normalize_pitch_bend(value=8191) == 1.0
assert controls.pitch_bend_from_normalized(value=-1.0) == -8192
assert controls.pitch_bend_from_ratio(numerator=1, denominator=2) == 4096
```
