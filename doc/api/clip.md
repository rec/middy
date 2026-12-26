# clip

Read and write MIDI Clip 1.0 files. The packet stream includes clock
and configuration messages explicitly.

- `Entry` One clip message with its sequence location and tick when known.
- `Reader` Iterate over clip entries in file order.
- `Writer` Write a clip from an ordered sequence of UMP messages.
- `Timeline` Convert clip timing into timestamped input items, optionally including configuration.
- `in_sequence` Whether this message belongs to the clip sequence.
- `message` Message carried by the entry.
- `tick` Position in clip ticks when a position is defined.
- `write` Append one message, including any explicit timing or configuration packet.
- `feed` Advance the timeline by one entry and return the resulting input items.
- `Timeline.finish` End the timeline and return any remaining input items.

## Rust API

- `Timeline.new` Name the output stream and choose whether to include configuration messages.
