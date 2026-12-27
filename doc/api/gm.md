# gm

Look up General MIDI patches and percussion by name or MIDI number.
Program numbers run from 1 to 128, as in ProgramChange. The corresponding
wire values run from 0 to 127.
Opening a port never selects a mode or bank. GM1 programs have no
standardized bank address.

- `GmMode` Request GM1, GM2 or deactivation of General MIDI mode.
- `Program` Melodic patch with its instrument family and bank selection.
- `DrumKit` Drum kit identified by bank and program.
- `Percussion` Percussion instrument assigned to a MIDI note.
- `programs` List the melodic programs defined for the selected GM version.
- `program` Look up a melodic program, optionally selecting a bank variation.

```python
import middy as md

piano = md.gm.program(program=1)
change = md.ProgramChange(piano.program, channel=1)
assert md.midi1.encode(change) == bytes.fromhex('C0 00')
```

- `Program.program` Program Change number for this patch.
- `DrumKit.program` Program Change number for this kit.
- `find_programs` Search the melodic program names.
- `drum_kits` List the available GM drum kits.
- `find_drum_kits` Search the drum kit names.
- `percussion` Look up the percussion sound assigned to a note.

```python
import middy as md

kick = md.gm.percussion(note='C2')
assert kick.note == md.notes.C2
```

- `decode` Recognize a General MIDI System Exclusive message.
- `ControllerDestination` Assign a controller source to sound parameters.
- `KeyBasedControl` Apply control values to one key on a channel.
- `GlobalParameterControl` Address global effects through a slot path. IDs use big-endian base 128 and values use little-endian base 128. Byte tuples preserve all protocol widths.
- `reverb_parameter` Construct a reverb command for GM2 effect slot 257.
- `chorus_parameter` Construct a chorus command for GM2 effect slot 258.
- `name` General MIDI instrument or kit name.
- `family` Instrument family for this patch.
- `mode` Requested General MIDI mode.
- `entries` Parameter and value pairs in message order.
- `max_entries` Maximum number of entries for this message layout.
- `source` Controller source selected for assignment.
- `slot_path` Ordered effect slot identifiers.
- `parameter_width` Number of data bytes in each parameter identifier.
- `value_width` Number of data bytes in each parameter value.

## Rust API

- `Mode` Requested General MIDI operating mode.
- `Gm1` Enable General MIDI level 1.
- `Gm2` Enable General MIDI level 2.
- `Off` Disable General MIDI mode.
- `GM1_DRUM_CHANNEL` Channel reserved for GM1 percussion.
- `GM2_ON_SETTLING_NS` Settling time in nanoseconds after enabling GM2.
- `GmMessage` A recognized General MIDI command.
- `GmMode.new` Select a mode and the device to address.
- `ControllerDestination.new` Map a source to a bounded list of destination parameters.
- `KeyBasedControl.new` Validate controller assignments for a particular key and channel.
- `GlobalParameterControl.new` Validate the effect path and the width of every parameter and value.

## Python arguments

- `argument.version` General MIDI level, either 1 or 2.
- `argument.program` Program number from 1 to 128.
- `argument.value` Effect parameter value.
