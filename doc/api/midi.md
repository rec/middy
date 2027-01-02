# midi

Discover ports, receive messages or raw packets and send timed sequences.
Choose a backend and wire encoding before opening a connection.

## Input

Follow all inputs by default. Names match exactly, including case.
Only * is a wildcard. It matches zero or more characters. A literal
name must identify at most one port. A pattern follows every match.
An empty list follows none. Empty strings are invalid. Unmatched patterns
can match later arrivals. Use connect with a port from the current scan
to select a single endpoint.

Decoded iteration yields messages. Use batches to process ready messages
together, items to include stream diagnostics, or receive to wait for one
item with an optional timeout. These operations report
terminal failures. If opening implicitly fails, the input retains the
failure and closes. Create a new input to try again.
Callbacks and attached recording share a bounded dispatcher. Raw input
delivers packets and cannot filter channels or record decoded events.

<!-- python -->
Read one item with a timeout. Use a context manager to close the input
even if processing fails.

    >>> import middy as md
    >>> with md.Input() as source:
    ...     item = source.receive(timeout='500 ms')

Use Input(raw=True) to work with packets. To keep messages and loss
reports in order, iterate over source.items().


<!-- rust -->
```rust,no_run
use middy::midi::Input;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for packet in Input::new().raw()? {
        let packet = packet?;
        println!("{:?}", packet.packet);
    }
    Ok(())
}
```

The next three examples deliberately fail to compile. Rust prevents
channel filtering and decoded recording on a raw input.

```rust,compile_fail
use middy::midi::Input;

fn main() {
    Input::new().raw().unwrap().with_channel(1);
}
```
```rust,compile_fail
use middy::midi::Input;
use std::time::Duration;

fn main() {
    Input::new().raw().unwrap().record(Duration::ZERO);
}
```
```rust,compile_fail
use middy::midi::Input;
use std::path::Path;

fn main() {
    Input::new().raw().unwrap().start_recording(Some(Path::new("rec.middy")), &Default::default());
}
```


## Output

Follow the first available output by default. Remember its ID and exact
name across disconnects. If the ID changes, only a unique match for the
same name can replace it. Names match exactly, including case.
Only * is a wildcard. It matches zero or more characters. A literal
name must identify at most one port. A pattern sends to every match.
An empty list selects none. Empty strings are invalid. Connections made
with connect or create_virtual stay fixed.

When no destination is available, a single immediate channel message
can wait in the background for up to 500 ms. Keep at most the newest
128 messages. On return, release confirmed held notes and sustain and
sostenuto pedals first, even after the window expires. Then send recent
messages in order. Never replay a partial or uncertain send. Timed notes,
chords, sequences, compound sends and system messages report failures
immediately. Closing discards pending messages.

An explicit output channel overrides MIDI 1 message channels. Otherwise
assigned channels survive and unassigned channels use channel 1. Raw
packets and native UMP values keep their addresses. Call close explicitly
to detect cleanup errors.

<!-- python -->
Play middle C for one beat, then close the connection.

    >>> import middy as md
    >>> with md.Output(bpm=120) as output:
    ...     report = output.send(md.TimedNote('1 beat', 'C4'))

Set port to a name or pattern to choose a destination. To select an
exact endpoint from a scan, call ports() and connect() on the same
output before sending.


<!-- rust -->
```rust,no_run
use middy::messages::{Beats, TimedNote, Rest};
use middy::midi::{Output, OutputValue};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Output::new().send(TimedNote::new(Duration::from_millis(500), 60)?)?;
    let mut output = Output::new().with_bpm(120)?;
    output.send([
        OutputValue::from(TimedNote::new(Beats::from(1), 60)?),
        TimedNote::new(Beats::new(1, 2)?, 62)?.with_velocity(70)?.into(),
        Rest::new(Beats::from(1)).into(),
    ])?;
    output.close()?;
    Ok(())
}
```


## Playback tempo

