# tuning

Represent pitches and exchange MIDI Tuning Standard (MTS) messages.
Device IDs, tuning banks and program numbers run from 0 to 127.

## Pitch

Represent a pitch by a semitone number and a fraction in units of
1/16384 semitone. The all-ones value is reserved for NoChange.

```python
import middy as md

concert_a = md.tuning.Pitch.from_frequency(frequency_hz=440)
assert concert_a.pitch.semitone == 69 and concert_a.pitch.fraction == 0
```


## Pitch conversion

- `NoChange` Leave the tuning of the addressed key unchanged.
- `TuningTable` One pitch or NoChange entry for each of the 128 MIDI keys.
- `NoteTuning` Pair a MIDI key with the pitch to apply to it.
- `ScaleOffsets` Twelve offsets from C through B. Seven-bit units are cents. Fourteen-bit units are 100/8192 cents, with a positive limit just below 100 cents.
- `PitchConversion` Quantized MTS pitch with its conversion error in cents.
- `ScaleConversion` Quantized scale offsets with an error for each pitch class.
- `semitone` Whole semitone component of the pitch.
- `fraction` Fourteen-bit fraction above the whole semitone.
- `frequency_hz` Frequency in hertz using A4 at 440 Hz as the reference.
- `from_frequency` Find the representable pitch for a frequency and report the rounding error.
- `from_cents` Convert cents to protocol units and report the quantization error.
- `values` Ordered entries indexed by MIDI key or scale degree.
- `error_cents` Difference introduced by quantization, in cents.
- `pitch` Pitch assigned to the key or obtained by conversion.
- `offsets` Tuning adjustments for the twelve pitch classes.

## Tuning messages

- `BulkDumpRequest` Request the contents of a tuning program.
- `BulkDump` Complete named tuning table for one program.
- `ScaleOctaveDump` Named scale offsets for a bank and program.
- `NoteChange` Retune selected keys in a program.
- `ScaleOctaveChange` Apply octave-repeating pitch offsets to selected channels.
- `ChecksumStatus` Distinguish verified, invalid and inapplicable checksums.
- `Decoded` Decoded MTS message with its checksum result.
- `decode` Return no result for unknown forms and report malformed recognized messages as errors. Preserve structurally valid legacy dumps even if the checksum differs.
- `note_changes` Split changes into ordered batches of at most 127 keys. Unbanked changes require real-time mode. Omitted keys stay unchanged and explicit NoChange entries are retained.
- `bank` Tuning bank number when using banked messages.
- `program` Zero-based tuning program number.
- `name` Name stored in the tuning dump.
- `table` Complete set of key tunings.
- `changes` Key and pitch assignments in message order.
- `channels` Channels selected for the scale adjustment.
- `realtime` Whether the message uses the real-time variant of MTS.
- `checksum` Verification result for this message's checksum.
- `message` Structured tuning value recovered from SysEx.

## query

Send once and receive until the query ends. The caller retains both MIDI 1
connections. The queued receiver's stream must match the query's stream
or be a slash-delimited ancestor or descendant. A stream mismatch leaves
the query ready to use.

Previously queued input is eligible. MTS has no transaction ID to
distinguish an identical old dump from a new reply.

<!-- python -->
Returns

    A QueryReport. Check status before using the reply. A timeout
    leaves both connections open.

Raises

    ValueError
        The input stream does not match the query.

See also

    Query, BulkDumpRequest, ReplyTracker

## Request handling

