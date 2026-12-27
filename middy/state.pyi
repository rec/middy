"""Reconstruct the last observed MIDI state from an ordered input stream.
Keep a tracker per source. A missing value means there is no retained
observation for that address.
"""

from enum import Enum

from . import controls, events, mpe, tuning
from .mpe import ChannelState
from .notes import Note
from .timecode import TimecodeObservation

class Retention(Enum):
    """Choose full history of current values or the minimum state needed for
    interpretation.
    """

    Full = ...
    Minimum = ...

class Category(Enum):
    """Group controls, performance, notes and system data for retention
    decisions.
    """

    Controls = ...
    Performance = ...
    Notes = ...
    System = ...

class Scope:
    """Distinguish state by UMP group and MIDI protocol version.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
        version
            MIDI protocol version, either 1 or 2.
    """
    def __init__(self, *, group: int | None = None, version: int = 1) -> None: ...
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def version(self) -> int:
        """MIDI protocol version, either 1 or 2."""

class RetentionOptions:
    """Default retention policy and overrides for individual categories.

    Keyword arguments

        default
            Retention used for categories without overrides.
        categories
            Explicit policy overrides indexed by category.
    """
    def __init__(
        self,
        *,
        default: Retention = Retention.Full,
        categories: dict[Category, Retention] | None = None,
    ) -> None: ...
    def effective(self, category: Category) -> Retention:
        """Resolve the retention policy for the selected category."""

class ControllerState:
    """Observed components of a channel controller value."""
    @property
    def scope(self) -> Scope:
        """Group and protocol version of this observation."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def controller(self) -> int:
        """MIDI controller number."""
    @property
    def coarse(self) -> int | None:
        """Most significant seven bits of the value, when known."""
    @property
    def fine(self) -> int | None:
        """Least significant seven bits of the value, when known."""
    @property
    def native(self) -> int | None:
        """Native MIDI 2 value, when observed."""

class CachedParameter:
    """Retained value of a registered or nonregistered parameter."""
    @property
    def scope(self) -> Scope:
        """Group and protocol version of this observation."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def family(self) -> controls.ParameterFamily:
        """Registered or nonregistered parameter namespace."""
    @property
    def parameter(self) -> int:
        """Parameter number within the selected family."""
    @property
    def components(self) -> controls.ParameterState | None:
        """Coarse and fine Data Entry components for a MIDI 1 parameter."""
    @property
    def native(self) -> int | None:
        """Native MIDI 2 value, when observed."""

class SelectionState:
    """Current parameter family and last RPN and NRPN selections."""
    @property
    def scope(self) -> Scope:
        """Group and protocol version of this observation."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def active(self) -> controls.ParameterFamily | None:
        """Currently selected parameter family, if known."""
    @property
    def rpn(self) -> controls.ParameterState:
        """Most recently observed registered parameter selection."""
    @property
    def nrpn(self) -> controls.ParameterState:
        """Most recently observed nonregistered parameter selection."""

class ProgramState:
    """Program and bank in use, plus bank changes awaiting a Program Change."""
    @property
    def scope(self) -> Scope:
        """Group and protocol version of this observation."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def program(self) -> int | None:
        """Selected program number."""
    @property
    def pending_msb(self) -> int | None:
        """Bank high byte awaiting a program change."""
    @property
    def pending_lsb(self) -> int | None:
        """Bank low byte awaiting a program change."""
    @property
    def bank_msb(self) -> int | None:
        """Most significant seven bits of the bank selection."""
    @property
    def bank_lsb(self) -> int | None:
        """Least significant seven bits of the bank selection."""

class PerformanceState:
    """Channel-wide expression values such as pitch bend and pressure."""
    @property
    def scope(self) -> Scope:
        """Group and protocol version of this observation."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def pitch_bend(self) -> int | None:
        """Most recent bend value at this address."""
    @property
    def pressure(self) -> int | None:
        """Aftertouch value in the message's native resolution."""

class NoteState:
    """Held count and last observed expression for one note address."""
    @property
    def scope(self) -> Scope:
        """Group and protocol version of this observation."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def note(self) -> Note:
        """Pitch addressed by the message, with middle C at MIDI number 60."""
    @property
    def held(self) -> bool | None:
        """Whether the key is held, when known."""
    @property
    def velocity(self) -> int | None:
        """Attack or release velocity in the message's native resolution."""
    @property
    def velocity_resolution(self) -> int | None:
        """Bit depth of the retained velocity."""
    @property
    def pressure(self) -> int | None:
        """Aftertouch value in the message's native resolution."""
    @property
    def pitch_bend(self) -> int | None:
        """Most recent bend value at this address."""
    @property
    def registered(self) -> dict[int, int]:
        """Registered per-note controller values by index."""
    @property
    def assignable(self) -> dict[int, int]:
        """Assignable per-note controller values by index."""

class SystemState:
    """Transport, timecode, master volume and master tuning for one scope."""
    @property
    def scope(self) -> Scope:
        """Group and protocol version of this observation."""
    @property
    def running(self) -> bool | None:
        """Whether playback is running according to observed transport messages."""
    @property
    def song(self) -> int | None:
        """Last selected song number."""
    @property
    def position(self) -> int | None:
        """Last observed song position in six-clock units."""
    @property
    def timecode(self) -> TimecodeObservation | None:
        """Most recent assembled timecode observation."""
    @property
    def master_volume(self) -> dict[int, int]:
        """Master volume values by device identifier."""
    @property
    def master_fine_tuning(self) -> dict[int, int]:
        """Fine tuning values by device identifier."""
    @property
    def master_coarse_tuning(self) -> dict[int, int]:
        """Coarse tuning offsets by device identifier."""

