# mpe

Use MIDI Polyphonic Expression to control individual voices on separate
member channels. The zone manager carries controls shared by the zone.

- `ZoneConfiguration` Assign a number of member channels to the lower or upper zone manager.
- `Voice` A note allocated to a member channel. Keep its identifier to release it through the same allocator. Allocation sends no MIDI.
- `Allocator.reset` Forget local assignments after loss or reconfiguration. This does not silence a device.
- `Allocator` Assign voices to available member channels and account for sustain.

Release a voice by its ID. Two attacks on the same pitch can occupy
different channels.

```python
import middy as md

zone = md.mpe.ZoneConfiguration(manager_channel=1, members=2)
voices = md.mpe.Allocator(zone=zone)
voice = voices.allocate(note='C4', velocity=90)
release = voices.release(voice_id=voice.id, velocity=64)
assert release.channel == voice.channel
```

- `NoteState` Held and sustained note counts for a pitch.
- `ChannelState` Notes and expressive controls observed on a member channel.
- `Tracker` Interpret incoming zone traffic and retain per-channel expression.
- `manager_channel` Zone manager on channel 1 or 16.
- `members` Number of member channels in the zone.
- `id` Identifier distinguishing this voice from other attacks on the same pitch.
- `note_on` Attack message for the allocated channel.
- `allocate` Reserve a member channel and return the voice and its attack.
- `release` Release the identified voice and return its Note Off message.
- `set_sustain` Update the allocator's sustain state and return the corresponding controller message.
- `held` Attacks still awaiting release.
- `sustained` Released notes retained by sustain.
- `notes` Note counts for the selected member channel.
- `pitch_bend` Last pitch bend observed on the member channel.
- `timbre` Last timbre value observed on controller 74.
- `sustain` Whether the sustain pedal is down, when known.
- `ambiguous` Whether expression cannot be attributed to a unique note.
- `configure` Apply a new zone configuration to the tracker.
- `snapshot` Read the current expression and notes on one channel.

## Rust API

- `ZoneConfiguration.new` Check the zone manager and number of member channels.
- `Allocator.new` Begin with all member channels available.
- `Tracker.new` Select a zone and optional UMP group to observe.

## Python arguments

- `argument.zone` Zone configuration specifying the manager and its member channels.
- `argument.voice_id` Identifier of the voice returned by allocate().
- `argument.enabled` True to hold released voices until sustain is turned off.
