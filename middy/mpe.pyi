"""Use MIDI Polyphonic Expression to control individual voices on separate
member channels. The zone manager carries controls shared by the zone.
"""

from . import events, messages
from .notes import Note

class ZoneConfiguration(messages.Message):
    """Assign a number of member channels to the lower or upper zone manager.

    Keyword arguments

        manager_channel
            Zone manager on channel 1 or 16.
        members
            Number of member channels in the zone.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
    def __init__(
        self, *, manager_channel: int, members: int, group: int | None = None
    ) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def manager_channel(self) -> int:
        """Zone manager on channel 1 or 16."""
    @property
    def members(self) -> int:
        """Number of member channels in the zone."""
    def replace(
        self,
        *,
        manager_channel: int = ...,
        group: int | None = ...,
        members: int = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> ZoneConfiguration:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Voice:
    """A note allocated to a member channel. Keep its identifier to release
    it through the same allocator. Allocation sends no MIDI.
    """
    @property
    def id(self) -> int:
        """Identifier distinguishing this voice from other attacks on the same
        pitch.
        """
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def velocity(self) -> int:
        """Attack or release velocity in the message's native resolution."""
    @property
    def note_on(self) -> messages.NoteOn:
        """Attack message for the allocated channel."""

class Allocator:
    """Assign voices to available member channels and account for sustain.

    Release a voice by its ID. Two attacks on the same pitch can occupy
    different channels.

    >>> import middy as md

    >>> zone = md.mpe.ZoneConfiguration(manager_channel=1, members=2)
    >>> voices = md.mpe.Allocator(zone=zone)
    >>> voice = voices.allocate(note='C4', velocity=90)
    >>> release = voices.release(voice_id=voice.id, velocity=64)
    >>> assert release.channel == voice.channel

    Keyword arguments

        zone
            Zone configuration specifying the manager and its member
            channels.
    """
    def __init__(self, *, zone: ZoneConfiguration) -> None: ...
    def allocate(self, *, note: int | str | Note, velocity: int) -> Voice:
        """Reserve a member channel and return the voice and its attack.

        Keyword arguments

            note
                Pitch addressed by the message, with middle C at MIDI number 60.
            velocity
                Attack or release velocity in the message's native resolution.
        """
    def release(self, *, voice_id: int, velocity: int) -> messages.NoteOff:
        """Release the identified voice and return its Note Off message.

        Keyword arguments

            voice_id
                Identifier of the voice returned by allocate().
            velocity
                Attack or release velocity in the message's native resolution.
        """
    def set_sustain(self, *, enabled: bool) -> messages.ControlChange:
        """Update the allocator's sustain state and return the corresponding
        controller message.

        Keyword arguments

            enabled
                True to hold released voices until sustain is turned off.
        """
    def reset(self) -> None:
        """Forget local assignments after loss or reconfiguration. This does not
        silence a device.
        """

class NoteState:
    """Held and sustained note counts for a pitch."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def held(self) -> int:
        """Attacks still awaiting release."""
    @property
    def sustained(self) -> int:
        """Released notes retained by sustain."""

class ChannelState:
    """Notes and expressive controls observed on a member channel."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def notes(self) -> list[NoteState]:
        """Note counts for the selected member channel."""
    @property
    def pitch_bend(self) -> int | None:
        """Last pitch bend observed on the member channel."""
    @property
    def pressure(self) -> int | None:
        """Aftertouch value in the message's native resolution."""
    @property
    def timbre(self) -> int | None:
        """Last timbre value observed on controller 74."""
    @property
    def sustain(self) -> bool | None:
        """Whether the sustain pedal is down, when known."""
    @property
    def ambiguous(self) -> bool:
        """Whether expression cannot be attributed to a unique note."""

class Tracker:
    """Interpret incoming zone traffic and retain per-channel expression.

    Keyword arguments

        zone
            Zone configuration specifying the manager and its member
            channels.
        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
    def __init__(
        self, *, zone: ZoneConfiguration, group: int | None = None
    ) -> None: ...
    def feed(self, item: events.InputItem) -> list[events.Observation]:
        """Process the next input in arrival order and return its observations."""
    def reset(self) -> None:
        """Discard accumulated state before processing a new stream."""
    def snapshot(self, *, channel: int) -> ChannelState:
        """Read the current expression and notes on one channel.

        Keyword arguments

            channel
                MIDI channel from 1 to 16 when assigned.
        """
    def configure(self, *, zone: ZoneConfiguration) -> None:
        """Apply a new zone configuration to the tracker.

        Keyword arguments

            zone
                Zone configuration specifying the manager and its member
                channels.
        """
