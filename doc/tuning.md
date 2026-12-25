# Tune individual keys

Use a synth that accepts MIDI Tuning Standard bulk dumps and supports
leaving keys unchanged. Set its device ID to 0.

Install the uFor extra with `python -m pip install "middy[ufor]"` to run the
example. For the `middy ufor-export` command, install both extras with
`python -m pip install "middy[cli,ufor]"`. Middy's MIDI Tuning Standard types
and SysEx operations also work with the base installation.

This example creates a file that tunes keys 69, 70 and 71 to 440, 660 and 880 Hz.
The ratios are relative to key 69. All other keys keep their pitches.

```python
import middy as md

from ufor.tuning import RatioTable, Tuning

source = Tuning(source=RatioTable(ratios=['1', '3/2', '2']), root_note=69)
dump = md.tuning.bulk_dump(
    source,
    notes=[69, 70, 71],
    device_id=0,
    name='Just three',
)
with md.Writer('just-three.syx') as writer:
    writer.write(dump)
```

## Load and select the tuning

Replace `Synth` with part of the intended output port's name. The search
must match exactly one port. Loading the file can replace tuning slot 0.
Select that slot on channel 1 after the synth finishes loading.

```python
import middy as md

output = md.Output()
synth, = (p for p in output.ports() if 'Synth' in p.name)
with md.Reader('just-three.syx') as dump, output.connect(synth):
    output.send(dump)
    input('Press Enter when the tuning has loaded')
    output.send(md.controls.tuning_program(channel=1))
```

To use another slot, pass the same `program` number to both `bulk_dump`
and `tuning_program`. This leaves the instrument's sound selection alone.
