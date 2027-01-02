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

The Rust example follows all inputs and listens on channel 1. Remove
`.with_channel(1)?` to see messages on every channel, or use
`.with_channels([Some(1), None])?` to also receive messages without a channel.

```rust,no_run
use middy::{Input, Message};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut receiver = Input::new().with_channel(1)?.open()?;
    for message in &mut receiver {
        let message = message?;
        println!("{:?} {message:?}", message.port());
    }
    receiver.close()?;
    Ok(())
}
```

## Change messages while forwarding

Play a note and its fifth together. If the fifth is above the MIDI
range, only the original note plays. Other messages pass through once.

```python
import middy as md

def harmony(message):
    if isinstance(message, md.NoteOn):
        return message, message.transpose(7)
    return message

with md.Input(port="Keyboard") as keys, md.Output(port="Synth") as synth:
    report = keys.forward_to(synth, transform=harmony, duration=30)
```

```rust,no_run
use middy::{events::Payload, messages::AnyMessage, routing::ForwardOptions, Input, Message, Output};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut keys = Input::new().with_port("Keyboard")?;
    let mut synth = Output::new().with_port("Synth")?;
    let options = ForwardOptions {
        duration: Some(Duration::from_secs(30)),
        ..Default::default()
    };
    let report = keys.forward_to_with(&mut synth, options, |message| {
        let mut notes = vec![message];
        if matches!(notes[0], Payload::Message(AnyMessage::NoteOn(_))) {
            notes.extend(notes[0].clone().transpose(7));
        }
        Ok(notes)
    })?;
    println!("{} deliveries", report.confirmed);
    Ok(())
}
```

Middy selects the input channel and group first. It calls your transform
on the thread running the forwarding loop, then applies `to_channel`,
`to_group` and finally any channel set on the output. Return decoded
messages in the same encoding. To drop a message, return `None` in Python
or `Ok(None)` in Rust. Middy checks the whole result before sending it.
The limit is 128 items per input, including skipped items in Python.

By default, Middy remembers which pitches each key press produced.
Changing the interval while holding a key won't change which notes
its release stops. Matched releases skip the transform, even when the
press produced no notes. Repeated presses pair oldest first. Unmatched
releases go through the transform. Set `pair_notes=False` in Python or
`pair_notes: false` in Rust to handle every release yourself, for example
when a key turns a controller on and off.

Replays and disconnect cleanup use the transformed messages without
calling your code again. If the transform fails, Middy tries to release
this run's confirmed notes and pedals. The resulting `RoutingError`
includes the cause and partial report. `received` counts input messages,
`filtered` counts those producing no output and `confirmed` counts
successful deliveries.

When a buffered attack expires, Middy also discards its paired release.
If a synth has already released a note on reconnect, a later paired
release skips that synth. A queued delivery that has no remaining
destination counts as dropped.

## Forwarding on macOS

For low latency with MIDI 1, use `connect(port)` on both ends before calling
`forward_to`. In Python and Rust, middy can then forward short messages such
as MIDI clock directly from the CoreMIDI input callback. A SysEx message or
a busy output switches the rest of that run to ordinary routing.

Using a transform, following ports, recording from the input or running
the connection in a subprocess uses ordinary routing. To compare the two paths on macOS, set
`MIDDY_DISABLE_INLINE_FORWARD=1` before starting your program.

## When a device goes offline

To follow a keyboard or synth across disconnects, specify its name with
`port="Synth"` in Python or `.with_port("Synth")?` in Rust. Names match
in full, including case. Two ports named `Synth` make that name ambiguous.
Use `connect(port)` to choose one from a scan.

Only `*` is a wildcard. It matches zero or more characters, so `Synth*`
selects both `Synth` and `Synth 2`. A pattern follows every match, including
ports that appear later. Outputs send to all of them. The default input
follows all ports. The default output takes the first available port and
remembers its ID and exact name. If that ID disappears, a single port
with the same name can take its place. A different synth moving to the
top of the list won't get your notes. Connections made with `connect(port)`
and virtual ports stay fixed.

### In your own loop

When you call `output.send(message)` with one complete channel message,
middy can keep it for up to 500 ms while the synth is offline. It sends
waiting messages in order when the synth returns, even if your loop is
waiting for the next key. The buffer holds the latest 128 messages.
Before replay, middy releases notes and sustain and sostenuto pedals
known to be held on the returning synth. Those releases outlast the
buffer. Closing the output discards queued messages.

Check `report.sent_events` for confirmed sends, `report.buffered_events`
for messages queued by that call, `report.dropped_events` for immediate
loss and `report.uncertain_events` for unknown or partial delivery.
Read `output.recovery` in Python or `output.recovery()` in Rust for
cumulative counts, including later replays and losses.

Set `reconnect_window=0` on Output to discard missed messages immediately.
Use `recover=False` to get an error instead. The Rust equivalents are
`.with_reconnect_window(Duration::ZERO)?` and `.with_recover(false)?`.
Timed notes, chords, sequences, compound sends, SysEx and system messages
always report send failures. Check partial progress before resending.

### In forwarding and routing

If the synth disappears while forwarding, middy keeps up to 500 ms of
unsent channel messages and sends them in order when a match returns.
To avoid a burst of late notes, set `reconnect_window=0` on `forward_to`
or `routing.Router`.
In Rust use `ForwardOptions { reconnect_window: Some(Duration::ZERO), ..Default::default() }`
or `Router::with_reconnect_window(Duration::ZERO)`. Other routes keep running.

