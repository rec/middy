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
md.Output().send(md.Reader('rec.middy'))
```

The capture contains the records and the final recording report, available as
`capture.records` and `capture.report`.

With several inputs, replace the port selection with a unique match.

```python
port, = (p for p in source.ports() if 'Keyboard' in p.name)
```

## Record a longer take

`record()` holds up to 65,536 records or 8 MiB in memory. For longer takes,
write directly to a new file. **Starting a file recording replaces any
existing contents.**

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

Keep the original if you see a failure or gaps. A file can close successfully
even when some of the performance is missing.

For other software that reads these recordings, see the
[archive layout](https://github.com/rec/middy/blob/main/crates/middy/tests/fixtures/archive-format.md).
