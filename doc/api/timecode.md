# timecode

Decode MIDI Time Code positions from full-frame messages or a sequence
of quarter frames.

- `FrameRate` SMPTE frame numbering convention, including drop-frame timecode.
- `FullFrame` Universal SysEx message carrying a complete timecode position.
- `decode` Recognize a full-frame timecode message in a SysEx payload.
- `Position` Hours, minutes, seconds and frame number at a specified frame rate.

```python
import middy as md

last = md.timecode.Position(
    rate=md.timecode.FrameRate.Fps24, hours=0, minutes=0, seconds=0, frames=23
)
assert last.advance(frames=1).seconds == 1
```

- `AssemblyDiagnostic` Reason that quarter-frame assembly was disrupted.
- `TimecodeObservation` Encoded position and the position corrected for assembly delay.
- `AssemblyResult` Result of processing timecode, including any diagnostic.
- `Assembler` Collect quarter-frame pieces in either direction and detect loss of lock.
- `Assembler.feed` Supply the next message or diagnostic in arrival order. Return any timecode observations, including changes in lock.
- `advance` Move by a frame count using the position's frame numbering convention.
- `rate` Frame rate and drop-frame convention.
- `hours` Hour of the timecode day.
- `minutes` Minute within the hour.
- `seconds` Second within the minute.
- `frames` Frame number within the second.
- `encoded` Position carried by the received message pieces.
- `compensated` Position adjusted for the time spent transmitting quarter frames.
- `direction` Direction of travel inferred from the quarter-frame order.
- `locked` Whether the assembler has synchronized with the timecode stream.
- `diagnostic` Assembly problem, if any.
- `observation` Reconstructed position, when available.
- `poll` Check for timecode timeout using the supplied time in nanoseconds.

## Rust API

- `Fps24` Number frames at 24 per second.
- `Fps25` Number frames at 25 per second.
- `DropFrame30` Use 30-frame drop-frame numbering.
- `Fps30` Use 30-frame numbering without dropping labels.
- `Discontinuity` A break in the input invalidated the current assembly.
- `Malformed` The received pieces do not encode a valid position.
- `Timeout` The next timecode message did not arrive in time.
- `Relocated` A new position interrupted the current progression.
- `Reset` Timecode tracking restarted.
- `Assembler.new` Set the timeout and optional group for quarter-frame assembly.
- `Position.new` Validate the time and frame number at the supplied rate.
- `FullFrame.new` Address a complete timecode position to a device.
