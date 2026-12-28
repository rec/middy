# Record and replay a performance

Use a `.middy` file to keep the original timing. This example expects exactly
one input and records ten seconds. Choose a new filename for each take.

```python
import middy as md

source = md.Input()
port, = source.ports()
capture = source.connect(port).record('10 s')
md.write(capture, 'rec.middy')

# later
output = md.Output()
port, = output.ports()
with md.Reader('rec.middy') as recording, output.connect(port):
    output.send(recording)
```

In Rust, `record` takes ownership of the input and closes it when capture
ends. Both examples expect one output for replay.

```rust,no_run
use middy::{Input, Output, Reader, write};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut source = Input::new();
    let ports = source.ports()?;
    let [port] = ports.as_slice() else {
        return Err("expected one MIDI input".into());
    };
    let capture = source.connect(port)?.record(Duration::from_secs(10))?;
    write(capture, "rec.middy", false)?;

    let mut output = Output::new();
    let ports = output.ports()?;
    let [port] = ports.as_slice() else {
        return Err("expected one MIDI output".into());
    };
    let mut output = output.connect(port)?;
    output.send(Reader::open("rec.middy")?)?;
    output.close()?;
    Ok(())
}
```

The capture contains the records and the final recording report, available as
`capture.records` and `capture.report`. If capture stops early or detects a gap,
iteration yields the retained records and then reports an error. This prevents
`write(capture, ...)` from publishing an incomplete take as complete. To save
the retained prefix, write `capture.records` to an archive writer and finish it
with `complete=False` and the reason from `capture.report.failure`. If the
reason is too long for the archive trailer, supply a shorter description
and keep the full report separately. In Rust,
finish with `Writer::finish_with_status(false, reason)`.

When recording directly to a file, Middy shortens the reason automatically
and keeps the full text in the report. The trailer needs 15 bytes before
the first character, so a smaller payload limit prevents recording from
starting.

With several inputs, replace the port selection with a unique match.

```python
port, = (p for p in source.ports() if 'Keyboard' in p.name)
```

## Record a longer take

`record()` holds up to 65,536 records or 8 MiB in memory. For longer takes,
write directly to a new file. Starting a recording with `overwrite=True`
replaces any existing contents immediately.

```python
import middy as md

source = md.Input()
port, = source.ports()
with source.connect(port):
    source.start_recording('concert.middy')
    input('Press Enter to stop')
    report = source.stop_recording()
    if not report.complete or report.gap_records:
        print(report.failure, report.gap_records)
```

```rust,no_run
use middy::{Input, RecordingOptions};
use std::{io, path::Path, time::Duration};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut source = Input::new();
    let ports = source.ports()?;
    let [port] = ports.as_slice() else {
        return Err("expected one MIDI input".into());
    };
    let mut source = source.connect(port)?;
    source.start_recording(
        Some(Path::new("concert.middy")),
        &RecordingOptions::default(),
    )?;
    println!("Press Enter to stop");
    io::stdin().read_line(&mut String::new())?;
    let report = source.stop_recording(Duration::from_secs(5))?;
    if !report.complete || report.gap_records != 0 {
        println!("{:?} {}", report.failure, report.gap_records);
    }
    source.close()?;
    Ok(())
}
```

Stopping includes input callbacks already admitted when the stop began.
A zero timeout checks for completion immediately. If the operation times out,
call `stop_recording` again to get the report for the same recording.

Use `best_effort`, `descriptor_limit`, and `overwrite` only for file recording.
Memory recordings reject nondefault values for these options. They retain
gaps and mark the take incomplete.

Check `report.failure` even if the last record looks ordinary. When a memory
recorder reaches a limit, there may be no room for a final discontinuity.
The report counts the records actually retained in memory or written to
disk. A file can contain extra records describing the ports that supplied
the messages.

With the default file recording policy, the recorder ends the take as
incomplete on the first receive gap. Set `best_effort=True` in Python or
`RecordingOptions { best_effort: true, ..Default::default() }` in Rust to
record gaps and continue. Check `gap_records` even when `complete` is true.

Keep the original if you see a failure or gaps. A file can close successfully
even when some of the performance is missing.

For other software that reads these recordings, see the
[archive layout](https://github.com/rec/middy/blob/main/crates/middy/tests/fixtures/archive-format.md).

## Recover a damaged recording

Keep the original file. If the archive header is intact, you can copy the
verified records up to the first read error. Mark the new file incomplete
so another reader can tell that the recording ended early.

```python
import middy as md

with md.archive.Reader('damaged.middy') as reader, md.Writer('salvage.middy') as writer:
    while True:
        try:
            record = next(reader)
        except StopIteration:
            break
        except OSError:
            if reader.failure is None:
                raise
            print(reader.failure)
            writer.finish(complete=False, reason='Source recording incomplete')
            break
        writer.write(record)
```

In Rust, match each result from the archive reader. Write each `Ok(record)`.
On the first `Err(error)`, log the error and call
`writer.finish_with_status(false, "Source recording incomplete")?` on the
file writer. If the reader reaches a clean end, call `writer.finish()?`.

Reading the recovered file yields the saved records, then reports the
incomplete capture. A write error still interrupts the copy.

## Replay several clocks

Choose a playback origin on one clock. For every other clock, supply a
[clock mapping](examples.md#map-two-clocks) from that clock to the origin's
clock. Use the measured rate and offset between the two clocks. A shared
tick rate alone doesn't establish when the clocks started.

In Python, pass `origin` and `mappings` to `output.send`. In Rust, set the
same fields on `PlaybackOptions` and call `send_with`. Playback uses the
recorded order, so the mapped times must never go backwards.
