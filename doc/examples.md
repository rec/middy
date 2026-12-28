# Practical Python MIDI examples

A graded series of examples.

[Install for Python](../README.md#install-for-python) ·
[Test without MIDI equipment](testing.md)

## 1. Play middle C for half a second

```python
import middy as md

md.Output().send(md.NoteOnOff('500 ms', 'C4'))  # 0.5 also works
```

## 2. Play a tune in 120 bpm

Numeric durations and offsets always mean seconds, even when you set `bpm`.
Use `'1 beat'` or `'1/2 beat'` to follow the tempo.

```python
import middy as md

o = md.Output()
o.bpm = 120
o.send(
    md.NoteOnOff(duration='1 beat', note=md.notes.C4, velocity=90),  # 1 beat
    md.NoteOnOff('1/2 beat', md.notes.D4, 70),
    md.NoteOnOff('1/2 beat', md.notes.E4, 100),
    md.Rest('1 beat'),
    md.NoteOnOff('2 beats', md.notes.E4, 100),
)
```

## 3. Listen to all inputs

```python
import middy as md

for message in md.Input():
    print(message)
```

This is fancier than `mido`, because it handles devices going on- and off-line during
the sessions.

There's all sorts of filtering and things, look to the docs for details.

## 4. Transpose a keyboard up an octave

Replace `Keyboard` and `Synth` with the exact names of your input and output ports.
Keep the synth's returning MIDI traffic out of the selected input to avoid feedback.

```python
import middy as md

source = md.Input()
output = md.Output()
keyboard, = (p for p in source.ports() if p.name == 'Keyboard')
synth, = (p for p in output.ports() if p.name == 'Synth')
with source.connect(keyboard), output.connect(synth):
    for m in source:
        output.send(m.transpose('1 octave'))
```

Ordinary iteration skips stream diagnostics and raises terminal input failures.

To handle stream diagnostics yourself, use `md.Input.items()`:

```python
import sys

import middy as md

source = md.Input()
output = md.Output()
keyboard, = (p for p in source.ports() if p.name == 'Keyboard')
synth, = (p for p in output.ports() if p.name == 'Synth')
with source.connect(keyboard), output.connect(synth):
    for m in source.items():
        if isinstance(m, md.Message):
            output.send(m.transpose('1 octave'))
        else:
            print('ERROR', m, file=sys.stderr)
```

## 5. Split a keyboard into bass and lead

Select the keyboard and synth the same way. Set the keyboard to send on channel 1.

```python
import middy as md

source = md.Input(channel=1)
output = md.Output()
keyboard, = (p for p in source.ports() if p.name == 'Keyboard')
synth, = (p for p in output.ports() if p.name == 'Synth')
with source.connect(keyboard), output.connect(synth) as out:
    out.send(md.ProgramChange(34, channel=2))
    out.send(md.ProgramChange(81, channel=3))

    for m in source:
        if isinstance(m, (md.NoteOn, md.NoteOff, md.PolyPressure)):
            if m.note < 60:
                # Below middle C goes to channel 2
                out.send(m.replace(channel=2))
            else:
                # At or above middle C goes to channel 3
                out.send(m.replace(channel=3))
        elif isinstance(m, (
            md.PitchBend, md.ControlChange, md.ChannelPressure, md.ProgramChange
        )):
            # Pitch bends, controllers, etc, go to both channels
            out.send(m.replace(channel=2))
            out.send(m.replace(channel=3))
```

## 6. Record and replay a performance

Use one input so the performance has one clock. These examples expect one
available input. For several sources, select the desired port or supply
[clock mappings](archive-format.md#replay-several-clocks) to playback.

```python
import middy as md

source = md.Input()
port, = source.ports()
md.Output().send(source.connect(port).record(10))
```

To save the capture and replay it later:

```python
import middy as md

source = md.Input()
port, = source.ports()
md.write(source.connect(port).record('10 s'), 'rec.middy')

# later
md.Output().send(md.Reader('rec.middy'))
```

## 7. Transpose a MIDI file

```python
import middy as md

def up_an_octave(song):
    for m in song:
        # Some messages don't have a channel!
        if isinstance(m, md.smf.Event) and getattr(m, 'channel', 10) != 10:
            m = m.transpose(12)  # '1 octave' works too
        yield m


with md.Reader('song.mid') as song:
    md.write(up_an_octave(song), 'song-up.mid')
```

## 8. Back up and restore SysEx

A timed capture saves traffic without checking the instrument’s dump format.
For a verified backup, use the model-specific request below.
Connect only the instrument to back up, or select its input explicitly.

```python
import middy as md

source = md.Input()
port, = source.ports()
md.write(source.connect(port).record('30 s'), 'backup.syx')
```

Restoring can overwrite presets. Check that the file belongs to the intended
instrument and replace `VL70 Synth` with that instrument's exact output port name.

```python
import middy as md

SYSEX_WAIT = '100 ms'
# This depends entirely on your manufacturer and model, and can vary from
# a few milliseconds to a second and conceivably more.
# Check your manual!

output = md.Output()
target, = (p for p in output.ports() if p.name == 'VL70 Synth')
with md.Reader('backup.syx') as backup, output.connect(target):
    output.send(md.events.with_gap(backup, SYSEX_WAIT))
```

### Request or capture an opaque instrument dump

Select the input and output ports connected to the same VL70-m.

```python
import middy as md

receiver = md.Input()
output = md.Output()
source, = (p for p in receiver.ports() if 'VL70' in p.name)
target, = (p for p in output.ports() if 'VL70' in p.name)
with receiver.connect(source), output.connect(target):
    result = md.sysex.dump_sysex(receiver, output)
    if result.complete:
        md.write(result.messages, 'vl70.syx')
    else:
        print(result.status, result.reason)
```

## 9. Export a just-intonation tuning

Create `just-three.syx` with keys 69, 70 and 71 tuned to 440, 660 and 880 Hz.
The dump targets MTS device ID 0, tuning program 0;
unselected keys use NoChange. Send it with the restore example when the receiving
synth supports these features and is configured for that device ID.
Install `middy[ufor]` for this example.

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

After the instrument has loaded it, select the tuning with
`output.send(md.controls.tuning_program(channel=1))`.
Then use the beat-based tune example with notes 69, 70 and 71.
MTS program numbers are 0..127, unlike ordinary program changes.
Both calls default to tuning program 0; pass `program=...` to choose another.

Python's `md.tuning.bulk_dump()` accepts a `ufor.tuning.Tuning` and converts the selected
keys internally. Unselected keys and keys outside a finite source's coverage use
`NoChange`; invalid frequencies and evaluation errors raise errors. This is a
Python-only convenience: Rust's `tuning::bulk_dump()` accepts `NoteTuning` values.
To supply MIDI tuning entries directly, construct `md.tuning.BulkDump` with a complete `md.tuning.TuningTable`.
Use `output.send(md.events.with_gap(iter(messages), '100 ms'))` for explicit waits;
`md.tuning.note_changes()` produces
ordered messages of at most 127 keys each.

## 10. Bend one note of an MPE chord

Hold C and E for two beats, bending only E up two semitones after the first beat.
Use an MPE synth and reserve channels 1 through 3. Playback configures a lower
zone with a 48-semitone bend range and disables the zone after the last release.
The member channels retain the configured bend range.
If playback is interrupted, middy attempts to release the affected notes, center
the bends, and disable the zone. Devices that appear after setup wait until the
next send.

```python
import middy as md

md.Output(bpm=120).send(md.Chord(
    md.NoteOnOff(duration='2 beats', note=60, velocity=90),
    md.NoteOnOff(duration='2 beats', note=64, velocity=75).bend(at='1 beat', semitones=2),
))
```

Notes start together by default. Add `start='20 ms'` to delay a note relative
to the chord. The note's duration and bend offsets are relative to its own start.

## 11. Discover MIDI-CI devices

Connect a MIDI-CI device in both directions. This sends Discovery and Product
Instance ID inquiries, then prints the complete inventory report. The local
identity below is explicitly experimental, using manufacturer ID 0x7D; it does
not identify a commercial product. A fresh local MUID is generated for each scan.
Replace `Device MIDI Out` and `Device MIDI In` with the exact port names.

```python
from secrets import randbelow

import middy as md

identity = md.ci.Identity(
    manufacturer=b'\x7d\x00\x00', family=1, model=1, revision=b'\x00' * 4
)
receiver = md.Input()
output = md.Output()
source, = (p for p in receiver.ports() if p.name == 'Device MIDI Out')
target, = (p for p in output.ports() if p.name == 'Device MIDI In')
with receiver.connect(source), output.connect(target):
    browser = md.ci.Browser(
        local_muid=randbelow(md.ci.MAX_MUID + 1),
        identity=identity,
        route=md.ci.Route(input=receiver.stream, output='device'),
        discovery_timeout=3,
        endpoint_timeout=1,
        timeout=30,
    )
    print(md.ci.browse(browser, receiver, output))
```

The browser handles management replies but performs no Profiles, Property
Exchange or instrument configuration writes. An empty inventory does not prove
the device is offline. For native UMP, set both clients' encoding to
`md.Encoding.Ump` and set `group=1` on the route; backend support is required.

The browser borrows the connections and leaves them open. Known loss or terminal
failure stops the scan; it does not retry. The surrounding contexts close both
connections. See the [CI API](https://github.com/rec/middy/blob/main/middy/ci.pyi)
for report fields and options.

## Live routing with progress reports

Forward ten seconds from one keyboard to one synth, remapping channel messages
to channel 2. Replace `Keyboard` and `Synth` with the exact port names. Keep the
synth's returning MIDI traffic out of the selected input.

```python
import middy as md

source = md.Input()
destination = md.Output()
keyboard, = (p for p in source.ports() if p.name == 'Keyboard')
synth, = (p for p in destination.ports() if p.name == 'Synth')
with source.connect(keyboard), destination.connect(synth):
    router = md.routing.Router(routes=[md.routing.Route(
        name='keys', source=source.stream, destination='synth',
        encoding=md.Encoding.Midi1Bytes, remap_channel=2,
    )])
    print(md.routing.run(router, source, {'synth': destination}, duration=10))
```

The driver stops all routes on known loss, overload or send failure. After an
exception, `router.snapshot()` retains confirmed sends and any uncertain delivery.
It leaves connections open; the surrounding contexts close them using their normal
cleanup policy. Non-channel traffic requires `include_nonchannel=True` on the route.
`md.routing.Report.routes` maps route names to read-only RouteReport snapshots, each with
admitted, confirmed and capacity_rejections counts. A snapshot keeps its counts
when routing continues or fails.

## Monitor with typed observations

Inspect ten seconds of input without forwarding it. The callback receives typed
entries; this example prints each message, diagnostic or loss-counter total.

```python
import middy as md


def show(entry: md.inspection.MonitorEntry) -> None:
    print(entry.message or entry.diagnostic or entry.transport_drop_total)


source = md.Input()
with source.connect(source.ports()[0]):
    monitor = md.inspection.Monitor(stream=source.stream, clock=source.clock)
    print(md.inspection.run(monitor, source, duration=10, callback=show, metrics=True))
```

Entries also provide `observations` and `note_state`. Set `types=['NoteOn']`,
`channel=1`, or an explicit UMP `group` on the monitor to select displayed traffic.
Filtering still updates interpretation; diagnostics and loss notifications always
reach the callback. Known loss resets interpretation and monitoring continues.
Terminal input failures raise, with progress available from `monitor.snapshot()`.

The driver requires a fresh monitor and leaves the input open. Omit `callback`
for a summary alone. Callbacks must not reenter the same monitor. No payload
history is retained by the library; the CLI owns bounded previews and display
history. Metrics use host delivery times, independently of source timestamps.

## Select a program and bank

```python
import middy as md

print(md.gm.program(program=34))
print(md.gm.program(program=6, bank_lsb=4))
print(md.gm.percussion(note=36, program=17))

with md.Output() as out:
    out.send(md.gm.GmMode('gm2', device_id=1), md.Rest('100 ms'), md.ProgramChange(34))
```

```python
import middy as md

with md.Output() as out:
    out.send(md.ProgramChange(34))
    out.send(md.ProgramChange(34, bank_msb=0, bank_lsb=8))
```

## Change a tuning note

```python
import middy as md

pitch = md.tuning.NoteTuning(note=69, pitch=md.tuning.Pitch(semitone=69, fraction=0))
with md.Output() as out:
    out.send(md.tuning.NoteChange(device_id=1, program=2, changes=[pitch], bank=3))
```

## Send controller values

```python
import middy as md

with md.Output() as out:
    out.send(md.ControlChange(1, 90))
    out.send(md.ControlChange(1, 9000, resolution=14))
```

## Step an RPN or NRPN parameter

```python
import middy as md

with md.Output() as out:
    out.send(md.ParameterSet(0, 2 << 7))  # Pitch-bend range: 2 semitones.
    out.send(md.ParameterSet(1234, 10000, family=md.controls.ParameterFamily.Nrpn))
```

Increment registered parameter 7 once, then decrement non-registered parameter 7
once. Choose parameter numbers supported by your instrument.

```python
import middy as md

with md.Output() as out:
    out.send(md.ParameterStep(7))
    out.send(md.ParameterStep(
        7, md.controls.StepDirection.Decrement, family=md.controls.ParameterFamily.Nrpn
    ))
```

`direction` is `StepDirection.Increment` or `StepDirection.Decrement`; it is not a step count.
Family defaults to `ParameterFamily.Rpn`.
The output supplies the channel when it is unassigned. `md.controls.ParameterStepObservation`
is a separate observation returned when interpreting incoming controller messages.

## Send native MIDI 2 messages

```python
import middy as md

with md.Output(encoding=md.Encoding.Ump) as out:
    out.send(md.messages.ParameterController(
        group=1, channel=1, bank=1, index=2, value=2**31,
        family=md.messages.ControllerFamily.Assignable,
    ))
```

The same channel-message classes support MIDI 2 with `version=2`. Group defaults
to 1, and output resolves the channel. Values use their native MIDI 2 widths:

```python
import middy as md

with md.Output(encoding=md.Encoding.Ump) as out:
    out.send(md.NoteOn(60, 40_000, version=2), md.Rest('500 ms'), md.NoteOff(60, version=2))
```

This requires a native UMP endpoint. Encoding conversion is always explicit.

Omitted NoteOn velocity uses the scaled equivalent of MIDI 1 velocity 90.
An explicitly supplied velocity is a raw 16-bit value. The same version selection
applies to NoteOff, PolyPressure, ControlChange, ProgramChange, ChannelPressure
and PitchBend. Use `md.translation.to_midi1()` or `md.translation.to_midi2()` for conversion;
`replace(version=...)` cannot change the protocol.

UMP also carries MIDI 1 values. Set a group on an ordinary message to package
its existing native values, without scaling or upgrading it:

```python
import middy as md

legacy = md.NoteOn(60, 90, channel=2, group=3)
assert md.ump.encode(legacy) == (0x22913C5A,)
assert md.ump.decode((0x22913C5A,)) == legacy
wide = md.translation.to_midi2(legacy, group=3).messages[0]
assert isinstance(wide, md.NoteOn) and wide.version == 2
assert md.midi1.encode(legacy.replace(group=None)) == b'\x91\x3c\x5a'

with md.Output(encoding=md.Encoding.Ump, channel=3) as out:
    out.send(md.messages.PerNotePitchBend(group=3, channel=2, note=60, value=1234))
    out.send(md.ControlChange(7, 10000, resolution=14, group=3))
    out.send(md.SysEx(bytes(range(20)), group=3))
```

The output channel applies to every semantic channel message. A grouped MIDI 1
command expands to MIDI 1 UMPs, and complete SysEx packetizes as SysEx7. Each
logical value uses one bounded transport handoff. Incoming SysEx7/8 fragments
remain separate until explicitly assembled. MIDI 2-only musical classes live in
`messages`; utility, data, Flex and stream packet classes live in `ump`.

## Interpret controller gestures

Select one input, then move a high-resolution controller or send RPN/NRPN changes.
The interpreter combines the contributing MIDI 1 messages and reports what was
observed. It also accepts plain messages without source or timing metadata.
For example, CC 99=1 and CC 98=2 select NRPN 130. A later CC 98=3
selects NRPN 131 using the retained MSB. Each channel caches both Data Entry components
separately for each RPN/NRPN parameter, so returning to NRPN 130 permits a CC 38
update using its earlier observed CC 6. An unobserved coarse value still produces
MissingCoarse. Each family needs both selector halves initially. Stepping a
parameter invalidates only its cached components. RPN-null disables updates
until a later selector activates a family, preserving cached values. Reset/loss
clears the applicable cache; the sparse cache otherwise grows with observed parameters.

Inspect the cache without changing the selection or consuming an input:

```python
from middy import controls, messages

view = controls.ControlInterpreter()
for controller, value in ((99, 1), (98, 2), (38, 5)):
    view.feed(messages.ControlChange(controller, value, channel=1))
state = view.parameter_state(1, controls.ParameterFamily.Nrpn, 130)
assert state is not None and (state.coarse, state.fine) == (None, 5)
view.feed(messages.ControlChange(6, 10, channel=1))
state = view.parameter_state(1, controls.ParameterFamily.Nrpn, 130)
assert state is not None and (state.coarse, state.fine) == (10, None)
view.feed(messages.ControlChange(38, 6, channel=1))
state = view.parameter_state(1, controls.ParameterFamily.Nrpn, 130)
assert state is not None and (state.coarse, state.fine) == (10, 6)
```

Snapshots are frozen. Missing cached data returns `None`; missing components use
`None` independently. A new coarse input clears the previous fine component.

```python
import middy as md

interpreter = md.controls.ControlInterpreter()
source = md.Input()
with source.connect(source.ports()[0]):
    for item in source.items():
        for observation in interpreter.feed(item):
            print(observation)
```

Use `md.controls.VelocityInterpreter` instead to interpret MIDI 1 high-resolution velocity
prefixes. Both return a list of observations; `observation.value` holds the
interpreted result or diagnostic. Source and contributor timestamps are optional.
Known-loss diagnostics clear pending fragments and are retained in the result.
Clock changes report `StateReset`. Call `reset()` before switching sources,
including switching between anonymous and named messages. `reset()` returns nothing.
For MIDI 1 inside UMP, select an explicit `group`; native MIDI 2 interpretation
is not performed by these interpreters.

## Track MPE notes and expression

Track one input using a lower MPE zone. The tracker reports observations
with optional source/timing metadata; `snapshot()` returns current channel state.

```python
import middy as md

tracker = md.mpe.Tracker(zone=md.mpe.ZoneConfiguration(manager_channel=1, members=2))
source = md.Input()
with source.connect(source.ports()[0]):
    for item in source.items():
        for observation in tracker.feed(item):
            print(observation)
```

`configure(zone=...)` clears tracked notes, source binding and timing context.

## Assemble UMP and report an unfinished dump

This example receives only the beginning of a synthetic SysEx7 dump. `finish()`
reports truncation, including group and contributor indexes/timestamps when known.
It clears pending fragments and leaves the assembler reusable.

```python
import middy as md

assembler = md.ump.Assembler()
packets = md.ump.packetize_sysex7(md.SysEx(bytes(range(20)), group=2))
assembler.feed(packets[0])
print(assembler.finish())
```

## Decode tuning messages

Use `md.tuning.decode()` for one complete SysEx message. Use `md.tuning.Decoder` for
observation lists with source/timing metadata, including `feed_assembled()` for
an observation produced by the UMP assembler.

```python
import middy as md

with md.Reader('tuning.syx') as reader:
    message = next(reader)
    if isinstance(message, md.SysEx):
        print(md.tuning.decode(message))
        print(md.tuning.Decoder().feed(message))
```

Both report malformed tuning through the same decoding errors.

## Follow MIDI timecode

Timecode assembly uses an explicit monotonic host clock for its timeout; received
message timestamps remain provenance. Poll at intervals even when there is no
input, so the assembler can report loss of lock during silence.

```python
from time import monotonic_ns

import middy as md

assembler = md.timecode.Assembler(timeout='100 ms')
source = md.Input()
with source.connect(source.ports()[0]):
    while True:
        item = source.receive(timeout='20 ms')
        now = monotonic_ns()
        observations = assembler.poll(now_ns=now)
        if item is not None:
            observations.extend(assembler.feed(item, now_ns=now))
        for observation in observations:
            print(observation)
```

All four classes accept anonymous messages, retain metadata when present and
require `reset()` before changing source identity. Clock changes report
`StateReset`; known-loss diagnostics reset pending state and retain their details.
Use an explicit `group` for MIDI 1 interpretation inside UMP. Timecode reset
preserves the requirement that host time never moves backwards.

## Convert already-parsed file records into timed messages

Use a timeline when records come from your own parsing or editing workflow.
`md.smf.Timeline` accepts events in merged tick order, applying tempo changes exactly.
For ordinary playback from a file, `reader.timed()` performs both steps for you.

```python
import middy as md

with md.Reader('performance.mid') as reader:
    merged = reader.merged()
    timeline = md.smf.Timeline(merged.header, stream='performance')
    for event in merged:
        for message in timeline.feed(event):
            print(message)
    print(timeline.finish())
```

For playback directly from a file:

```python
import middy as md

with (
    md.Reader('performance.mid') as reader,
    md.Output() as output,
):
    timed = reader.timed(stream='performance')
    output.send(timed, origin=timed.origin)
```

For a UMP Clip file, use the corresponding entry converter:

```python
import middy as md

timeline = md.clip.Timeline(stream='performance')
with md.clip.Reader('performance.clip') as reader:
    for entry in reader:
        for message in timeline.feed(entry):
            print(message)
print(timeline.finish())
```

For playback directly from a Clip file:

```python
import middy as md

with (
    md.Reader('performance.clip') as reader,
    md.Output(encoding=md.Encoding.Ump) as output,
):
    timed = reader.timed(stream='performance')
    output.send(timed, origin=timed.origin)
```

Both timeline classes expose `clock` and `origin`. Clip returns `None` until the
corresponding clock/origin is established. `finish()` reports unfinished message fragments.
Select `sequence` explicitly for a format-2 SMF; Clip can include configuration
messages with `include_configuration=True`.

## Inspect packet framing and validate MIDI-file metadata

```python
import middy as md

print(md.ump.word_count(0x40903C00))  # Two 32-bit words in this UMP packet.
md.smf.validate_meta(81, b'\x07\xa1\x20')  # Valid tempo: 500,000 microseconds/beat.
```

`md.ump.word_count()` checks the input is an unsigned 32-bit integer and reports framing
length, including reserved message types. It does not validate a packet's contents.
`md.smf.validate_meta()` returns `None` on success and raises a file-validation error on
failure. Supply `offset=...` to identify a byte position in that error. The SMF
reader and writer already perform this validation during normal file operations.

## Map two clocks

```python
import middy as md

source = md.Clock(identity='source', origin='host')
target = md.Clock(identity='target', origin='host')
mapping = md.events.ClockMapping(
    source=source,
    target=target,
    rate='1001 / 1000',
    offset='250 ms',
    uncertainty='1 us',
)
print(mapping)
```

## Create a virtual MIDI port

On a backend with virtual-port support, create a software source and receive
its messages through the ordinary input API.

```python
import middy as md

with md.Output().create_virtual('middy-example') as out:
    with md.Input(port='middy-example') as source:
        out.send(md.NoteOn(60))
        print(source.receive(timeout=1))
        out.send(md.NoteOff(60))
```

`md.Input().create_virtual(name)` creates a software destination that other
applications can send to. Both operations return the connected Input or Output.
Closing is terminal. Rust offers the corresponding `create_virtual()` methods
on `midi::Input` and `midi::Output`.

## Receive raw packets

Print ten received packets with their boundaries, sequence numbers and clocks.
Use `items()` to handle diagnostics explicitly.

```python
from itertools import islice

import middy as md

with md.Input(raw=True) as source:
    for packet in islice(source, 10):
        print(packet)
```

Rust selects the same mode with `Input::new().raw()?`, which produces a typed
`Input<ReceivedPacket>`. Channel filtering and decoded recording require decoded input.

## Receive through a callback

Create a software destination and wait up to ten seconds for its first delivery.

```python
from queue import Queue

import middy as md

received = Queue()
with md.Input().create_virtual('middy-callback', callback=received.put):
    print(received.get(timeout=10))
```

Rust configures its callback through `with_callback(...)` before `connect()` or
`create_virtual()`. Its callback receives data or a stream diagnostic. Check the
input's `failure` for terminal errors. Both APIs serialize callback delivery and require
callbacks to return promptly. Perform blocking MIDI operations on the controlling
thread. Receive and iteration are unavailable while callbacks own delivery.

## Inspect diagnostics after close

Opened inputs retain their stream, clock, dropped-packet count and terminal
failure after close. This works even when close raises a cleanup error.

```python
import middy as md

with md.Input().create_virtual('middy-diagnostics') as source:
    print(source.clock)
print(source.closed)
print(source.dropped_packets)
print(source.clock)
print(source.failure)
```

Reading closed, dropped_packets or failure never opens an input. An unopened
input has zero drops and no failure, including after close. Stream and clock
remain available once established. Closing an unopened input leaves those two
properties unavailable. Output also exposes closed, and both kinds of object
become terminally closed even when cleanup fails. Rust provides the corresponding
`closed()`, `stream()`, `clock()`, `dropped_packets()` and `failure()` methods.

## Recognize GM messages in a saved dump

Inspect a saved SysEx dump without opening a MIDI port. The same decoder handles
GM mode changes, controller destinations, key controls and global parameters:

```python
import middy as md

with md.Reader('backup.syx') as dump:
    for message in dump:
        if isinstance(message, md.SysEx):
            if (decoded := md.gm.decode(message)) is not None:
                print(decoded)
```

Unknown messages return None; malformed supported messages raise ValueError.
The default max_entries is 1024; pass a different positive limit when needed.
Rust returns the corresponding GmMessage enum from the same decoding operation.

## Read exact recorded times

`md.Timestamp.seconds` is an exact `md.events.Rational` value in seconds, independent of the
clock's original tick units. This prints the times attached to a saved performance:

```python
import middy as md

with md.Reader('rec.middy') as capture:
    for message in capture:
        if isinstance(message, md.Message) and message.timestamp is not None:
            print(message.timestamp.seconds)
```

Python file functions accept paths or binary readers. Rust keeps separate path
and Read-based entry points, such as inspect_file and inspect. Rust options
structs correspond to Python keyword arguments; they do not require extra Python
objects. Rust `send_with` options and Python's send keywords apply to the
current call. Both create their playback clock automatically.
send() leaves a retained output open for subsequent playback or sending; context
exit, close() or destruction performs its usual cleanup. `PlaybackError` keeps
the underlying typed failure in `__cause__` and confirmed progress in `report`.


## Record while processing input

This starts background recording, receives one message or waits up to ten seconds,
then finalizes the file. Recording also works with callbacks and does not depend
on calls to receive.

```python
import middy as md

with md.Input() as source:
    source.start_recording('rec.middy')
    print(source.receive(timeout=10))
    print(source.stop_recording())
```

The recorder has its own bounded admission budget. A receive-queue overflow does
not by itself discard data admitted to the recorder. Inspect the final report:
loss, unfinished messages, callback failure or writer failure can make it incomplete.
Starting creates a new file, or truncates an existing file with `overwrite=True`.
Raw inputs cannot attach a decoded archive recorder.

Memory capture defaults to 128 records including declarations and 8 MiB total.
Raise both limits for longer takes. For file recording they bound queued work.

```python
import middy as md

with md.Input() as source:
    recorder = source.start_recording(record_limit=4096, byte_limit=16 * 1024 * 1024)
    print(source.receive(timeout=10))
    report = source.stop_recording()
    if not report.complete:
        print(report.failure)
    records = recorder.records
```

Memory capture retains diagnostics and continues after them, marking the final
report incomplete. `Input.record(duration)` uses the same attached memory
recorder with 65,536 records and 8 MiB. It closes the input and returns a
`Recording` with a report and the accepted prefix. Iterating an incomplete
recording raises after the retained records. A terminal discontinuity is
retained only if it fits within the recording limits. Check `report.failure`
even when the last record looks ordinary.

If `stop_recording()` times out, it stops admitting records but retains the recorder.
Call `stop_recording()` again to obtain the final report, even after closing the input.
A new recording cannot start until finalization succeeds. recording_report keeps
the last finalized report after close.

## Cancel a receive without closing the input

A cancellation token can be shared with another thread to interrupt a wait:

```python
import middy as md

cancel = md.Cancellation()
with md.Input() as source:
    print(source.receive(timeout=10, cancel=cancel))
```

Calling cancel.cancel() makes receive raise InterruptedError without consuming a
queued message or closing the input. Omit cancel on the next call to receive again.
None means timeout; after accepted input drains, normal closure raises StateError
and terminal failure raises the retained error. Iteration ends quietly on normal
closure. Both ordinary iteration and `items()` raise on terminal input failure.

last_packet_time is local host monotonic seconds at the latest observed raw
packet, before channel filtering. It is None until a packet arrives, updates
independently of consuming messages and remains readable after close. Rust exposes
the same observation as Option<Instant>. Neither is a MIDI timestamp.

A user callback exception stops further delivery and starts safe cleanup. failure
retains that exact exception, while sys.unraisablehook reports it to stderr.
An attached recording is marked incomplete. Do blocking MIDI work on the
controlling thread; receive and iteration remain unavailable in callback mode.


## One send operation

Use send for individual messages, notes, sequences and recordings. Output objects
are not callable. Every successful call returns a PlaybackReport; simple examples
can ignore it.

```python
import middy as md

with md.Output() as out:
    print(out.send(md.NoteOnOff('500 ms', 60), md.Reader('rec.middy'), md.NoteOnOff('500 ms', 67)))
```

Each argument follows the previous argument. A direct message sends immediately,
including one carrying receive metadata. Notes, rests and delays supply sequence
timing. An iterable of timestamped messages uses relative recorded timing,
starting when that argument is reached. An untimed iterable uses note/rest/delay
timing. Mixing timed and untimed values inside one iterable raises an error;
no missing timing is inferred. For a streamed source, a later error can follow
an already-sent prefix. The error's report retains that confirmed progress.
Execution failures raise `PlaybackError` with the report attached. The original
exception, such as `SendError` or `CompoundSendError`, is in `__cause__`.

send accepts playback options: origin, mappings, cancel,
allow_rounding and metrics. A cancelled call returns a report with cancelled=True
and leaves the output open. Empty input opens no ports. Cancellation can leave a
note active until explicit release or normal output cleanup.


## Run MIDI in a subprocess

The default runs MIDI in your Python process. To put the native MIDI connection
in a child process, use:

```python
import middy as md

md.Output(subprocess=True).send(md.NoteOnOff('500 ms', 60))
```

The default child is a Python interpreter bootstrapping the shared Rust worker.
With `middy-worker` installed on PATH, launch the Rust executable directly:

```python
import middy as md

md.Output(subprocess=True, subprocess_worker='rust').send(md.NoteOnOff('500 ms', 60))
```

`subprocess_executable` can select a particular interpreter or Rust executable.
Both launchers use the same Rust IPC, deadlines and bounded input forwarding.
Native operations default to a five-second deadline, configured by `timeout`;
this is separate from an input's receive timeout. Child failure invalidates that
client, without retries or automatic reconnection. A subprocess cannot isolate
an instrument's state from other applications, or cancel a running parent callback.

## Inspect connection settings

Python `Input`, `Output` and `discovery.Poller` use Pydantic configuration
models. Construction still opens no MIDI ports. Inspect settings directly:

```python
import middy as md

output = md.Output(channel=2, bpm=120)
print(output.model_dump())
output.close()
```

Invalid settings raise `pydantic.ValidationError`, a `ValueError`. Configuration
fields are read-only except for `Output.bpm`. Each `send()` uses the tempo
it started with. Set `bpm` to `None` to clear it.
Native handles and mutable runtime state are private.
Copying and pickling a resource is rejected. Create a fresh connection from its
settings when needed; message iteration and normal context cleanup are unchanged.

## Inspect one input universe

```python
from middy import controls, messages, state

options = state.RetentionOptions(
    default=state.Retention.Full,
    categories={state.Category.Notes: state.Retention.Minimum},
)
cache = state.Tracker(options=options)
for controller, value in [(99, 1), (98, 2), (6, 10), (38, 5)]:
    cache.feed(messages.ControlChange(controller, value, channel=1))

parameter = cache.parameter_state(
    state.Scope(), 1, controls.ParameterFamily.Nrpn, 130
)
assert parameter is not None and parameter.components is not None
assert (parameter.components.coarse, parameter.components.fine) == (10, 5)
snapshot = cache.snapshot()
cache.reset()
assert len(snapshot.parameters) == 1
```

Each instance binds to its first event's source identity, including an anonymous
source. Reset before feeding another source. Pass received primitives to
`feed`, including `StreamDiagnostic` loss events. Snapshots hold independent
copies. A category in minimum mode can still expose mandatory decoder state.