Each send takes its tempo from the output, then the global setting,
then 120 BPM. Changing either setting affects the next send, including
on outputs already open. Only durations and offsets in beats follow
the tempo. Numeric durations and offsets are always seconds in Python.

- `bpm` Return the global tempo if set. Outputs without their own tempo use 120 BPM when the global setting is unset.
- `set_bpm` Set the global tempo in beats per minute. The value must be positive.
- `clear_bpm` Clear the global tempo and restore the 120 BPM default.
- `PlaybackOutput.bpm` Tempo in beats per minute for the next send. An output without its own tempo uses the global setting or 120 BPM.
- `PlaybackOutput.bpm_override` Read bpm_override for the tempo set on this output, or None if it inherits its tempo.

## PlaybackOutput

Play MIDI through either a live Output or a testing.Output. Use
PlaybackOutput when the caller chooses the destination and owns its
lifetime. Only the live output selects ports. Only the test output
lets you inspect captured packets.

<!-- python -->
PlaybackOutput is an abstract base class. Construct Output or
testing.Output and pass it to your playback function.

Set md.bpm to a positive number or tempo expression, or None to
restore 120 BPM. Set output.bpm to None to resume inheritance.
Read output.bpm for the tempo of the next send.
Read bpm_override for the tempo set on this output, or None if it
inherits its tempo.
When you supply a tempo expression, model_dump() preserves the original
string so you can reconstruct the exact beat period. The bpm and
bpm_override properties still report numeric tempos.

```python
import middy as md

def play_c(output: md.PlaybackOutput) -> None:
    output.send(md.TimedNote(0.5, 'C4'))

with md.testing.Output() as output:
    play_c(output)
    assert len(output.drain_packets()) == 2
```

<!-- rust -->
Use bpm() for the tempo of the next send and bpm_override() for the
optional output setting. Call clear_bpm() on the output to inherit
the global tempo set by middy::set_bpm(), or 120 BPM by default.
Use encoding(), channel(), sequence_event_limit() and sequence_byte_limit()
to inspect the other playback settings.

```rust
use middy::{TimedNote, PlaybackOutput, testing};
use std::time::Duration;

fn play_c(output: &mut impl PlaybackOutput) -> Result<(), Box<dyn std::error::Error>> {
    output.send(TimedNote::new(Duration::from_millis(500), 60)?)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut output = testing::Output::new();
    play_c(&mut output)?;
    assert_eq!(output.drain_packets().len(), 2);
    Ok(())
}
```

### send

Send MIDI messages or sequences in order. Wait for playback to finish
before returning.

<!-- python -->
Play middle C for half a second.

    >>> import middy as md
    >>> output = md.Output()
    >>> report = output.send(md.TimedNote(0.5, 'C4'))
    >>> report.sent_events
    2

Play a short melody at 120 beats per minute.

    >>> output.bpm = 120
    >>> report = output.send(
    ...     md.TimedNote('1 beat', 'C4'),
    ...     md.TimedNote('1 beat', 'D4'),
    ...     md.Rest('1/2 beat'),
    ...     md.TimedNote('2 beats', 'E4'),
    ... )

Play a MIDI file with its original timing.

    >>> with md.Reader('song.mid') as reader:
    ...     report = output.send(reader.timed(stream='song'))
    >>> output.close()

Each argument can be a MIDI message, a TimedNote, a Chord, a Rest,
raw MIDI bytes, a UMP packet, an archive record or an iterable of these.
None is ignored both as an argument and inside an iterable. For example,
output.send(transform(m) for m in messages) skips any messages for which
transform returns None.

Numeric durations and offsets are always in seconds. You can also use
strings such as '500 ms' or '1 beat'.

<!-- shared -->
Beat durations use the tempo in effect when playback begins.
Playback keeps musical durations exact until it rounds each deadline
to the nearest nanosecond. This also applies to rests.
To preserve relative timing, pass timestamped messages together in
one iterable. Keep untimestamped messages in a separate iterable.

