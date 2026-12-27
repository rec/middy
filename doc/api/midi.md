# midi

Discover ports, receive messages or raw packets and send timed sequences.
Choose a backend and wire encoding before opening a connection.

## Input

Follow all inputs by default. A substring or glob follows every match.
An empty list follows none. Empty strings are invalid. Unmatched patterns
can match later arrivals. Use connect with a port from the current scan
to select a single endpoint.

Decoded iteration yields messages. Use items to include stream diagnostics,
or receive to wait for one item with an optional timeout. All three report
terminal failures. If opening implicitly fails, the input retains the
failure and closes. Create a new input to try again.
Callbacks and attached recording share a bounded dispatcher. Raw input
delivers packets and cannot filter channels or record decoded events.

<!-- rust -->
```no_run
use middy::midi::Input;
for packet in Input::new().raw().unwrap() {
    let packet = packet.unwrap();
    println!("{:?}", packet.packet);
}
```
```compile_fail
use middy::midi::Input;
Input::new().raw().unwrap().with_channel(1);
```
```compile_fail
use middy::midi::Input;
Input::new().raw().unwrap().record(std::time::Duration::ZERO);
```
```compile_fail
use middy::midi::Input;
use std::path::Path;
Input::new().raw().unwrap().start_recording(Some(Path::new("rec.middy")), &Default::default());
```


## Output

Open the first output by default. A substring or glob follows every match.
An empty list selects none. Sending fails while no endpoint matches.
Empty strings are invalid. Use connect for one endpoint from ports.

An explicit output channel overrides MIDI 1 message channels. Otherwise
assigned channels survive and unassigned channels use channel 1. Raw
packets and native UMP values keep their addresses. Call close explicitly
to detect cleanup errors.

<!-- rust -->
```no_run
use middy::messages::{Beats, NoteOnOff, Rest};
use middy::midi::{Output};
use std::time::Duration;
# fn main() -> Result<(), Box<dyn std::error::Error>> {
Output::new().send(NoteOnOff::new(Duration::from_millis(500), 60)?)?;
let mut output = Output::new().with_bpm(120)?;
output.send([
    middy::midi::OutputValue::from(NoteOnOff::new(Beats::from(1), 60)?),
    NoteOnOff::new(Beats::new(1, 2)?, 62)?.with_velocity(70)?.into(),
    Rest::new(Beats::from(1)).into(),
])?;
output.close()?;
# Ok(())
# }
```


### send

Send MIDI messages or sequences in order. Wait for playback to finish
before returning.

<!-- python -->
Play middle C for half a second.

    >>> import middy as md
    >>> output = md.Output()
    >>> report = output.send(md.NoteOnOff(0.5, 'C4'))
    >>> report.sent_events
    2

Play a short melody at 120 beats per minute.

    >>> output.bpm = 120
    >>> report = output.send(
    ...     md.NoteOnOff('1 beat', 'C4'),
    ...     md.NoteOnOff('1 beat', 'D4'),
    ...     md.Rest('1/2 beat'),
    ...     md.NoteOnOff('2 beats', 'E4'),
    ... )

Play a MIDI file with its original timing.

    >>> with md.Reader('song.mid') as reader:
    ...     report = output.send(reader.timed(stream='song'))
    >>> output.close()

Each argument can be a MIDI message, a NoteOnOff, a Chord, a Rest,
raw MIDI bytes, a UMP packet, an archive record or an iterable of these.

Numeric durations and offsets are always in seconds. You can also use
strings such as '500 ms' or '1 beat'.

<!-- shared -->
Beat durations use the tempo in effect when playback begins.
To preserve relative timing, pass timestamped messages together in
one iterable. Keep untimestamped messages in a separate iterable.

Playback checks each untimed sequence against the item and byte limits
before sending it. Timestamped sequences stream one message at a time,
so a later error can leave earlier messages already sent. Clock, stream
and metadata records are skipped. Gaps, discontinuities and unknown
archive records stop playback with an error.

The output opens when the first sequence containing packets is prepared,
before waiting for its first packet. It stays open for later calls.
Empty sequences and rests alone open no ports.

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
        Allow playback deadlines to be rounded to whole nanoseconds.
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

    NoteOnOff, Chord, Rest, Reader, PlaybackReport, Output.silence

