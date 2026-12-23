"""Opaque instrument dump requests and capture."""

from . import events, midi, testing
from .messages import SysEx

class DumpReport:
    @property
    def model(self) -> str | None: ...
    @property
    def scope(self) -> str: ...
    @property
    def messages(self) -> list[SysEx]: ...
    @property
    def status(self) -> str: ...
    @property
    def complete(self) -> bool: ...
    @property
    def requests_sent(self) -> int: ...
    @property
    def uncertain_send(self) -> bool: ...
    @property
    def ignored_events(self) -> int: ...
    @property
    def wire_bytes(self) -> int: ...
    @property
    def reason(self) -> str | None: ...

def models() -> list[str]: ...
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
) -> DumpReport: ...
