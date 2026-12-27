# controls

Interpret controller changes and high-resolution velocity in stream
order. Use a separate interpreter for each source and reset it after loss.

## Control observations

- `ControlObservation` A controller value assembled from one or more changes.
- `ParameterObservation` Data Entry applied to a selected parameter.
- `ParameterState` Last observed parameter components. Missing components remain unknown.
- `ParameterStepObservation` Relative change to the selected parameter.
- `Diagnostic` Incomplete selection, missing data or reset encountered during interpretation.
- `ParameterFamily` Registered (RPN) or nonregistered (NRPN) parameter namespace.
- `StepDirection` Increment or decrement a selected parameter.
- `DiagnosticKind` Classify the missing component or state transition.
- `Controller` Standardized controller identifiers with their MIDI wire numbers.
- `VelocityObservation` Attack or release velocity with its observed bit depth.
- `ControlInterpreter` Track controller pairs, parameter selection and Data Entry independently on each channel.
- `VelocityInterpreter` Interpret velocity prefixes together with the following note message.
- `direction` Requested direction of the parameter step.
- `family` Parameter namespace selected on this channel.
- `kind` Reason the interpreter emitted a diagnostic.
- `message` Build a Control Change using this controller number.
- `note_on` Whether this observation represents an attack.
- `number` Controller number as transmitted on the wire.
- `parameter_state` Look up retained coarse and fine data for a parameter on one channel.
- `value` Controller or parameter value at the reported resolution.
- `zero_velocity_note_on` Whether a MIDI 1 Note On encoded a release with velocity zero.

## Pitch and parameter commands

- `normalize_pitch_bend` Map MIDI 1 pitch bend from −8192 through 8191 onto −1 through 1 with zero at the center.

```python
import middy as md

assert md.controls.normalize_pitch_bend(value=8191) == 1
assert md.controls.pitch_bend_from_normalized(value=-1) == -8192
```

- `pitch_bend_from_normalized` Convert a normalized bend to a MIDI 1 pitch bend value. Ties round upward.
- `pitch_bend_from_ratio` Convert an exact normalized ratio with a positive denominator to a MIDI 1 pitch bend value. Ties round upward.
- `pitch_bend_sensitivity` Set the pitch bend range in semitones and cents.

```python
import middy as md

bend = md.controls.pitch_bend_sensitivity(channel=1, semitones=2, cents=0)
assert bend.parameter == 0 and bend.value == 256
```

- `channel_fine_tuning` Set fine tuning for one channel using the registered parameter.
- `channel_coarse_tuning` Adjust one channel's tuning by whole semitones.
- `tuning_program` Select a tuning program for the channel.
- `tuning_bank` Select a tuning bank for the channel.
- `modulation_depth_range` Set the modulation depth range. GM2 uses units of 1/128 semitone.

## Channel mode commands

- `all_sound_off` Build CC 120 to silence the channel immediately.
- `reset_all_controllers` Build CC 121 to restore controller defaults.
- `local_control` Enable or disable the local connection between keys and sound generation.
- `all_notes_off` Request note releases on the channel. Sustain can keep voices sounding.
- `omni_off` Request that the receiver distinguish MIDI channels.
- `omni_on` Request reception on all MIDI channels.
- `mono_mode` Select monophonic operation with the given channel count.
- `poly_mode` Select polyphonic operation.

## Rust API

