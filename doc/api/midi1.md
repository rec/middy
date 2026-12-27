# midi1

Encode and decode MIDI 1 byte streams, including running status and
interleaved real-time messages. Standard MIDI Files have separate rules.
Use one decoder per independent source. The byte rules follow the MIDI
1.0 Detailed Specification 4.2.1, including Appendix A on running status.

```python
import middy as md

packet = md.midi1.encode(md.NoteOn("C4", 90, channel=1))
assert packet == bytes([0x90, 60, 90])
```

- `encode` Encode one primitive message without running-status compression. Channel messages need an assigned channel.

```python
import middy as md

attack = md.NoteOn('C4', velocity=90, channel=1)
assert md.midi1.encode(attack) == bytes.fromhex('90 3C 5A')
```

- `expand` Turn a compound command into the ordered messages needed on the wire.
- `Decoder` Decode successive byte chunks while retaining partial messages and running status.

Keep one decoder per input. A message can span calls to feed().
Call finish() at end of input to check for an incomplete message.

```python
import middy as md

decoder = md.midi1.Decoder()
assert decoder.feed(bytes.fromhex('90 3C')) == []
assert decoder.feed(bytes([90])) == [md.NoteOn('C4', 90, channel=1)]
```

- `Diagnostic` A stream problem with the byte offset where it was detected.
- `DiagnosticKind` Classify malformed, interrupted, oversized or incomplete messages.
- `sysex_limit` Maximum amount of SysEx data retained in bytes.
- `feed` Return messages and diagnostics in completion order. Real-time messages can precede a longer message that started earlier. Chunk boundaries have no significance. Result storage grows with this chunk.
- `finish` Report unfinished messages and clear running status. Oversized SysEx already reported is skipped. Further input retains the cumulative byte offset.
- `reset` Discard partial messages and running status after loss without resetting the byte offset or emitting messages.
- `kind` Category of the decoding problem.
- `offset` Byte position in the input stream.
- `byte` Offending byte, if the problem involves a particular byte.

## Rust API

- `DEFAULT_SYSEX_LIMIT` Default bound on retained System Exclusive bytes.
- `DecodeItem` A successfully decoded message or a diagnostic at an input offset.
- `Decoder.new` Start a decoder with a positive SysEx size limit.
- `Decoder.offset` Number of bytes consumed so far.
- `UnexpectedData` Data arrived with no current status.
- `UndefinedStatus` Status byte has no defined MIDI 1 meaning.
- `UnexpectedEnd` End of Exclusive arrived outside a SysEx message.
- `InterruptedMessage` A new status interrupted a partial message.
- `InterruptedSysEx` Another message interrupted a SysEx transfer.
- `SysExTooLarge` The SysEx payload exceeded the configured limit.
- `TruncatedMessage` Input ended before all required bytes arrived.
- `TruncatedSysEx` Input ended inside a SysEx transfer.
