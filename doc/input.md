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

Ordinary iteration yields messages. Use `receiver.items()` to see stream
diagnostics too. In Python, both forms raise on a terminal failure. In Rust,
handle the `Result` for each item and iterate over `&mut receiver` to keep
ownership of the input. Breaking out of a borrowed loop leaves the input open.
Call `close()` when done, use a `with` block in Python or let the Rust input drop.

Use `Input(raw=True)` in Python or `Input::new().raw()?` in Rust to read
received packets. Ordinary iteration yields packets. Use `items()`,
`receive()` or a callback to see packet loss diagnostics as well.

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

An inspection monitor tracks one stream and one clock. Connect the input to
a single port with `connect(port)` before calling `inspection.run`. An
unopened input would follow multiple ports, so the monitor rejects it
before receiving any messages.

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
and lead on channel 3. Replace `Keyboard` and `Synth` with parts of the input
and output port names. Each search must match exactly one port.

```python
import middy as md

source = md.Input(channel=1)
output = md.Output()
keyboard, = (p for p in source.ports() if 'Keyboard' in p.name)
synth, = (p for p in output.ports() if 'Synth' in p.name)
with source.connect(keyboard) as receiver, output.connect(synth) as out:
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
