"""Interpret controller changes and high-resolution velocity in stream
order. Use a separate interpreter for each source and reset it after loss.
"""

from enum import Enum

from . import events, messages
from .notes import Note

def normalize_pitch_bend(*, value: int) -> float:
    """Map MIDI 1 pitch bend from −8192 through 8191 onto −1 through 1 with
    zero at the center.

    >>> import middy as md

    >>> assert md.controls.normalize_pitch_bend(value=8191) == 1
    >>> assert md.controls.pitch_bend_from_normalized(value=-1) == -8192

    Keyword arguments

        value
            Signed MIDI 1 bend from −8192 to 8191.
    """

def pitch_bend_from_normalized(*, value: float) -> int:
    """Convert a normalized bend to a MIDI 1 pitch bend value. Ties round
    upward.

    Keyword arguments

        value
            Bend from −1 to 1, with 0 at the center.
    """

def pitch_bend_from_ratio(*, numerator: int, denominator: int) -> int:
    """Convert an exact normalized ratio with a positive denominator to a
    MIDI 1 pitch bend value. Ties round upward.

    Keyword arguments

        numerator
            Signed numerator of the normalized bend.
        denominator
            Positive denominator at least as large as the absolute
            numerator.
    """

class ControlObservation:
    """A controller value assembled from one or more changes."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def controller(self) -> int:
        """MIDI controller number."""
    @property
    def value(self) -> int:
        """Controller or parameter value at the reported resolution."""
    @property
    def resolution(self) -> int:
        """Number of bits used to represent the value."""
    @property
    def first_index(self) -> int:
        """Index of the first input contributing to this observation."""
    @property
    def last_index(self) -> int:
        """Index of the last input contributing to this observation."""

class ParameterObservation:
    """Data Entry applied to a selected parameter."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def family(self) -> ParameterFamily:
        """Parameter namespace selected on this channel."""
    @property
    def parameter(self) -> int:
        """Parameter number within the selected family."""
    @property
    def value(self) -> int:
        """Controller or parameter value at the reported resolution."""
    @property
    def resolution(self) -> int:
        """Number of bits used to represent the value."""
    @property
    def first_index(self) -> int:
        """Index of the first input contributing to this observation."""
    @property
    def last_index(self) -> int:
        """Index of the last input contributing to this observation."""

class ParameterState:
    """Last observed parameter components. Missing components remain unknown."""
    @property
    def coarse(self) -> int | None:
        """Most significant seven bits of the value, when known."""
    @property
    def fine(self) -> int | None:
        """Least significant seven bits of the value, when known."""

class ParameterStepObservation:
    """Relative change to the selected parameter."""
    @property
    def channel(self) -> int:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def family(self) -> ParameterFamily:
        """Parameter namespace selected on this channel."""
    @property
    def parameter(self) -> int:
        """Parameter number within the selected family."""
    @property
    def direction(self) -> StepDirection:
        """Requested direction of the parameter step."""
    @property
    def first_index(self) -> int:
        """Index of the first input contributing to this observation."""
    @property
    def last_index(self) -> int:
        """Index of the last input contributing to this observation."""

class Diagnostic:
    """Incomplete selection, missing data or reset encountered during
    interpretation.
    """
    @property
    def kind(self) -> DiagnosticKind:
        """Reason the interpreter emitted a diagnostic."""
    @property
    def channel(self) -> int | None:
        """MIDI channel from 1 to 16 when assigned."""
    @property
    def controller(self) -> int | None:
        """MIDI controller number."""
    @property
    def first_index(self) -> int:
        """Index of the first input contributing to this observation."""
    @property
    def last_index(self) -> int:
        """Index of the last input contributing to this observation."""

class ParameterFamily(Enum):
    """Registered (RPN) or nonregistered (NRPN) parameter namespace."""

    Rpn = ...
    Nrpn = ...

class StepDirection(Enum):
    """Increment or decrement a selected parameter."""

    Increment = ...
    Decrement = ...

class DiagnosticKind(Enum):
    """Classify the missing component or state transition."""

    MissingCoarse = ...
    MissingSelection = ...
    IncompleteSelection = ...
    SelectionInvalidated = ...
    StateReset = ...

class Controller(Enum):
    """Standardized controller identifiers with their MIDI wire numbers."""

    BankSelectMsb = ...
    Modulation = ...
    Breath = ...
    Foot = ...
    PortamentoTime = ...
    DataEntryMsb = ...
    ChannelVolume = ...
    Balance = ...
    Pan = ...
    Expression = ...
    EffectControl1 = ...
    EffectControl2 = ...
    BankSelectLsb = ...
    DataEntryLsb = ...
    Hold1 = ...
    Portamento = ...
    Sostenuto = ...
    SoftPedal = ...
    LegatoFootswitch = ...
    Hold2 = ...
    SoundVariation = ...
    FilterResonance = ...
    ReleaseTime = ...
    AttackTime = ...
    Brightness = ...
    DecayTime = ...
    VibratoRate = ...
    VibratoDepth = ...
    VibratoDelay = ...
    PortamentoControl = ...
    ReverbSend = ...
    ChorusSend = ...
    DataIncrement = ...
    DataDecrement = ...
    NrpnLsb = ...
    NrpnMsb = ...
    RpnLsb = ...
    RpnMsb = ...
    AllSoundOff = ...
    ResetAllControllers = ...
    LocalControl = ...
    AllNotesOff = ...
    OmniOff = ...
    OmniOn = ...
    MonoMode = ...
    PolyMode = ...
    @property
    def number(self) -> int:
        """Controller number as transmitted on the wire."""
    def message(self, *, channel: int, value: int) -> messages.ControlChange:
        """Build a Control Change using this controller number.

        Keyword arguments

            channel
                MIDI channel from 1 to 16 when assigned.
            value
                Controller or parameter value at the reported resolution.
        """

