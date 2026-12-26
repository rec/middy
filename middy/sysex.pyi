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
    """List known instrument models. Some support manual capture only."""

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
    """
