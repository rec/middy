# middy

Send, receive and record MIDI in Python or Rust on macOS, Linux and Windows.
Connect a hardware or software synthesizer to hear the notes.

- [Play notes in Python](examples.md)
- [Play notes in Rust](rust-examples.md)
- [Route a keyboard by channel and pitch](input.md)
- [Record and replay a performance](archive-format.md)
- [Play and transpose a MIDI file](files.md)
- [Back up and restore an instrument](sysex-dumps.md)
- [Tune individual keys](tuning.md)
- [Test a MIDI application without devices](testing.md)

To see which MIDI outputs Python can use, run

```python
import middy as md

for port in md.Output().ports():
    print(port.name)
```
