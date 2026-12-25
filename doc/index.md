# middy

Send, receive and record MIDI in Python or Rust on macOS, Linux and Windows.
Connect a hardware or software synthesizer to hear the notes. You can also
[try the examples with an in-memory output](testing.md).

[Install Middy](../README.md) or [update an existing project](migration.md).

## Choose a task

- [Play notes in Python](examples.md)
- [Play notes in Rust](rust-examples.md)
- [Route a keyboard by channel and pitch](input.md)
- [Record and replay a performance](archive-format.md)
- [Play and transpose a MIDI file](files.md)
- [Back up and restore an instrument](sysex-dumps.md)
- [Tune individual keys](tuning.md)
- [Test a MIDI application without devices](testing.md)

## Messages, packets and recordings

A **message** describes a MIDI operation such as Note On. A **packet** carries
encoded MIDI 1 bytes or Universal MIDI Packet (UMP) words. Most applications
work with messages. Choose raw input to inspect the packets themselves.

An **input item** is a message or a diagnostic, such as a report of lost
packets. Ordinary iteration skips diagnostics. Use `items()` when they matter.
A **stream** identifies the source. A **clock** tells you how to interpret
its timestamps. Two ports may use different clocks.

A **recording** contains the captured records and a report. Records can
include stream and clock declarations, messages and gaps. Check the recording
report before saving a take. The **playback report** tells you how many
events the output sent and whether playback was cancelled.

## Choose a port

To see which MIDI outputs Python can use, run

```python
import middy as md

output = md.Output()
try:
    for port in output.ports():
        print(port.name)
finally:
    output.close()
```

Use the same client and the same list of ports to connect. Refreshing the
list invalidates earlier port handles. A name pattern follows all matching
ports, including new arrivals. Use `connect(port)` for a single endpoint.

For exact signatures, see the [Python type stubs](../middy/) or generate
the Rust reference with `cargo doc -p middy --no-deps --open`.