- `Rpn` Registered parameter selected with controllers 101 and 100.
- `Nrpn` Nonregistered parameter selected with controllers 99 and 98.
- `Increment` Increase the selected parameter.
- `Decrement` Decrease the selected parameter.
- `MissingCoarse` A fine component arrived without a known coarse component.
- `MissingSelection` Data Entry arrived without an active parameter selection.
- `IncompleteSelection` Only part of a parameter number is known.
- `SelectionInvalidated` The previous parameter selection can no longer be used.
- `StateReset` Previously accumulated controller state was cleared.
- `Observation` Result of interpreting one controller transition.
- `Control` An absolute controller value.
- `Parameter` Data applied to a selected parameter.
- `Step` A relative parameter change.
- `ControlInterpreter.new` Start with no known controller values in the selected group.
- `VelocityInterpreter.new` Start with no pending velocity prefix in the selected group.
- `BankSelectMsb` High seven bits of the bank to use on the next program change.
- `BankSelectLsb` Low seven bits of the pending bank.
- `Modulation` Modulation wheel or lever.
- `Breath` Breath controller.
- `Foot` Continuous foot controller.
- `PortamentoTime` Glide duration between notes.
- `DataEntryMsb` Coarse value for the selected parameter.
- `DataEntryLsb` Fine value for the selected parameter.
- `ChannelVolume` Main level for the channel.
- `Balance` Relative left and right level.
- `Pan` Position in the stereo field.
- `Expression` Performance level relative to channel volume.
- `EffectControl1` First general effect control.
- `EffectControl2` Second general effect control.
- `Hold1` Damper or sustain pedal.
- `Portamento` Switch glide between notes on or off.
- `Sostenuto` Sustain the notes held when the pedal was engaged.
- `SoftPedal` Soft pedal switch.
- `LegatoFootswitch` Select connected articulation.
- `Hold2` Secondary hold switch.
- `SoundVariation` Variation of the selected sound.
- `FilterResonance` Resonance or harmonic intensity.
- `ReleaseTime` Envelope release duration.
- `AttackTime` Envelope attack duration.
- `Brightness` Timbre or filter brightness.
- `DecayTime` Envelope decay duration.
- `VibratoRate` Vibrato speed.
- `VibratoDepth` Vibrato amount.
- `VibratoDelay` Delay before vibrato begins.
- `PortamentoControl` Starting note for a glide.
- `ReverbSend` Level sent to the reverb effect.
- `ChorusSend` Level sent to the chorus effect.
- `DataIncrement` Increase the selected RPN or NRPN.
- `DataDecrement` Decrease the selected RPN or NRPN.
- `NrpnLsb` Low seven bits of the nonregistered parameter number.
- `NrpnMsb` High seven bits of the nonregistered parameter number.
- `RpnLsb` Low seven bits of the registered parameter number.
- `RpnMsb` High seven bits of the registered parameter number.
- `AllSoundOff` Silence all voices on the channel immediately.
- `ResetAllControllers` Restore controller defaults.
- `LocalControl` Connect or disconnect the instrument's local controls.
- `AllNotesOff` Release notes on this channel.
- `OmniOff` Respect incoming channel addresses.
- `OmniOn` Receive on all channels.
- `MonoMode` Request monophonic operation.
- `PolyMode` Request polyphonic operation.

## Python arguments

- `argument.numerator` Signed numerator of the normalized bend.
- `argument.denominator` Positive denominator at least as large as the absolute numerator.
- `argument.pitch_bend_sensitivity.semitones` Whole semitones of bend range, from 0 to 127.
- `argument.channel_coarse_tuning.semitones` Signed tuning adjustment in whole semitones.
- `argument.cents` Additional cents of bend range, from 0 to 127.
- `argument.program` Tuning program number from 0 to 127.
- `argument.bank` Tuning bank number from 0 to 127.
- `argument.enabled` True to connect the keyboard to its local sound generator.
- `argument.channels` Number of channels from 1 to 16, or 0 for the receiver's voice count.
- `argument.normalize_pitch_bend.value` Signed MIDI 1 bend from −8192 to 8191.
- `argument.pitch_bend_from_normalized.value` Bend from −1 to 1, with 0 at the center.
- `argument.channel_fine_tuning.value` Signed adjustment from −8192 to 8191, with 0 at concert pitch.
- `argument.modulation_depth_range.value` Fourteen-bit range for the modulation depth.