Each destination has one buffer, even if its name matches several devices.
Use separate destinations if each synth needs its own buffer. Check
`report.dropped` for discarded deliveries and `report.replayed` for those
sent after reconnecting. Replays are included in `report.confirmed`.
System messages and uncertain sends are never replayed.

After startup, middy replaces crashed or unresponsive subprocess workers
for followed ports. Retries start at 100 ms and back off to two seconds.
The replay window limits message age when retrying. It does not shorten
the worker timeout or guarantee that a device will return in time.

During `Input.forward_to` and `routing.run` (Rust `routing::run`), a followed
input can disconnect and return while forwarding continues. When a source
disconnects, middy releases notes it was still holding based on deliveries
confirmed during that run, including replays. Releases use the actual
outgoing channel after remapping and any output channel override. If
another source still holds the same pitch on that output address, the
release is deferred until the last holder releases it. Sustain and
sostenuto pedals are released only if the disconnected source held them
exclusively.

If a recovery message is known to be unsent, it can use the configured
replay window. A recovery send with an unknown outcome is never retried.
Check `report.recovery_sent`, `report.recovery_dropped` and
`report.recovery_uncertain` for the outcomes of synthesized releases.
Each release is counted once, independently of the ordinary delivery
counters. For fixed inputs, manual routing, or after cancellation, use
`output.silence()` if you need to stop all sound.

## Choose how to read input

| Operation | What you receive | When to use it |
|---|---|---|
| Ordinary iteration | Messages | Listen or forward messages |
| `batches()` | Nonempty groups of messages | Process several ready messages together |
| `items()` | Messages and stream diagnostics | Track state that must reset after input loss |
| `receive()` | One message or diagnostic, or no item on timeout | Check for silence or cancellation |

Each operation reports terminal failures. Python raises an exception and Rust returns
`Err`. If opening the input this way fails, create a new input to try again.
To keep ownership in Rust, iterate over `&mut receiver`. Breaking out of a
borrowed loop leaves the input open. Call `close()` when done, use a `with`
block in Python or let the Rust input drop.

A timeout returns `None` from Python's `receive(timeout=...)` and `Ok(None)`
from Rust's `receive(Some(duration), None)`. For push delivery, pass a callback
when opening the input in Python or configure Rust with `with_callback(...)`
before opening. Receive and iteration are unavailable in callback mode.

Use `Input(raw=True)` in Python or `Input::new().raw()?` in Rust to read
received packets. Ordinary iteration and batching yield packets. Use `items()`,
`receive()` or a callback to see packet loss diagnostics as well.

`batches()` waits for the first message, then takes more from the queue up
to the requested limit. The limit defaults to 128 in Python and is an
explicit argument in Rust. Each batch preserves receive order.

```python
import middy as md

with md.Input(port="Keyboard") as receiver:
    for batch in receiver.batches():
        print(batch)
```

```rust,no_run
use middy::Input;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut receiver = Input::new().with_port("Keyboard")?;
    for batch in receiver.batches(128)? {
        println!("{:?}", batch?);
    }
    receiver.close()?;
    Ok(())
}
```

Input has separate packet and event queues. By default each can hold 128 items
and 8 MiB of MIDI payload. Diagnostics count as items and carry no MIDI payload.
Packet overflow drops incoming packets and reports their loss. The receiver
can continue. The event queue fills only with selected messages, raw packets
or diagnostics. Event overflow preserves the queued items and then reports a
terminal receive error. An attached recorder has its own admission limits.
Callback delivery uses packet admission. A recording accepts selected items
independently of the queue used by `receive()` and iteration.

Set `packet_limit`, `event_limit`, and `receive_byte_limit` on Python `Input`.
In Rust use `with_receive_limits(packet_limit, event_limit, byte_limit, sysex_limit)`
before discovery or opening. The SysEx limit bounds one assembled message.

Single-port `receive()` reports known packet loss even while the port is
silent. Single-port Python callbacks report loss before the next packet or
when the connection closes. Poll `dropped_packets` to check for loss while
that callback input is silent. Cancellation leaves queued items available to
the next receive call.

An inspection monitor tracks one stream and one clock. With one input port,
use `with md.Input() as source:` as in the [monitor example](examples.md#monitor-with-typed-observations).
Before reading any messages, `inspection.run` checks that exactly one port
matches, including silent ports. With several inputs, use `connect(port)`
to choose one.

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

For one channel, use `tracker.channel_states(item.stream, channel=1)` when
handling a message with a stream identity. This returns each MIDI version
observed on that channel. Supply `group` for UMP.

Use `feed(item=...)` in Python to pass a message or diagnostic to an observer.
In Rust, pass a reference to the payload, diagnostic or input item to each
observer that needs it.

```rust,no_run
use middy::{Input, notes::Tracker};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut receiver = Input::new().open()?;
    let mut tracker = Tracker::default();
    for item in receiver.items() {
        let item = item?;
        tracker.feed(&item)?;
        println!("{:?}", tracker.snapshot().channels);
    }
    receiver.close()?;
    Ok(())
}
```

## Split at middle C

Set your keyboard to send on channel 1. Set the synth to play bass on channel 2
and lead on channel 3. Keep the synth's returning MIDI traffic
out of the input to avoid feedback.

```python
import middy as md

with md.Output() as out, md.Input(channel=1) as receiver:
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
