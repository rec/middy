# translation

Translate between MIDI 1 and MIDI 2. Check the status before using the
result, especially when the destination has fewer bits of precision.
The translator cannot infer earlier bank, selector, routing or profile state.

- `TranslationStatus` Distinguish exact and quantized results from unsupported conversions or those needing more context.
- `Translation` Outcome of translating one message, including any resulting messages.
- `to_midi1` Translate to MIDI 1. MIDI 1 commands expand into their component messages. Enable loss explicitly to permit quantization.
- `to_midi2` Translate a MIDI 1 message, 14-bit ControlChange or banked ProgramChange to the specified UMP group. A ProgramChange with both bank bytes selects that bank. Without them, the receiver keeps its current bank.

```python
import middy as md

attack = md.NoteOn('C4', 90, channel=1)
result = md.translation.to_midi2(attack, group=1)
assert result.converted and result.messages[0].version == 2
```

- `scale_up` Expand an unsigned MIDI value with exact integer Min-Center-Max scaling from M2-115-U 1.0.2.
- `converted` Whether the translation produced a usable result.
- `status` Precision of the result or the obstacle to conversion.
- `Translation.group` Source group when translating to MIDI 1, or destination group when translating to MIDI 2. The group is reported even without a conversion.

## Rust API

- `Exact` The result preserves the musical value exactly.
- `Quantized` The destination requires a lower-resolution value.
- `Unsupported` No conversion is available for this message.
- `ProfileDependent` Conversion depends on the receiver's profile.
- `ContextRequired` Conversion requires additional stream state.

## Python arguments

- `argument.source_bits` Bit depth of the original value.
- `argument.destination_bits` Bit depth of the expanded value.
- `argument.value` Unsigned integer in the source range.
