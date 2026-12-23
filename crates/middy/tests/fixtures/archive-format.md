# middy binary archive version 2

Current binary format. Extension: `.middy`. The shared independent vectors are
in `crates/middy/tests/fixtures/archive-v2.txt`; regenerate them with
`scripts/archive_vectors.py`.

## Encoding

All integers and UMP words are big endian. Integers have the widths below;
there are no host-layout structs, floats, pickles or implicit compression.
The 12-byte header is ASCII `MIDDY`, NUL, CR LF, version u16 `2`, reserved u16 `0`.
Other headers/versions are rejected. A frame consists of payload length u32,
that many payload bytes, then CRC u32. CRC is CRC-32/ISO-HDLC over the payload
only: polynomial 0x04C11DB7 (reflected 0xEDB88320), initial/final XOR 0xFFFFFFFF.
The check value for ASCII `123456789` is 0xCBF43926. CRC detects accidental
corruption; it provides no authentication.

A payload starts with record kind u16 followed by its fields. `blob` means a
u32 byte length plus bytes; `string` is a UTF-8 blob. A boolean/optional presence
flag is one byte, exactly 0 or 1. Optional fields include their value only when
present. Lengths are checked against the configurable payload limit (default
1 MiB) before allocation. Nested fields cannot exceed the containing frame.
Record kind 0 is reserved and rejected, including when preserving unknown records.

| ID | Fields after kind |
| --- | --- |
| 1 Clock | identity string; tick numerator u64; tick denominator u64; origin string; optional resolution in ticks u64; optional backend i32; mode byte: 0 unspecified, 1 disabled, 2 backend absolute |
| 2 Stream | identity string; descriptive label string; optional clock identity string |
| 3 Event | stream identity string; optional Timestamp; optional SourceSpan; message representation byte; remaining bytes are its payload |
| 4 Gap | stream string; observed lost count u64; reason string |
| 5 Metadata | optional stream identity string; optional Timestamp; key string; data blob |
| 6 Discontinuity | stream string; reason string |
| 65535 Completion | preceding frame count u64; complete boolean; reason string |

Timestamp is ticks i64 followed by clock identity string. SourceSpan is first
packet u64, last packet u64, optional first Timestamp, optional last Timestamp.
It describes contributing packet boundaries, not intra-packet accuracy. A span
cannot reverse packet indexes or combine clock generations. Timestamp absence
has its own presence flag and is distinct from zero. Equal timestamps and
negative ticks are preserved. File order is authoritative; clocks do not imply
a global physical ordering.

A clock requires nonempty identity/origin and positive rational tick unit;
known resolution is a positive integer tick count. Native backend and mode
are both supplied or both absent. Saved native backend IDs match the pinned
transport IDs; descriptors are archival metadata, never instructions to open
ports. Readers preserve unknown clock backend IDs even in strict mode.
Accessing `clock.backend` in Python or `clock.backend()` in Rust reports an
error for an unknown ID. The clock's timing data remains usable.
Clock and stream descriptors precede referencing records. Duplicate IDs
are rejected. A stream clock association must name an already declared clock;
its timed events/metadata must use that descriptor. The association remains
meaningful when timestamp capture is off. Metadata may be global, stream-scoped,
timed or explicitly untimed; a tempo change therefore need not borrow the time
of an adjacent musical event. The default limit is 4,096 clock and stream
descriptors combined per archive. Python accepts `descriptor_limit` on
`Reader`, `Writer`, `write`, and file-backed `Input.start` and
`archive.Recorder`. In Rust, pass `archive::Limits` to the reader, writer,
or recorder constructor, set `files::WriteOptions::descriptor_limit` for
`write`, or set `RecordingOptions::descriptor_limit` when starting an input
recording. Set the reader's limit high enough for the archive you write.

The archive wire format is unchanged. Earlier middy readers reject files with
more than 128 descriptors. Set the writer's limit to 128 when you need to
exchange files with those readers. The 8 MiB cumulative descriptor string
budget and the per-record payload limit still apply.

## Message representations

