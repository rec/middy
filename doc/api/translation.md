# translation

Translate between MIDI 1 and MIDI 2. Check the status before using the
result, especially when the destination has fewer bits of precision.
The translator cannot infer earlier bank, selector, routing or profile state.

- `TranslationStatus` Distinguish exact and quantized results from unsupported conversions or those needing more context.
- `Translation` Outcome of translating one message, including any resulting messages.
- `to_midi1` Translate to MIDI 1. Enable loss explicitly to permit quantization.
- `to_midi2` Translate to MIDI 2 in the specified UMP group.
- `scale_up` Expand an unsigned MIDI value with exact integer Min-Center-Max scaling from M2-115-U 1.0.2.
- `converted` Whether the translation produced a usable result.
- `status` Precision of the result or the obstacle to conversion.

## Rust API

- `Exact` The result preserves the musical value exactly.
- `Quantized` The destination requires a lower-resolution value.
- `Unsupported` No conversion is available for this message.
- `ProfileDependent` Conversion depends on the receiver's profile.
- `ContextRequired` Conversion requires additional stream state.