<!-- rust -->
Use Duration for elapsed time and Beats for musical time.
Tuples group up to twelve sources, preserving iterable boundaries and
checking consecutive scalar values together before transmission.
Use send_with to specify playback options. PlaybackError retains the
cause and progress.

<!-- reference -->
If cancellation is requested while fetching the next item, normal
exhaustion reports cancellation. A source error still propagates.

## Connections and playback

- `Input.channel` Channel selection for incoming messages. Diagnostics always pass.
- `raw` Deliver received packets before decoding them into messages.
- `packet_limit` Maximum queued raw packets.
- `event_limit` Maximum queued events after decoding and filtering.
- `sysex_limit` Maximum SysEx payload size in bytes.
- `timestamps` Time base selected for incoming packets.
- `receive_byte_limit` Byte budget for incoming data.

- `ports` Scan for available ports. A new scan invalidates this client's older snapshots.
- `connect` Open one endpoint from the client's port snapshot.
- `Input.open` Start following inputs that match the configured port patterns.
- `Output.open` Open the configured destination immediately.
- `create_virtual` Create a named virtual endpoint on a backend that supports it.
- `close` Close the connection and release its transport resources.
- `items` Yield messages or raw packets and stream diagnostics, raising on terminal failure.
- `receive` Wait for an input item. A timeout returns no item. Cancellation raises an error without consuming input.
- `last_packet_time` Most recent packet arrival at the host, independent of filters or consumption.
- `silence` Send All Sound Off on all 16 channels in UMP group 1 by default.

<!-- python -->
Pass channels or group to change the selection.

<!-- rust -->
Use silence_with to select channels or a different group.

- `port` Port selection patterns supplied when the connection was configured.
- `sequence_limit` Maximum number of items allowed in a bounded playback sequence.
- `sequence_byte_limit` Byte budget for a playback sequence.
- `subprocess` Whether a separate worker process owns the native transport.
- `subprocess_worker` Implementation selected for the worker process.
- `subprocess_executable` Explicit worker executable, if configured.
- `timeout` Worker operation timeout in seconds.
- `worker_failure` Terminal worker or broadcast failure, if any, including after close.

## Recording input

- `Recording` Captured records and final report. Iteration raises an I/O error after the retained records if capture is incomplete. Access records directly to recover the retained prefix.
- `AttachedRecording` Access to an attached recording's status and captured records.
- `record` Capture to memory for a duration after opening, then close and drain accepted packets. The 65,536-record and 8 MiB limits include clock and stream declarations. Receive failures become discontinuities. Save the result with write.

<!-- rust -->
```no_run
use middy::midi::{Input, Output};
use std::time::Duration;
# fn main() -> Result<(), Box<dyn std::error::Error>> {
let mut input = Input::new();
let ports = input.ports()?;
let [port] = ports.as_slice() else { return Err("select one input".into()) };
Output::new().send(input.connect(port)?.record(Duration::from_secs(10))?)?;
# Ok(())
# }
```

- `start_recording` Record independently of receive calls. Limits bound retained memory records or the background file queue. Best-effort writing, descriptor limits and overwrite apply to paths.
- `stop_recording` Finalize the attached recording and leave the input open. Include callbacks already admitted when stopping began. A zero timeout polls immediately. On timeout, retry to obtain the report for the same cutoff.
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
- `UmpPacket` Raw 32-bit words for transport. A send requires one or more complete Universal MIDI Packets, each one to four words long. Use ump.decode for exactly one packet.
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
- `WorkerTimeoutError` A MIDI worker operation exceeded its deadline.
- `completed_messages` Number of component sends known to have succeeded, when available.
- `total_messages` Number of component messages in the original send.
- `completed_ports` Ports reached before the failed broadcast send.
- `failed_port` Port where the broadcast stopped.
- `total_ports` Number of destinations selected for the broadcast.

## Rust API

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
- `DEFAULT_SEQUENCE_LIMIT` Default playback item limit.
- `DEFAULT_SEQUENCE_BYTE_LIMIT` Default playback byte budget.
- `NoteOnOff` A scheduled attack and release.
- `Chord` Notes with a shared starting point.
- `Rest` A delay without outgoing MIDI.
- `Record` A recorded item to play back.
- `Packet` A raw packet for the selected transport encoding.
- `mappings` Clock conversions to use when scheduling timestamped messages.
- `allow_rounding` Permit fractional nanosecond deadlines to be rounded.
