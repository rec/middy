# Python performance

For sending one message at a time, Mido and python-rtmidi were a little
faster than middy. The difference was about 12 microseconds per message.
For reading a large MIDI file, middy was about nine times as fast as Mido.

| Median time | middy | Mido | python-rtmidi |
|---|---:|---:|---:|
| Send one Control Change | 54 µs | 41 µs | 42 µs |
| Read a four-track MIDI file with 49,157 records | 14 ms | 129 ms | N/A |
| Import the library in a fresh Python process | 78 ms | 29 ms | 6 ms |

We sent 500 messages a second and measured the delay from each send call
to arrival at the receiving port. We used prepared message objects with
middy and Mido, and raw bytes with python-rtmidi. Mido used its RtMidi
backend. The python-rtmidi library doesn't read MIDI files.

## Routing while Python is busy

If you're [routing a keyboard to a synth](examples.md#live-routing-with-progress-reports),
use `md.routing.run()` when you can. For local MIDI 1 ports, middy can
filter and remap channels in Rust without waiting for Python to handle
each message.

We forwarded 500 mixed messages a second while another thread ran a tight
Python loop. With middy, the median delay from input to output dropped
from **6 ms** in a Python forwarding loop to **0.08 ms** with
`md.routing.run()`. In separate tests forwarding only Control Changes
at the same rate with a busy Python thread, the median delay was about
7 ms with Mido and 9 ms with python-rtmidi.

We ran these [benchmarks](../benchmark/README.md) on an Apple M1 Max
with CPython 3.13 and macOS 14.5. The live tests used virtual CoreMIDI
ports, so they exclude the time your instrument takes to make a sound.
