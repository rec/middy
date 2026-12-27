# state

Reconstruct the last observed MIDI state from an ordered input stream.
Keep a tracker per source. A missing value means there is no retained
observation for that address.

## Scope and retention

- `Retention` Choose full history of current values or the minimum state needed for interpretation.
- `Category` Group controls, performance, notes and system data for retention decisions.
- `Scope` Distinguish state by UMP group and MIDI protocol version.
- `RetentionOptions` Default retention policy and overrides for individual categories.
- `effective` Resolve the retention policy for the selected category.
- `scope` Group and protocol version of this observation.
- `Snapshot` Copy of the state retained across all observed addresses.
- `Tracker` Feed messages and diagnostics in arrival order, then inspect one address or take a snapshot.

```python
import middy as md

tracker = md.state.Tracker()
tracker.feed(md.NoteOn('C4', channel=1))
note = tracker.note_state(md.state.Scope(), 1, 'C4')
assert note.held
```

- `Tracker.feed` Update the tracked state with one message or diagnostic. Return observations produced by the enabled interpreters.
- `poll` Check for timed state changes, including timecode loss of lock.
- `set_timecode_timeout` Set how long the tracker waits for further timecode input.
- `configure_mpe` Apply a zone configuration for per-note expression tracking.

## Controller and program state

- `ControllerState` Observed components of a channel controller value.
- `CachedParameter` Retained value of a registered or nonregistered parameter.
- `SelectionState` Current parameter family and last RPN and NRPN selections.
- `ProgramState` Program and bank in use, plus bank changes awaiting a Program Change.
- `active` Currently selected parameter family, if known.
- `family` Registered or nonregistered parameter namespace.
- `components` Coarse and fine Data Entry components for a MIDI 1 parameter.
- `native` Native MIDI 2 value, when observed.
- `rpn` Most recently observed registered parameter selection.
- `nrpn` Most recently observed nonregistered parameter selection.
- `pending_lsb` Bank low byte awaiting a program change.
- `pending_msb` Bank high byte awaiting a program change.
- `program` Selected program number.
- `controllers` Retained controller values across channels.
- `parameters` Retained parameter values across channels.
- `selections` Parameter selections for the observed channels.
- `programs` Program and bank selections for the observed channels.
- `controller_state` Look up one controller by scope, channel and number.
- `parameter_state` Look up one parameter by scope, channel, family and number.
- `selection_state` Read the last parameter selection for a channel.
- `program_state` Read the active program and pending bank changes for a channel.

## Notes and performance

- `PerformanceState` Channel-wide expression values such as pitch bend and pressure.
- `NoteState` Held count and last observed expression for one note address.
- `held` Whether the key is held, when known.
- `velocity_resolution` Bit depth of the retained velocity.
- `pitch_bend` Most recent bend value at this address.
- `registered` Registered per-note controller values by index.
- `assignable` Assignable per-note controller values by index.
- `performance` Channel-wide expression retained in the snapshot.
- `notes` Retained note observations by address.
- `mpe` MPE member channel states paired with their groups.
- `note_state` Read the retained state of one pitch on a channel.
- `performance_state` Read channel-wide expression for the supplied scope.
- `mpe_state` Read a member channel's MPE state for the selected group.

## System and tuning state

- `SystemState` Transport, timecode, master volume and master tuning for one scope.
- `TuningState` Pitches or scale offsets associated with one device and tuning program.
- `ChannelTuningState` Scale offsets applied to one channel of a device.
- `running` Whether playback is running according to observed transport messages.
- `song` Last selected song number.
- `position` Last observed song position in six-clock units.
- `timecode` Most recent assembled timecode observation.
- `master_volume` Master volume values by device identifier.
- `master_fine_tuning` Fine tuning values by device identifier.
- `master_coarse_tuning` Coarse tuning offsets by device identifier.
- `device` SysEx device address associated with the tuning.
- `bank` Tuning bank, absent for unbanked tuning messages.
- `TuningState.notes` Key assignments indexed by MIDI note number.
- `offsets` Scale adjustments repeated in each octave.
- `system` System observations for the tracked scopes.
- `tuning` Retained tuning programs across devices.
- `channel_tuning` Channel-specific scale adjustments.
- `system_state` Read system observations for a group and protocol version.
- `tuning_state` Look up a device's tuning program in the selected group and bank.
- `channel_tuning_state` Read a device's scale adjustments for a channel.

## Rust API

- `Full` Retain all supported observations in this category.
- `Minimum` Keep only the state required for ongoing interpretation.
- `Controls` Controller and parameter selection data.
- `Performance` Channel expression and performance values.
- `Notes` Per-note activity and expression.
- `System` Transport, timecode and device-wide controls.
- `default` Retention used for categories without overrides.
- `categories` Explicit policy overrides indexed by category.
- `Scope.new` Check the group and MIDI protocol version together.
- `Tracker.new` Initialize state tracking with the selected retention policy.

## Python arguments

- `argument.options` Choose which categories of state the tracker retains.
- `argument.timecode_timeout` Time to wait for another timecode fragment, in seconds or as a time expression.
