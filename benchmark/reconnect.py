"""Measure idle replay through a disposable, named CoreMIDI destination."""

from statistics import median
from time import monotonic, sleep
from uuid import uuid4

from middy import messages, midi


def trial() -> tuple[float, float]:
    name = f"middy-reconnect-{uuid4().hex}"
    backend = midi.Backend.CoreMidi
    with midi.Output(backend=backend, port=name) as output:
        with midi.Input(backend=backend).create_virtual(name) as first:
            deadline = monotonic() + 3
            while output.recovery.reconnections == 0:
                if monotonic() > deadline:
                    raise TimeoutError("initial virtual port not found")
                sleep(0.001)
            assert output.send(messages.NoteOn(60)).sent_events == 1
            assert isinstance(first.receive(timeout=1), messages.NoteOn)
            removed = monotonic()
        while output.recovery.disconnections < 2:
            if monotonic() - removed > 3:
                raise TimeoutError("port removal not detected")
            sleep(0.001)
        detection = monotonic() - removed
        assert output.send(messages.ControlChange(7, 85)).buffered_events == 1
        start = monotonic()
        with midi.Input(backend=backend).create_virtual(name) as second:
            off = second.receive(timeout=2)
            event = second.receive(timeout=2)
            elapsed = monotonic() - start
            assert isinstance(off, messages.NoteOff) and int(off.note) == 60
            assert isinstance(event, messages.ControlChange)
            assert (event.controller, event.value) == (7, 85)
            assert output.recovery.replayed == output.recovery.recovery_sent == 1
    return detection * 1000, elapsed * 1000


if __name__ == "__main__":
    detection, replay = zip(*(trial() for _ in range(10)), strict=True)
    for label, times in (
        ("Close through detection", detection),
        ("Recreate through replay", replay),
    ):
        print(f"{label} median {median(times):.1f} ms, max {max(times):.1f} ms")
