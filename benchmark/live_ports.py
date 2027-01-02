"""Open exact benchmark-owned endpoints and adapt the three Python APIs."""

from collections.abc import Callable, Iterable
from contextlib import ExitStack
from os import getenv
from time import monotonic_ns
from typing import Protocol, cast

import mido
import rtmidi
from middy import events, messages, midi, midi1

from live_instrument import Arrival

type Output = midi.Output | mido.ports.BaseOutput | _RawOutput
type Send = Callable[..., object]
type Callback = Callable[[int, object], None]


class _RawOutput(Protocol):
    def get_ports(self) -> list[str]: ...
    def open_port(self, port: int) -> None: ...
    def close_port(self) -> None: ...
    def send_message(self, message: list[int]) -> None: ...


def open_output(
    stack: ExitStack, library: str, name: str, *, isolated: bool = False
) -> Output:
    if library == "Middy":
        if getenv("MIDDY_BENCH_FOLLOW_OUTPUT") == "1":
            return stack.enter_context(
                midi.Output(
                    port=name, backend=midi.Backend.CoreMidi, subprocess=isolated
                )
            )
        output = midi.Output(backend=midi.Backend.CoreMidi, subprocess=isolated)
        port = _unique(name, output.ports(), lambda p: p.name)
        return stack.enter_context(output.connect(port))
    if library == "Mido":
        backend = mido.Backend("mido.backends.rtmidi/MACOSX_CORE", load=True)
        port_name = _unique(name, backend.get_output_names(), str)
        return stack.enter_context(backend.open_output(port_name))
    if library != "python-rtmidi":
        raise ValueError(f"No Python output for {library}")
    raw_output = cast(_RawOutput, rtmidi.MidiOut(rtmidi.API_MACOSX_CORE))  # ty: ignore[missing-attribute]
    ports = raw_output.get_ports()
    port_name = _unique(name, ports, str)
    raw_output.open_port(ports.index(port_name))
    stack.callback(raw_output.close_port)
    return raw_output


def open_input(
    stack: ExitStack,
    library: str,
    name: str,
    callback: Callback,
    *,
    raw: bool,
    isolated: bool = False,
) -> midi.Input[events.InputItem | events.ReceivedPacket] | None:
    def message_callback(message: object) -> None:
        callback(monotonic_ns(), message)

    if library == "Middy":
        source = midi.Input(backend=midi.Backend.CoreMidi, raw=raw, subprocess=isolated)
        port = _unique(name, source.ports(), lambda p: p.name)
        stack.enter_context(source.connect(port, message_callback))
        return source
    if library == "Mido":
        backend = mido.Backend("mido.backends.rtmidi/MACOSX_CORE", load=True)
        port_name = _unique(name, backend.get_input_names(), str)
        stack.enter_context(backend.open_input(port_name, callback=message_callback))
        return None
    if library != "python-rtmidi":
        raise ValueError(f"No Python input for {library}")

    def rtmidi_callback(event: tuple[list[int], float], _: object) -> None:
        callback(monotonic_ns(), event[0])

    raw_input = rtmidi.MidiIn(rtmidi.API_MACOSX_CORE)  # ty: ignore[missing-attribute]
    ports: list[str] = raw_input.get_ports()
    port_name = _unique(name, ports, str)
    raw_input.open_port(ports.index(port_name))
    stack.callback(raw_input.close_port)
    raw_input.ignore_types(sysex=False, timing=False, active_sense=False)
    raw_input.set_callback(rtmidi_callback)
    stack.callback(raw_input.cancel_callback)
    return None


def send_function(output: Output) -> Send:
    if isinstance(output, (midi.Output, mido.ports.BaseOutput)):
        return output.send
    return output.send_message


def output_message(library: str, data: bytes, *, raw: bool = False) -> object:
    if library == "Middy":
        if raw:
            return data
        if data == b"\xf8":
            return messages.TimingClock()
        status, first, second = data
        if status == 0x90:
            return messages.NoteOn(first, second, channel=1)
        if status == 0x80:
            return messages.NoteOff(first, second, channel=1)
        if status == 0xB0:
            return messages.ControlChange(first, second, channel=1)
        raise ValueError(f"Benchmark message is unsupported: {data.hex()}")
    if library == "Mido":
        return mido.Message.from_bytes(data)
    return list(data)


def packet_messages(packet: bytes) -> Iterable[bytes]:
    # This source only emits complete three-byte messages and single clocks.
    offset = 0
    while offset < len(packet):
        width = 1 if packet[offset] == 0xF8 else 3
        if offset + width > len(packet):
            raise ValueError(f"Incomplete benchmark packet: {packet.hex()}")
        yield packet[offset : offset + width]
        offset += width


def callback_message(message: object, operation: str) -> object:
    if isinstance(message, messages.Message):
        if operation == "transpose":
            return message.transpose(12, overflow="fail")
        if operation == "controller_processing":
            assert isinstance(message, messages.ControlChange)
            return message.replace(value=(message.value + 1) & 127)
        return message
    if isinstance(message, mido.Message):
        if operation == "transpose":
            return message.copy(note=message.note + 12)  # ty: ignore[missing-attribute]
        if operation == "controller_processing":
            return message.copy(value=(message.value + 1) & 127)  # ty: ignore[missing-attribute]
        return message
    if isinstance(message, list):
        if operation == "transpose":
            return [message[0], message[1] + 12, message[2]]
        if operation == "controller_processing":
            return [message[0], message[1], (message[2] + 1) & 127]
        return message
    raise TypeError(f"Unexpected benchmark message: {message!r}")


def callback_arrivals(observed: list[tuple[int, object]]) -> list[Arrival]:
    arrivals = []
    for stamp, message in observed:
        if isinstance(message, events.ReceivedPacket):
            assert isinstance(message.packet, bytes)
            # The instrument sends full MIDI 1 channel messages and clock ticks.
            # Multiple messages may arrive in the same raw CoreMIDI packet.
            arrivals.extend((stamp, p) for p in packet_messages(message.packet))
        elif isinstance(message, messages.Message):
            arrivals.append((stamp, midi1.encode(message)))
        elif isinstance(message, mido.Message):
            arrivals.append((stamp, bytes(message.bin())))
        elif isinstance(message, list):
            arrivals.append((stamp, bytes(message)))
    return arrivals


def _unique[T](name: str, candidates: Iterable[T], label: Callable[[T], str]) -> T:
    if not name.startswith("middy-bench-"):
        raise ValueError(f"Refusing to connect to a non-benchmark endpoint: {name}")
    matches = [p for p in candidates if label(p) == name]
    if len(matches) != 1:
        raise RuntimeError(
            f"Expected one benchmark endpoint {name!r}, found {len(matches)}"
        )
    return matches[0]