Playback checks each untimed sequence against the item and byte limits
before sending it. Timestamped sequences stream one message at a time,
so a later error can leave earlier messages already sent. Clock, stream
and metadata records are skipped. Gaps, discontinuities and unknown
archive records stop playback with an error.

Live Output opens when the first sequence containing packets is prepared,
before waiting for its first packet. It stays open for later calls.
Empty sequences and rests alone open no ports.

For one immediate channel message, check sent_events for confirmed
delivery, buffered_events for queued messages, dropped_events for loss
and uncertain_events for unknown or partial delivery. Read the output's
recovery report for subsequent replays and losses.

<!-- python -->
Keyword arguments

    origin
        Start playback at this timestamp. The default is the first
        timestamp in each timestamped sequence.
    mappings
        Clock mappings for timestamps from different clocks.
    cancel
        Pass a Cancellation object and call its cancel() method to
        interrupt playback.
    allow_rounding
        Allow timestamp conversion to round fractional nanoseconds.
        By default, an inexact timestamp conversion raises an error.
    metrics
        Collect a distribution of playback lateness.

Returns

    A PlaybackReport with the number of events sent, timing information
    and cancellation status.

Raises

    PlaybackError
        Playback failed. Inspect the exception's report for progress
        and __cause__ for the original error.

See also

    TimedNote, Chord, Rest, Reader, PlaybackReport, PlaybackOutput.silence

<!-- rust -->
Use Duration for elapsed time and Beats for musical time.
Pass a single value, an iterator, an array, a Vec or a Recording directly.
For other collections, call `.into_iter()` first.
Option and io::Result wrap single values, both alone and inside sequences.
None consumes no time or events. Err propagates as a playback error.
Tuples group up to twelve sources, preserving iterable boundaries and
checking consecutive scalar values together before transmission.
You can send a reader directly or collect its records first. For a MIDI
file, use Reader::timed to convert file events to timestamped messages.
Use send_with to specify playback options. PlaybackError retains the
cause and progress.

<!-- reference -->
If cancellation is requested while fetching the next item, normal
exhaustion reports cancellation. A source error still propagates.

## Connections and playback

- `Input.channel` Channel selection for incoming messages. Diagnostics always pass.

- `Input.stream` Stable identifier for this input and its child streams. You can use it to configure routes before opening any MIDI ports.

- `Input.clock` Clock used for incoming timestamps. Reading the clock opens the input if necessary.
- `Input.failure` Terminal input error, including a failed worker during port discovery. Remains available after close.
- `raw` Deliver received packets before decoding them into messages.
- `packet_limit` Maximum queued raw packets.
- `event_limit` Maximum queued events after decoding and filtering.
- `sysex_limit` Maximum SysEx payload size in bytes.
- `timestamps` Time base for incoming packets. Defaults to TimestampMode.Absolute.
- `receive_byte_limit` Byte budget for incoming data.

- `ports` Scan for available ports. A new scan invalidates this client's older snapshots.

Use the same client to scan and connect. Choose a port by its name
and pass the port object to connect().

- `connect` Open one endpoint from the client's port snapshot.

Use a port returned by this client's most recent call to ports().
To follow ports as they appear, configure a name pattern and call open().

- `Input.open` Start following inputs that match the configured port patterns.

<!-- python -->
Omit the callback to use receive() or iterate over the input. If you
provide a callback, return promptly. Slow callbacks delay later items.
Close the input from the controlling thread.

- `Input.forward_to` Forward decoded messages to one output with the same encoding and return a routing report. Both connections remain yours to close.

By default, forward everything. Selecting a channel excludes messages
without a channel, such as MIDI Clock and SysEx. Set include_system
explicitly to override this rule. Group selection still applies.
Remapping happens after selection. Supply a duration or cancellation
token to stop forwarding. For multiple destinations, use routing.run.