def pitch_bend_sensitivity(
    *, channel: int, semitones: int | str, cents: int | str
) -> messages.ParameterSet:
    """Set the pitch bend range in semitones and cents.

    >>> import middy as md

    >>> bend = md.controls.pitch_bend_sensitivity(channel=1, semitones=2, cents=0)
    >>> assert bend.parameter == 0 and bend.value == 256

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        semitones
            Whole semitones of bend range, from 0 to 127.
        cents
            Additional cents of bend range, from 0 to 127.
    """

def channel_fine_tuning(*, channel: int, value: int) -> messages.ParameterSet:
    """Set fine tuning for one channel using the registered parameter.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        value
            Signed adjustment from −8192 to 8191, with 0 at concert pitch.
    """

def channel_coarse_tuning(
    *, channel: int, semitones: int | str
) -> messages.ParameterSet:
    """Adjust one channel's tuning by whole semitones.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        semitones
            Signed tuning adjustment in whole semitones.
    """

def tuning_program(*, channel: int, program: int = 0) -> messages.ParameterSet:
    """Select a tuning program for the channel.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        program
            Tuning program number from 0 to 127.
    """

def tuning_bank(*, channel: int, bank: int) -> messages.ParameterSet:
    """Select a tuning bank for the channel.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        bank
            Tuning bank number from 0 to 127.
    """

def modulation_depth_range(*, channel: int, value: int) -> messages.ParameterSet:
    """Set the modulation depth range. GM2 uses units of 1/128 semitone.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        value
            Fourteen-bit range for the modulation depth.
    """

def all_sound_off(*, channel: int) -> messages.ControlChange:
    """Build CC 120 to silence the channel immediately.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
    """

def reset_all_controllers(*, channel: int) -> messages.ControlChange:
    """Build CC 121 to restore controller defaults.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
    """

def local_control(*, channel: int, enabled: bool) -> messages.ControlChange:
    """Enable or disable the local connection between keys and sound
    generation.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        enabled
            True to connect the keyboard to its local sound generator.
    """

def all_notes_off(*, channel: int) -> messages.ControlChange:
    """Request note releases on the channel. Sustain can keep voices
    sounding.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
    """

def omni_off(*, channel: int) -> messages.ControlChange:
    """Request that the receiver distinguish MIDI channels.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
    """

def omni_on(*, channel: int) -> messages.ControlChange:
    """Request reception on all MIDI channels.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
    """

def mono_mode(*, channel: int, channels: int) -> messages.ControlChange:
    """Select monophonic operation with the given channel count.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
        channels
            Number of channels from 1 to 16, or 0 for the receiver's voice
            count.
    """

def poly_mode(*, channel: int) -> messages.ControlChange:
    """Select polyphonic operation.

    Keyword arguments

        channel
            MIDI channel from 1 to 16 when assigned.
    """

class VelocityObservation:
    """Attack or release velocity with its observed bit depth."""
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
    def resolution(self) -> int:
        """Number of bits used to represent the value."""
    @property
    def note_on(self) -> bool:
        """Whether this observation represents an attack."""
    @property
    def zero_velocity_note_on(self) -> bool:
        """Whether a MIDI 1 Note On encoded a release with velocity zero."""

class ControlInterpreter:
    """Track controller pairs, parameter selection and Data Entry
    independently on each channel.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
    def __init__(self, *, group: int | None = None) -> None: ...
    def feed(self, item: events.InputItem) -> list[events.Observation]:
        """Process the next input in arrival order and return its observations."""
    def reset(self) -> None:
        """Discard accumulated state before processing a new stream."""
    def parameter_state(
        self, channel: int, family: ParameterFamily, parameter: int
    ) -> ParameterState | None:
        """Look up retained coarse and fine data for a parameter on one channel."""

class VelocityInterpreter:
    """Interpret velocity prefixes together with the following note message.

    Keyword arguments

        group
            UMP group from 1 to 16 when present. Ungrouped MIDI has no
            group.
    """
    def __init__(self, *, group: int | None = None) -> None: ...
    def feed(self, item: events.InputItem) -> list[events.Observation]:
        """Process the next input in arrival order and return its observations."""
    def reset(self) -> None:
        """Discard accumulated state before processing a new stream."""
