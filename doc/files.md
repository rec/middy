# Play and transpose a MIDI file

Use `timed()` to play tracks together at the tempo stored in the file.
The stream name identifies this performance.

```python
import middy as md

with md.Reader('song.mid') as song:
    md.Output().send(song.timed(stream='song'))
```

## Save a copy one octave higher

Read the original file directly to keep its tracks and tempo changes.
Skip channel 10 so General MIDI drums still play the same sounds.

```python
import middy as md

with md.Writer('song-up.mid') as writer:
    for m in md.Reader('song.mid'):
        # Some messages don't have a channel!
        if getattr(m, 'channel', 10) != 10:
            m = m.transpose(12)  # '1 octave' works too
        writer.write(m)
```

## Check data before writing

For a MIDI 2.0 packet, the first word tells you how many words to read.
For a Standard MIDI File, check a tempo event's data before inserting it.

```python
import middy as md

print(md.ump.word_count(0x40903C00))  # Two 32-bit words in this UMP packet.
md.smf.validate_meta(81, b'\x07\xa1\x20')  # Valid tempo: 500,000 microseconds/beat.
```

## Feed a MIDI Clip timeline directly

For packets already in memory, construct entries with `clip.Entry` in Python
or `clip::Entry::new` in Rust. Supply the packet, its absolute clip tick and
whether the packet is in the performance sequence. Profile tags before the
clip clock have no tick. The start and end markers are in the sequence.
Feed entries in order to `clip.Timeline` or `clip::Timeline` to obtain
timestamped performance messages.

Structured SysEx messages such as those returned by `gm.reverb_parameter` in
Python and `gm::reverb_parameter` in Rust can be sent in a timed sequence or
passed to the unified file writer. SYX files store their wire bytes and omit
timing. Middy archives preserve their timestamps and store the messages as SysEx.