On a followed input disconnect, release its held notes and pedals where
possible, then resume receiving from matching ports when they return.
For followed outputs, keep unsent channel messages for up to 500 ms by
default. The report counts replayed and dropped deliveries and the
outcomes of synthesized releases. Forwarding uses its own window and
report, independent of the output's immediate send buffer.

<!-- python -->
With a transform, matched releases bypass the callback. A filtered
press has no release. Unmatched releases go through the callback.
If the callback fails or returns invalid data, forwarding attempts to
release this run's notes and pedals and raises RoutingError with the
original cause and a partial report.

<!-- rust -->
Use forward_to_with for a custom transform.

- `Output.open` Open the configured destination immediately.

An output with recovery enabled can open before a device is available.
Otherwise send() opens the destination when it has something to send.

- `argument.recover` Automatically reconnect and buffer individual channel messages by default. Set to False to report send failures immediately.
- `Output.recover` Whether to recover individual sends when the destination becomes unavailable.
- `Output.with_recover` Enable or disable automatic recovery of immediate sends before opening. Enabled by default. With recovery disabled the default output selects the first port once.
- `Output.reconnect_window` Maximum age of queued messages in seconds. Zero discards missed messages immediately.
- `Output.with_reconnect_window` Set the maximum age of queued channel messages before opening. Defaults to 500 ms. Zero disables replay while keeping reconnection active.
- `Output.recovery` Read cumulative recovery counts, including background replays and losses. Available after close.
- `RecoveryReport` Snapshot of recovery activity for one output. Forwarding and routing report their own deliveries separately.
- `RecoveryReport.buffered` Messages accepted for later delivery.
- `RecoveryReport.pending` Messages still waiting for delivery.
- `RecoveryReport.replayed` Buffered messages subsequently sent.
- `RecoveryReport.dropped` Messages discarded on expiry, overflow or close, or with a zero window.
- `RecoveryReport.uncertain` Sends with unknown or partial delivery, including recovery releases.
- `RecoveryReport.disconnections` Transitions to an unavailable output, including opening without a match.
- `RecoveryReport.reconnections` Transitions back to an available output.
- `RecoveryReport.recovery_sent` Confirmed note and pedal releases on returning destinations.

- `create_virtual` Create a named virtual endpoint on a backend that supports it.
- `close` Close the connection and release its transport resources.
- `items` Yield messages or raw packets and stream diagnostics, raising on terminal failure.
- `Input.batches` Wait for the first message or raw packet, then group it with further items already available.

Each batch is nonempty. Like ordinary iteration, batching skips stream
diagnostics. Queued messages precede a terminal failure. A batch iterator
borrows the input. Breaking out of the loop leaves it open.

- `receive` Wait for the next input item. Use a zero timeout to poll.

<!-- python -->
    >>> import middy as md
    >>> with md.Input() as source:
    ...     item = source.receive(timeout=0)

Returns

    A message or diagnostic, or a packet in raw mode. A timeout
    returns None.

Raises

    InterruptedError
        Cancellation was requested. The queued item remains available.

See also

    Input.items, Input.open, Cancellation

<!-- rust -->
A timeout returns no item. Cancellation returns an error without
consuming input.

- `last_packet_time` Most recent packet arrival in the application process, before filtering and delivery. With subprocess isolation, this measures arrival from the worker.
- `PlaybackOutput.silence` Send All Sound Off on all 16 channels in UMP group 1 by default.

<!-- rust -->
Use silence_with to select channels or a different group.

- `port` Port selection patterns supplied when the connection was configured.
- `sequence_event_limit` Maximum number of items allowed in a bounded playback sequence.
- `sequence_byte_limit` Byte budget for a playback sequence.
- `subprocess` Whether a separate worker process owns the native transport.
- `subprocess_worker` Implementation selected for the worker process.
- `subprocess_executable` Explicit worker executable, if configured.
- `timeout` Worker operation timeout in seconds.
- `worker_failure` Terminal worker or broadcast failure, if any, including after close.

## Recording input