class TuningState:
    """Pitches or scale offsets associated with one device and tuning
    program.
    """
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def device(self) -> int:
        """SysEx device address associated with the tuning."""
    @property
    def bank(self) -> int | None:
        """Tuning bank, absent for unbanked tuning messages."""
    @property
    def program(self) -> int:
        """Selected program number."""
    @property
    def notes(self) -> dict[int, tuning.Pitch | tuning.NoChange]:
        """Key assignments indexed by MIDI note number."""
    @property
    def offsets(self) -> tuning.ScaleOffsets | None:
        """Scale adjustments repeated in each octave."""

class ChannelTuningState:
    """Scale offsets applied to one channel of a device."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def device(self) -> int:
        """SysEx device address associated with the tuning."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def offsets(self) -> tuning.ScaleOffsets:
        """Scale adjustments repeated in each octave."""

class Snapshot:
    """Copy of the state retained across all observed addresses."""
    @property
    def controllers(self) -> tuple[ControllerState, ...]:
        """Retained controller values across channels."""
    @property
    def parameters(self) -> tuple[CachedParameter, ...]:
        """Retained parameter values across channels."""
    @property
    def selections(self) -> tuple[SelectionState, ...]:
        """Parameter selections for the observed channels."""
    @property
    def programs(self) -> tuple[ProgramState, ...]:
        """Program and bank selections for the observed channels."""
    @property
    def performance(self) -> tuple[PerformanceState, ...]:
        """Channel-wide expression retained in the snapshot."""
    @property
    def notes(self) -> tuple[NoteState, ...]:
        """Retained note observations by address."""
    @property
    def system(self) -> tuple[SystemState, ...]:
        """System observations for the tracked scopes."""
    @property
    def tuning(self) -> tuple[TuningState, ...]:
        """Retained tuning programs across devices."""
    @property
    def channel_tuning(self) -> tuple[ChannelTuningState, ...]:
        """Channel-specific scale adjustments."""
    @property
    def mpe(self) -> tuple[tuple[int | None, ChannelState], ...]:
        """MPE member channel states paired with their groups."""

class Tracker:
    """Feed messages and diagnostics in arrival order, then inspect one
    address or take a snapshot.

    >>> import middy as md

    >>> tracker = md.state.Tracker()
    >>> tracker.feed(md.NoteOn('C4', channel=1))
    >>> note = tracker.note_state(md.state.Scope(), 1, 'C4')
    >>> assert note.held

    Keyword arguments

        options
            Choose which categories of state the tracker retains.
        timecode_timeout
            Time to wait for another timecode fragment, in seconds or as a
            time expression.
    """
    def __init__(
        self,
        *,
        options: RetentionOptions | None = None,
        timecode_timeout: float | str = 1.0,
    ) -> None: ...
    def feed(
        self,
        item: events.InputItem,
        *,
        now_ns: int | str | None = None,
    ) -> list[events.Observation]:
        """Update the tracked state with one message or diagnostic. Return
        observations produced by the enabled interpreters.

        Keyword arguments

            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
        """
    def poll(self, *, now_ns: int | str | None = None) -> list[events.Observation]:
        """Check for timed state changes, including timecode loss of lock.

        Keyword arguments

            now_ns
                Current time in nanoseconds from the same monotonic clock on
                each call.
        """
    def reset(self) -> None:
        """Discard accumulated state before processing a new stream."""
    def set_timecode_timeout(self, timeout: float | str) -> None:
        """Set how long the tracker waits for further timecode input."""
    def configure_mpe(self, zone: mpe.ZoneConfiguration) -> None:
        """Apply a zone configuration for per-note expression tracking."""
    def effective(self, category: Category) -> Retention:
        """Resolve the retention policy for the selected category."""
    def snapshot(self) -> Snapshot:
        """Return the current observations without clearing them."""
    def parameter_state(
        self,
        scope: Scope,
        channel: int,
        family: controls.ParameterFamily,
        parameter: int,
    ) -> CachedParameter | None:
        """Look up one parameter by scope, channel, family and number."""
    def controller_state(
        self, scope: Scope, channel: int, controller: int
    ) -> ControllerState | None:
        """Look up one controller by scope, channel and number."""
    def selection_state(self, scope: Scope, channel: int) -> SelectionState | None:
        """Read the last parameter selection for a channel."""
    def note_state(
        self, scope: Scope, channel: int, note: int | str | Note
    ) -> NoteState | None:
        """Read the retained state of one pitch on a channel."""
    def program_state(self, scope: Scope, channel: int) -> ProgramState | None:
        """Read the active program and pending bank changes for a channel."""
    def performance_state(self, scope: Scope, channel: int) -> PerformanceState | None:
        """Read channel-wide expression for the supplied scope."""
    def system_state(self, scope: Scope) -> SystemState | None:
        """Read system observations for a group and protocol version."""
    def mpe_state(self, group: int | None, channel: int) -> mpe.ChannelState | None:
        """Read a member channel's MPE state for the selected group."""
    def channel_tuning_state(
        self, group: int | None, device: int, channel: int
    ) -> ChannelTuningState | None:
        """Read a device's scale adjustments for a channel."""
    def tuning_state(
        self, group: int | None, device: int, bank: int | None, program: int
    ) -> TuningState | None:
        """Look up a device's tuning program in the selected group and bank."""
