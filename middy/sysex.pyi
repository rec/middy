"""Request and capture opaque System Exclusive dumps from instruments."""

from . import events, midi, testing
from .messages import SysEx

class DumpReport:
    """Captured SysEx messages and transfer results. Completion covers the
    requested scope only. It cannot verify the sender's identity or
    whether a restore will work.
    """
    @property
    def model(self) -> str | None:
        """Selected instrument model, when known."""
    @property
    def scope(self) -> str:
        """Portion of the instrument memory requested for capture."""
    @property
    def messages(self) -> list[SysEx]:
        """Messages in transmission order."""
    @property
    def status(self) -> str:
        """Outcome of the dump operation."""
    @property
    def complete(self) -> bool:
        """Whether processing reached a successful end."""
    @property
    def requests_sent(self) -> int:
        """Number of dump requests successfully sent."""
    @property
    def uncertain_send(self) -> bool:
        """Whether a send may have reached the device without confirmation."""
    @property
    def ignored_events(self) -> int:
        """Input events that did not contribute to the reply."""
    @property
    def wire_bytes(self) -> int:
        """Total size of the encoded messages in bytes."""
    @property
    def reason(self) -> str | None:
        """Explanation of the reported outcome."""

def models() -> list[str]:
    """List known instrument models. Some support manual capture only.

    >>> import middy as md

    >>> models = md.sysex.models()
    >>> assert all(isinstance(name, str) for name in models)
    """

def dump_sysex(
    receiver: midi.Input | testing.Input,
    output: midi.Output | testing.Output | None = None,
    *,
    model: str | None = None,
    scope: str = "all",
    device_id: int | None = None,
    timeout: float | str = 120.0,
    silence: float | str = 1.0,
    identity_timeout: float | str = 1.0,
    message_limit: int = 4096,
    byte_limit: int | str = 8_388_608,
    payload_limit: int | str = 1_048_576,
    cancel: events.Cancellation | None = None,
) -> DumpReport:
    """Request a dump or capture one triggered from the front panel without an
    output. Omit the model to discover exactly one supported identity using
    the output. An explicit model skips discovery and is required for manual
    capture.

    Connections stay open. Capture discards buffered events before reading.
    Manual capture cannot verify model identity or dump completeness.
    Do not receive concurrently on this input. Multiple identity replies
    never select a model. Inspect the result before saving a dump.

    Choose a model with models(). For a manual transfer, start capture
    before sending the dump from the instrument's front panel.

    Keyword arguments

        output
            Output used to request the dump. Omit for a transfer started on
            the instrument.
        model
            Selected instrument model, when known.
        scope
            Portion of the instrument memory requested for capture.
        device_id
            Device number to address. Omit to use the detected or model-
            specific default.
        timeout
            Maximum wait in seconds or a time expression such as '500 ms'.
        silence
            Quiet interval used to detect the end of incoming traffic.
        identity_timeout
            Time allowed for device identification within the overall
            timeout.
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

        A DumpReport. Check status and complete before saving messages
        with md.write(report.messages, 'backup.syx'). Manual dumps require
        independent verification.

    See also

        models, universal.identify, write
    """
