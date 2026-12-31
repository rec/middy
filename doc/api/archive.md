# archive

Preserve MIDI messages, clocks, stream declarations and gaps in a middy
archive. Check the completion status before treating a capture as complete.
Archive version 2 uses big-endian fields and CRC-32/ISO-HDLC frames.

## Archive records

- `Stream` Declare a source by identifier, label and optional clock identity.
- `Gap` Record known loss from one stream and its cause.
- `Discontinuity` Mark a break in stream history without claiming an exact loss count.
- `Metadata` Named bytes associated with an archive, stream or timestamp.
- `Opaque` Unrecognized record retained for a lossless round trip.
- `id` Stream identifier referenced by subsequent records.
- `clock_identity` Identifier of the clock used by this stream, when known.
- `label` Human-readable stream description.
- `key` Name identifying the metadata payload.
- `kind` Numeric record tag preserved from the archive.

## Reading and recording

- `Reader` Read records in file order and verify how the capture ended.

```python
import middy as md

title = md.archive.Metadata(key='title', data=b'Rehearsal')
md.write([title], 'take.middy')
with md.archive.Reader('take.middy') as reader:
    assert list(reader) == [title]
    assert reader.complete
```

- `Writer` Write archive records in order, declaring clocks and streams before use. The payload limit must allow at least 15 bytes for the trailer.
- `write` Append one record to the archive.
- `finish` Write the completion status and failure reason. Allow 15 bytes plus the UTF-8 length of the reason. An oversized trailer closes the writer with an error. After rejecting a record, an intact stream can still take an incomplete trailer.
- `RecordingReport` Capture status, record counts and optional pressure measurements.
- `RecordingReport.records` Number of records retained in memory or written to the file, including declarations and any port metadata added by the archive writer.
- `Recorder` Capture to memory or disk. Record and byte limits bound retained memory records or queued file records.

Use Input.start_recording() to record directly from a port. Use a
Recorder when your application supplies the records. Call stop() to
finish the recording and inspect the report before using the result.
File recording requires a payload limit of at least 15 bytes for the trailer.
The report keeps the full failure reason. The trailer stores as many complete
UTF-8 characters as fit in the remaining bytes.

- `Recorder.records` Captured records after stopping a memory recorder, absent otherwise.
- `record` Offer one item and report whether the recorder accepted it. Declare each stream and clock before its first use, including child streams. File writes run in the background. Check the report from stop for errors.
- `pressure` Queue admission and peak usage when metrics are enabled.
- `gap_records` Count of gap records, independent of how many items each gap represents.
- `take_records` Transfer the stopped memory capture once.
- `fail` Mark the recording incomplete. The report keeps the full reason. A memory recorder appends a Discontinuity for the first declared stream only if it fits the record, byte and payload limits.
- `stop` Stop accepting input and return the final recording report.

## Rust API

- `MAGIC` Byte signature identifying a middy archive.
- `DEFAULT_DESCRIPTOR_LIMIT` Default bound on retained descriptors.
- `Limits.trailer_reason_limit` Return the maximum UTF-8 byte length of the reason passed to Writer::finish. The trailer needs 15 bytes in addition to the reason. Invalid limits or a payload limit below 15 return an error.
- `Record` One archive entry including its stream or timing information where applicable.
- `Clock` Declare the time base used by a recorded stream.
- `Event` Musical payload with its recorded provenance.
- `crc32` Compute the archive checksum for a byte slice.
- `encode` Serialize a record to archive bytes.
- `payload_size` Determine the encoded record payload size in bytes.
- `Recorder.new` Start a recorder with initial descriptors and bounded buffering.
- `Recorder.create` Start recording to an archive file. Supply the initial clock and stream records. The recorder checks the descriptors and limits before opening the path. An existing file causes an error unless overwrite is enabled, in which case opening the file truncates it immediately. Call stop to finish the archive.
- `memory_with` Retain a capture in memory within record and byte budgets.
