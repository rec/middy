# Route a keyboard

Play a few notes to find your keyboard's port name. Stop with Ctrl+C.

```python
import middy as md

with md.Input() as receiver:
    for message in receiver:
        print(message.port, message)
```

To listen to one channel, use `md.Input(channel=1)`. That excludes messages
without a channel, such as MIDI clock. Use `channel=(1, None)` to include them.

Ordinary iteration yields messages. Use `receiver.items()` to see stream
diagnostics too. Both forms raise on a terminal failure. In Rust, handle the
`Result` for each item. Breaking out of a loop leaves the input open until
you close it or leave its scope.

To count notes and pedal changes across ports, pass each item to a tracker.
A loss diagnostic tells the tracker when the counts become uncertain.

```python
import middy as md

tracker = md.notes.Tracker()
with md.Input() as receiver:
    for item in receiver.items():
        tracker.feed(item)
        print(tracker.snapshot().channels)
```

Use `receiver.items()` to see stream diagnostics alongside messages. Both forms
of iteration raise on terminal input failures.

## Split at middle C

Set your keyboard to send on channel 1. Set the synth to play bass on channel 2
and lead on channel 3. Replace `Keyboard` with part of your input port's name.

```python
import middy as md

with md.Output() as out, md.Input(port='Keyboard', channel=1) as receiver:
    for m in receiver:
        if hasattr(m, 'note'):
            if m.note < 60:
                # Below middle C goes to channel 2
                out.send(m.replace(channel=2))
            else:
                # At or above middle C goes to channel 3
                out.send(m.replace(channel=3))
        else:
            # Pitch bends, controllers, etc, go to both channels
            out.send(m.replace(channel=2))
            out.send(m.replace(channel=3))
```

Keep the synth's output out of the input selection to avoid a MIDI feedback loop.