- `Recording` Captured records and final report. Iteration raises an I/O error after the retained records if capture is incomplete. Access records directly to recover the retained prefix.
- `AttachedRecording` Access to an attached recording's status and captured records.
- `record` Record to memory for the given duration, then close the input and drain accepted packets.

<!-- python -->
Record a ten-second take and save it.

    >>> import middy as md
    >>> take = md.Input().record('10 seconds')
    >>> md.write(take, 'take.middy')

Returns

    A Recording. Check its report before replaying or saving the take.
    Access records directly to inspect a partial capture.

Raises

    StateError
        Recording requires decoded input without a callback.

See also

    Input.start_recording, Input.stop_recording, write

<!-- shared -->
The 65,536-record and 8 MiB limits include clock and stream declarations.
Receive failures become discontinuities.


<!-- rust -->
```rust,no_run
use middy::midi::{Input, Output};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Output::new().send(Input::new().record(Duration::from_secs(10))?)?;
    Ok(())
}
```

- `start_recording` Record incoming messages independently of calls to receive().

<!-- python -->
Save directly to an archive by passing a destination path.

    >>> import middy as md
    >>> with md.Input() as source:
    ...     recording = source.start_recording('take.middy')
    ...     item = source.receive(timeout='1 second')
    ...     report = source.stop_recording()

<!-- shared -->
Limits bound retained memory records or the background file queue.
Best-effort writing, descriptor limits and overwrite apply to paths.

<!-- python -->
Returns

    An AttachedRecording. For an in-memory capture, call take_records()
    on that object after stop_recording().

Raises

    StateError
        Raw inputs cannot record decoded messages.

See also

    Input.record, Input.stop_recording, AttachedRecording

- `stop_recording` Finalize the attached recording and leave the input open. Include callbacks already admitted when stopping began. A zero timeout polls immediately. On timeout, retry to obtain the report for the same cutoff.

Read the returned RecordingReport before using the capture. For an
in-memory recording, retrieve the records from the AttachedRecording
returned by start_recording().

- `recording_report` Final status of the attached recording, when available.
- `records` Records retained in memory after capture.
- `take_records` Transfer ownership of the stopped memory capture once.
- `pressure` Admission statistics for the recorder when metrics are enabled.

## Ports and transport

- `Port` One endpoint from a discovery snapshot. It does not keep its client alive.
- `Port.name` Port name with invalid UTF-8 replaced. Names need not be unique or Unicode-normalized.
- `Port.backend_id` Backend identifier. It need not be unique or persistent.
- `Encoding` Choose MIDI 1 byte streams or Universal MIDI Packets.
- `Backend` Native MIDI implementation available on a target platform.
- `TimestampMode` Select the time base for incoming packet timestamps.
- `UmpWords` Raw 32-bit words for transport. A send requires one or more complete Universal MIDI Packets, each one to four words long. Use ump.decode for exactly one packet.
- `words` Packet words in transmission order.
- `compiled_backends` List the backends included in this build without checking drivers, services or devices.
- `set_scan_interval` Set the shared discovery interval for current and future clients. The default is 100 milliseconds.
- `scan_status` Return the most recent discovery status for each active scanner.
- `ScanStatus` Status of a backend scan in one direction, including worker details.
- `input` Whether the scan looks for sources of incoming MIDI.
- `last_success_age` Time since the last successful scan, if any.
- `error` Most recent scan error, if any.
- `worker_program` Executable used by the scanner's worker, if configured.
- `worker_args` Command-line arguments for the scanner's worker.
- `worker_timeout` Maximum wait for a worker scan.

## Errors and progress

