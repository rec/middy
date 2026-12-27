"""Construct and recognize universal System Exclusive messages for device
identification, master volume and master tuning.
"""

from . import events, messages, midi, testing
from .messages import SysEx

class IdentityReport:
    """Raw replies, ignored input count and final inquiry status."""
    @property
    def messages(self) -> list[SysEx]:
        """Messages in transmission order."""
    @property
    def status(self) -> str:
        """Outcome of the identity inquiry."""
    @property
    def uncertain_send(self) -> bool:
        """Whether a send may have reached the device without confirmation."""
    @property
    def ignored_events(self) -> int:
        """Input events that did not contribute to the reply."""
    @property
    def reason(self) -> str | None:
        """Explanation of the reported outcome."""

def identify(
    receiver: midi.Input | testing.Input,
    output: midi.Output | testing.Output,
    *,
    device_id: int = 127,
    timeout: float | str = 1.0,
    message_limit: int = 4096,
    byte_limit: int | str = 8_388_608,
    payload_limit: int | str = 1_048_576,
    cancel: events.Cancellation | None = None,
) -> IdentityReport:
    """Send one identity request and collect raw replies through the timeout.
    The connections stay open. Buffered input is discarded. Repeated replies
    are retained. The operation neither selects a device model nor retries.

    Use a dedicated input connected to the instrument's reply port.
    The default device ID requests identification from all devices.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        timeout
            Maximum wait in seconds or a time expression such as '500 ms'.
        message_limit
            Maximum number of messages to retain.
        byte_limit
            Byte budget for the operation.
        payload_limit
            Maximum size of one payload in bytes.
        cancel
            Pass a Cancellation object. Call its cancel() method to stop the
            operation.

    Returns

        An IdentityReport. Check the status and the number of replies
        before assuming which device responded.

    See also

        IdentityRequest, IdentityReply, decode
    """

class IdentityRequest(messages.Message):
    """Ask a device or all devices to identify themselves.

    >>> import middy as md

    >>> request = md.universal.IdentityRequest(device_id=127)
    >>> assert md.midi1.encode(request) == bytes.fromhex('F0 7E 7F 06 01 F7')

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
    """
    def __init__(self, *, device_id: int) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    def replace(
        self,
        *,
        device_id: int = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> IdentityRequest:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class IdentityReply(messages.Message):
    """Manufacturer, family, model and revision reported by a device.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        manufacturer
            Manufacturer identifier as one or three MIDI data bytes.
        family
            Device family code assigned by the manufacturer.
        model
            Model code within the device family.
        revision
            Four revision bytes supplied by the device.
    """
    def __init__(
        self,
        *,
        device_id: int,
        manufacturer: list[int] | tuple[int, ...],
        family: int,
        model: int,
        revision: list[int] | tuple[int, ...],
    ) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def manufacturer(self) -> tuple[int, ...]:
        """Manufacturer identifier as one or three MIDI data bytes."""
    @property
    def family(self) -> int:
        """Device family code assigned by the manufacturer."""
    @property
    def model(self) -> int:
        """Model code within the device family."""
    @property
    def revision(self) -> tuple[int, ...]:
        """Four revision bytes supplied by the device."""
    def replace(
        self,
        *,
        device_id: int = ...,
        manufacturer: list[int] | tuple[int, ...] = ...,
        family: int = ...,
        model: int = ...,
        revision: list[int] | tuple[int, ...] = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> IdentityReply:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class MasterVolume(messages.Message):
    """Set the device's master volume using a 14-bit value.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        value
            Fourteen-bit value carried by the command.
    """
    def __init__(self, *, device_id: int, value: int) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def value(self) -> int:
        """Fourteen-bit value carried by the command."""
    def replace(
        self,
        *,
        device_id: int = ...,
        value: int = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> MasterVolume:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class MasterFineTuning(messages.Message):
    """Set overall fine tuning with a 14-bit value centered at 8192.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        value
            Fourteen-bit value carried by the command.
    """
    def __init__(self, *, device_id: int, value: int) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def value(self) -> int:
        """Fourteen-bit value carried by the command."""
    def replace(
        self,
        *,
        device_id: int = ...,
        value: int = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> MasterFineTuning:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class MasterCoarseTuning(messages.Message):
    """Shift the device's tuning by whole semitones.

    Keyword arguments

        device_id
            Universal SysEx device address. Value 127 addresses all devices.
        semitones
            Signed coarse tuning offset in semitones.
    """
    def __init__(self, *, device_id: int, semitones: int | str) -> None: ...
    @property
    def device_id(self) -> int:
        """Universal SysEx device address. Value 127 addresses all devices."""
    @property
    def semitones(self) -> int:
        """Signed coarse tuning offset in semitones."""
    def replace(
        self,
        *,
        device_id: int = ...,
        semitones: int | str = ...,
        timestamp: events.Timestamp | None = ...,
        stream: str | None = ...,
        span: events.SourceSpan | None = ...,
        port: events.PortInfo | None = ...,
    ) -> MasterCoarseTuning:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

def decode(
    message: messages.SysEx,
) -> (
    IdentityRequest
    | IdentityReply
    | MasterVolume
    | MasterFineTuning
    | MasterCoarseTuning
    | None
):
    """Recognize a supported universal message in SysEx data."""
