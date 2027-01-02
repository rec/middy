# clip

Read and write MIDI Clip 1.0 files. The packet stream includes clock
and configuration messages explicitly.

- `Entry` One clip message with its sequence location and tick when known.
- `Reader` Iterate over clip entries in file order.

- `Reader.timed` Convert entries from a sequential source to timed input items. Select this view before reading entries.

<!-- python -->
Keep the reader open while using its view.

<!-- rust -->
Selecting the view takes ownership of the reader.

- `TimedMessages` Iterate over timed clip messages. Inspect the clock and origin before iteration and the completion status or failure afterward.
- `Writer` Write a clip from an ordered sequence of UMP messages.

```python
import middy as md

writer = md.clip.Writer('empty.clip')
writer.write(md.ump.DeltaClockstamp(ticks=0))
writer.write(md.ump.DeltaClockstampTicksPerQuarter(ticks=480))
writer.write(md.ump.DeltaClockstamp(ticks=0))
writer.write(md.ump.start_of_clip())
writer.write(md.ump.DeltaClockstamp(ticks=0))
writer.write(md.ump.end_of_clip())
writer.finish()
```

- `Timeline` Convert clip timing into timestamped input items, optionally including configuration.
- `in_sequence` Whether this message belongs to the clip sequence.
- `message` Message carried by the entry.
- `tick` Position in clip ticks when a position is defined.
- `write` Append one message, including any explicit timing or configuration packet.
- `feed` Advance the timeline by one entry and return the resulting input items.
- `Timeline.finish` End the timeline and return any remaining input items.

## Rust API

- `Timeline.new` Name the output stream and choose whether to include configuration messages.

## Python arguments

- `argument.Reader.preserve_unknown` Preserve unknown or undecodable complete UMP packets as opaque data, including in the timed view.