- `MidiError` A native MIDI operation failed.
- `CapabilityError` The requested transport capability is unavailable.
- `InitError` The MIDI backend could not initialize.
- `PortInfoError` Port information could not be retrieved.
- `ConnectError` A MIDI connection could not be opened.
- `SendError` A MIDI message could not be sent.
- `BroadcastSendError` Broadcast interrupted at one port. Check completed ports before retrying.
- `CompoundSendError` A compound send failed. Some component messages may have reached the device.
- `StateError` MIDI ownership state prevents this operation.
- `CallbackThreadError` A blocking MIDI operation was attempted from a callback.
- `NativePanicError` A recoverable native MIDI panic occurred.
- `ResourceError` MIDI lifecycle resources could not be allocated.
- `WorkerError` The MIDI worker exited or communication failed.
- `NoteRangeError` A transposition in fail mode would move a note outside the selected range.
- `NoteRangeError.number` Requested MIDI number before applying the range policy.
- `NoteRangeError.min` Lowest permitted note number.
- `NoteRangeError.max` Highest permitted note number.
- `WorkerTimeoutError` A MIDI worker operation exceeded its deadline.
- `completed_messages` Number of component sends known to have succeeded, when available.
- `total_messages` Number of component messages in the original send.
- `completed_ports` Ports reached before the failed broadcast send.
- `failed_port` Port where the broadcast stopped.
- `total_ports` Number of destinations selected for the broadcast.

## Rust API

- `select_port_index` Return the zero-based index of the only name matching an exact name or case-sensitive wildcard pattern (only `*`). An empty pattern, no matches or multiple matches cause an error. Passing None selects the first name and fails if there are no names.

```rust
use middy::midi::select_port_index;

fn main() {
    let ports = ["Keys 1", "Keys 2", "Synth"];
    assert_eq!(select_port_index(ports, Some("Keys 2")).unwrap(), 1);
    assert!(select_port_index(ports, Some("Keys")).is_err());
}
```

- `Input.new` Configure lazy input with default port selection and decoding.
- `with_transport` Set native transport options before opening a connection.
- `check_health` Check the connection for failures without receiving an item.
- `label` Human-readable label for the recorded stream.
- `best_effort` Permit capture to continue after losses that the archive can represent.
- `record_limit` Maximum number of retained or queued recording records.
- `metrics` Whether to collect additional measurements for this operation.
- `Recording.records` Records captured in memory, in arrival order.
- `report` Final status and counters for the capture.
- `Result` A successful operation or a MIDI error with its cause.
- `Init` Client initialization failed.
- `Connect` The selected endpoint could not be opened.
- `Send` The transport failed while sending.
- `Transport` A native transport operation failed.
- `Io` An input or output operation failed.
- `Closed` The connection has already closed.
- `Cancelled` Cancellation interrupted the operation.
- `primary` Error that interrupted the original operation.
- `cleanup` Additional error encountered while releasing resources.
- `Value` Invalid message or playback value.
- `DEFAULT_SEQUENCE_EVENT_LIMIT` Default playback item limit.
- `DEFAULT_SEQUENCE_BYTE_LIMIT` Default playback byte budget.
- `TimedNote` A scheduled attack and release.
- `Chord` Notes with a shared starting point.
- `Rest` A delay without outgoing MIDI.
- `Record` A recorded item to play back.
- `Packet` A raw packet for the selected transport encoding.
- `mappings` Clock conversions to use when scheduling timestamped messages.
- `allow_rounding` Permit rounding fractional nanoseconds when converting timestamps.

## Python arguments

- `argument.bpm` Tempo in beats per minute. Omit or pass None to use the global tempo or 120 BPM.

- `argument.callback` Function called for each input item. Omit to read from the queue yourself.
- `argument.channels` Iterable of MIDI channels from 1 to 16. Omit to silence all channels.
- `argument.Input.batches.max_items` Positive maximum number of messages or packets per batch. The default is 128.
- `argument.Input.receive.timeout` Seconds or a time expression. Use 0 to poll or None to wait indefinitely.
- `argument.Input.stop_recording.timeout` Maximum wait for pending input and the writer to finish, in seconds or as a time expression.
- `encoding` Wire representation. Defaults to Encoding.Midi1Bytes. Use Encoding.Ump for Universal MIDI Packets.
- `argument.PlaybackOutput.silence.group` UMP group from 1 to 16. The default is group 1.