Port provenance uses a Metadata record with key `middy.port`, an explicit stream,
and no timestamp. Its data is version byte 1, a length-prefixed UTF-8 connection
identity, a length-prefixed UTF-8 port name, the backend number as u64, and the
backend port ID as u64, all integers big endian. Backend numbers match the
transport backend IDs. The identity must be nonempty. A stream's description
cannot change. This metadata precedes its events and restores `Message.port`
when reading. The writer emits it automatically for events carrying a port.
Port identity and name bytes count toward the descriptor byte limit. It does
not change MIDI payload encoding or message equality.

1. Group byte (0 means absent, otherwise 1..16), then one complete primitive MIDI 1 message, including status and SysEx F0/F7
   framing. It is not a running-status stream or a sequence of commands.
2. Exactly one UMP packet value (one to four words), serialized big endian.
   Channel and system messages use semantic representations 1/4. Unknown packet
   layouts can fall back to opaque values with `preserve_unknown`; explicitly
   opaque values use representation 5.
3. Group byte (0 means absent, otherwise 1..16), then semantic command ID u16 followed by its fixed-order signed i64 fields.
4. One semantic MIDI 2 message, stored as its two native UMP words in big endian order.
5. Explicit opaque UMP: exactly one structurally complete packet (one to four
   big endian words), without typed decoding. The opaque category is retained
   even when the words also describe a known message. This known representation
   is accepted without `preserve_unknown`; that option still controls unknown
   record kinds and representations and fallback decoding of representation 2.

Representation 1 retains a complete SysEx value, including an optional group,
as a single logical event. Representation 2 retains individual SysEx7/SysEx8
fragments. These categories do not imply assembly or conversion during reading.

Command fields:

| Command ID | Value | Fields |
| --- | --- | --- |
| 1 | ControlChange with resolution=14 | channel, controller, value |
| 2 | ParameterSet (rpn) | channel, parameter, value, resolution |
| 3 | ParameterSet (nrpn) | channel, parameter, value, resolution |
| 4 | ParameterStep (rpn, +1) | channel, parameter |
| 5 | ParameterStep (rpn, -1) | channel, parameter |
| 6 | ParameterStep (nrpn, +1) | channel, parameter |
| 7 | ParameterStep (nrpn, -1) | channel, parameter |
| 8 | Banked MIDI 1 ProgramChange | channel, bank_msb, bank_lsb, program |
| 9 | ZoneConfiguration | manager_channel, members |

Command fields use public musical numbering and their normal checked ranges;
commands are not expanded during storage. Profile/tuning SysEx interpretation
is explicit, as in the byte codec: archive a primitive SysEx when retaining its
wire meaning, then use the relevant module's decoder when reading it. No class
names or unstable Rust enum discriminants are persisted.

## Completion, recovery and resources

Exactly one Completion frame is last, with no trailing bytes. Its frame count
excludes itself. Normal reading rejects missing/incomplete trailers, bad CRCs,
malformed records, undeclared references and unknown kinds. `preserve_unknown`
retains unknown kinds or unsupported message representations as Opaque records,
including the original kind and bytes. Such records are storage, not executable
messages. This is not permission to ignore malformed known layouts.
An unsupported command ID also preserves its complete Event record. The known
Event envelope is still checked: the stream and timestamp clocks must be declared,
stream clock associations must match, disabled clocks cannot carry timestamps,
and packet spans must be ordered and remain within one clock generation.

The reader yields verified prefix records and reports the first failure with
its record and byte location. After the error, iteration ends, `complete` is
false, and `problem` holds the error detail. A bad header fails at construction.
Check the trailer before treating a capture as complete. To preserve forward
records verbatim, write their Opaque values without interpreting them.

Explicit writer finish emits the trailer and flushes. Abandoning a writer leaves
an incomplete file. If validation rejects a record before its frame is written,
the writer can finish with an incomplete trailer containing the failure reason.
A frame write or flush failure is terminal. A successful flush is not a
power-loss durability promise: fsync, atomic replacement and media guarantees
are not supplied.
Streaming bounds working record/descriptor storage, not returned records,
caller-held objects, allocator overhead, OS buffers or CPU use. File errors
must be handled even when the source is local. Blocking filesystems remain a
liveness risk outside native MIDI isolation.