- `RequestStatus` Progress or outcome of waiting for a tuning reply.
- `ReplyTracker` Match replies to one outstanding unicast request using monotonic time. An identical late or unsolicited reply is indistinguishable from a response.
- `Decoder` Observe tuning messages from live input or assembled SysEx data.
- `QueryReport` Request progress, received reply and final status.
- `Query` Manage a single request, send confirmation, deadline and matching reply.
- `status` Current stage or terminal outcome of the request.
- `deadline_ns` Reply deadline in nanoseconds on the caller's clock.
- `poll` Check for expiry at the supplied time in nanoseconds.
- `observe` Check whether the supplied message answers the outstanding request.
- `feed_assembled` Interpret a complete payload produced by a UMP assembler.
- `Query.feed` Check the next input item for a matching reply at the supplied time.
- `request_sent` Whether the sender confirmed the request.
- `reply` Matching SysEx response, if received.
- `decoded` Parsed response and checksum status, when available.
- `prepare` Build the outgoing SysEx request before sending it.
- `confirm` Record successful transmission at the supplied time.
- `fail` Terminate the query with the supplied failure reason.
- `write` Save the captured reply to a file or binary stream.

## Python tuning sources

- `convert` Convert one uFor tuning key to MTS. Keys outside finite coverage raise KeyError.
- `bulk_dump` Build a 128-key tuning dump without opening ports. Omitted keys retain their tuning.

<!-- python -->
Unmapped uFor keys also keep their tuning. Invalid frequencies and
evaluation errors propagate.

## query_with

Run [query] with an explicit clock and cancellation token. Pass a fresh
query. Use [Query::check_receiver_stream] before calling to avoid sending
a request on an incompatible route. The clock must advance while the
receiver waits for a reply.

An empty test input lets you check how a missing reply is reported.

```rust
use middy::{events, testing, tuning};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = testing::Input::new("synth")?;
    let mut output = testing::Output::new();
    let request = tuning::BulkDumpRequest::new(1, 2)?;
    let mut query = tuning::Query::new(request.into(), "synth".into(), 1_000_000)?;
    query.check_receiver_stream(input.stream())?;
    let mut clock = events::MonotonicClock::default();
    let cancel = events::Cancellation::default();
    let report = tuning::query_with(&mut query, &mut input, &mut output, &mut clock, &cancel)?;
    assert_eq!(report.status, "timed_out");
    Ok(())
}
```

## Rust API

- `Pitch.new` Check the semitone and fraction, rejecting the reserved NoChange encoding.
- `NoteTuning.new` Associate one key with a pitch or the NoChange marker.
- `TuningTable.new` Validate a complete table of 128 key assignments.
- `ScaleOffsets.new` Validate twelve offsets at the requested bit depth.
- `BulkDumpRequest.new` Request one program using an unbanked device address.
- `BulkDump.new` Construct an unbanked dump with an ASCII name and complete table.
- `NoteChange.new` Validate the list of key changes for one device and program.
- `ScaleOctaveChange.new` Apply twelve offsets to a selection of channels.
- `Decoder.new` Select the group to observe for incoming tuning data.
- `Query.new` Associate one request with a source stream and response timeout.
- `Query.check_receiver_stream` Check that the receiver stream matches the query stream or is a slash-delimited ancestor or descendant. An empty or incompatible name returns an error. This check leaves the query unchanged.
- `ReplyTracker.new` Start the response window at the given time in nanoseconds.
- `TuningMessage` A structured MTS request, dump or tuning change.
- `create` Validate the device, tuning selection, ASCII name and offsets.
- `with_bank` Address a particular bank in addition to the program.
- `without_bank` Use the unbanked form of this message.
- `with_realtime` Choose whether to use the real-time variant.
- `NotPresent` This message carries no checksum.
- `Matches` The transmitted checksum matches the computed value.
- `LegacyMismatch` An older dump has a mismatched checksum.
- `Pending` Waiting for a matching reply.
- `Completed` A matching reply arrived.
- `TimedOut` The response window elapsed.
- `Cancelled` The caller cancelled the request.

## Python arguments

- `argument.Pitch.from_cents.cents` Signed offset from the specified note in cents.
- `argument.ScaleOffsets.from_cents.cents` Twelve offsets in cents, ordered from C through B.
- `argument.request` Bulk dump request whose device, program and bank identify the reply.
- `argument.notes` Keys to convert. Other keys keep their existing tuning.
