"""Pure routing and archive preview keep provenance and delivery uncertainty."""

from collections.abc import Callable, Iterator
from io import BytesIO
from itertools import repeat
from threading import Timer
from typing import cast

import pytest

from middy import _native, archive, events, messages, midi, routing, testing, ump


def test_route_replace_updates_addresses_and_preserves_system_override() -> None:
    route = routing.Route(name="keys", source="s", destination="out")
    assert route.encoding == midi.Encoding.Midi1Bytes
    assert route.include_system
    filtered = route.replace(channel=2)
    assert not filtered.include_system
    assert filtered.replace(channel=None).include_system
    explicit = route.replace(include_system=True).replace(channel=2)
    assert explicit.include_system
    assert not explicit.replace(include_system=None).include_system

    grouped = route.replace(
        name="grouped", encoding=midi.Encoding.Ump, group=2, to_group=3
    )
    with pytest.raises(ValueError):
        grouped.replace(encoding=midi.Encoding.Midi1Bytes)
    backup = grouped.replace(
        name="backup",
        destination="backup",
        encoding=midi.Encoding.Midi1Bytes,
        group=None,
        to_group=None,
    )
    shared = route.replace(name="shared")
    router = routing.Router(routes=[backup, route, shared])
    assert router.destinations() == ["backup", "out"]


@pytest.mark.parametrize("field", ["channel", "group", "to_channel", "to_group"])
def test_route_constructor_and_replace_reject_boolean_addresses(field: str) -> None:
    route = routing.Route(name="keys", source="s", destination="out")
    with pytest.raises(TypeError):
        routing.Route(name="keys", source="s", destination="out", **{field: True})
    with pytest.raises(TypeError):
        route.replace(**{field: True})


@pytest.fixture
def live_input(
    monkeypatch: pytest.MonkeyPatch,
) -> Iterator[tuple[midi.Input, Callable[[bytes, int], None]]]:
    callbacks: list[Callable[[events.ReceivedPacket], object]] = []
    capture_clock = events.Clock(
        identity="keys", backend=midi.Backend.CoreMidi, mode=midi.TimestampMode.Absolute
    )

    class Connection:
        clock = capture_clock
        closed = False
        dropped_packets = 0
        last_packet_time = None
        worker_failure = None

        def close(self) -> None:
            self.closed = True

    class Client:
        def __init__(self, **settings: object) -> None:
            pass

        def create_virtual(
            self,
            name: str,
            callback: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            callbacks.append(callback)
            return Connection()

    def inject(data: bytes, sequence: int) -> None:
        callbacks[0](
            events.ReceivedPacket(
                timestamp_ns=sequence,
                clock=capture_clock,
                packet=data,
                sequence=sequence,
            )
        )

    monkeypatch.setattr(_native, "Input", Client)
    with midi.Input(subprocess=False).create_virtual("routing") as source:
        yield source, inject


@pytest.mark.parametrize("window", [-1, "-1 ms", 0.0000000001])
def test_invalid_reconnect_window_is_rejected_before_forwarding(
    window: float | str,
) -> None:
    with pytest.raises(ValueError):
        routing.Router(routes=[route()], reconnect_window=window)
    source = testing.Input(stream="s")
    with pytest.raises(ValueError):
        source.forward_to(testing.Output(), reconnect_window=window, duration=0)


def test_forward_without_work_leaves_input_unopened(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def unexpected_open(**settings: object) -> None:
        pytest.fail("forwarding attempted to open the input")

    monkeypatch.setattr(_native, "Input", unexpected_open)
    source = midi.Input()
    output = testing.Output()
    assert source.forward_to(output, duration=0).received == 0
    cancel = events.Cancellation()
    cancel.cancel()
    assert source.forward_to(output, cancel=cancel).reason == "cancelled by caller"
    with pytest.raises(ValueError):
        source.forward_to(output, to_channel=17)


def test_idle_routing_allows_another_thread_to_cancel() -> None:
    source = testing.Input(stream="s")
    output = testing.Output()
    router = routing.Router(routes=[route()])
    cancel = events.Cancellation()
    timer = Timer(0.02, cancel.cancel)
    timer.start()
    try:
        report = routing.run(router, source, {"out": output}, duration=1, cancel=cancel)
    finally:
        timer.cancel()
        timer.join()
    assert report.stopped and report.reason == "cancelled by caller"
    assert report.received == 0


def test_routing_stops_on_known_loss_before_sending() -> None:
    source = testing.Input(stream="s")
    source.lose(1)
    output = testing.Output()
    report = routing.run(routing.Router(routes=[route()]), source, {"out": output})
    assert report.stopped and report.confirmed == 0
    assert output.snapshot().attempts == 0


@pytest.mark.parametrize(
    ("channel", "include", "expected"),
    [(None, None, 4), (1, None, 2), (1, True, 4), (None, False, 2)],
)
def test_forward_to_selects_before_remapping(
    channel: int | None, include: bool | None, expected: int
) -> None:
    source = testing.Input(stream="s")
    output = testing.Output(sequence_byte_limit=6)
    source.inject(
        bytes.fromhex("90 3c 5a f8 f0 7d 01 02 f7 80 3c 00"),
        clock=events.Clock(identity="keys"),
    )
    report = source.forward_to(
        output,
        channel=channel,
        to_channel=2,
        include_system=include,
        duration=0.05,
    )
    assert report.confirmed == expected
    assert report.recovery_sent == report.recovery_dropped == 0
    assert report.recovery_uncertain == 0
    packets = [bytes.fromhex("91 3c 5a"), bytes.fromhex("81 3c 00")]
    if expected == 4:
        packets[1:1] = [b"\xf8", bytes.fromhex("f0 7d 01 02 f7")]
    assert output.drain_packets() == packets
    assert not source.closed and not output.closed


def test_forward_to_selects_ump_clock_by_group_without_a_channel() -> None:
    source = testing.Input(stream="s", encoding=midi.Encoding.Ump)
    output = testing.Output(encoding=midi.Encoding.Ump)
    clock = events.Clock(identity="keys")
    for word in (0x10F80000, 0x11F80000):
        source.inject(midi.UmpWords(words=[word]), clock=clock)
    report = source.forward_to(output, group=2, to_group=16, duration=0.05)
    assert report.filtered == report.confirmed == 1
    assert output.drain_packets() == [midi.UmpWords(words=[0x1FF80000])]


def test_forward_transform_pairs_each_attack_with_its_own_outputs() -> None:
    source = testing.Input(stream="keys")
    output = testing.Output()
    clock = events.Clock(identity="keys")
    source.inject(
        bytes.fromhex("91 40 5a 90 3c 5a 90 3c 00 90 3c 20 90 3c 30 80 3c 13 80 3c 14"),
        clock=clock,
        timestamp_ns=123,
    )
    attacks = []

    def harmonize(message: messages.Message) -> Iterator[messages.Message | None]:
        assert isinstance(message, messages.NoteOn)
        assert message.channel == 1
        assert message.stream == "keys"
        attacks.append(message.velocity)
        if message.velocity != 32:
            yield message.transpose(12)
            yield None
            yield message.transpose(7)

    report = source.forward_to(
        output, channel=1, to_channel=3, duration=0.05, transform=harmonize
    )
    assert attacks == [90, 32, 48]
    assert report.confirmed == 8
    assert output.drain_packets() == [
        bytes.fromhex(packet)
        for packet in (
            "92 48 5a",
            "92 43 5a",
            "82 48 00",
            "82 43 00",
            "92 48 30",
            "92 43 30",
            "82 48 14",
            "82 43 14",
        )
    ]


def test_live_forward_transform_can_handle_releases_itself(
    live_input: tuple[midi.Input, Callable[[bytes, int], None]],
) -> None:
    source, inject = live_input
    output = testing.Output()
    inject(bytes.fromhex("90 3c 5a 80 3c 13"), 0)

    def transpose(message: messages.Message) -> messages.Message | None:
        return message.transpose(12)

    report = source.forward_to(
        output, to_channel=4, duration=0.05, transform=transpose, pair_notes=False
    )
    assert report.confirmed == 2
    assert output.drain_packets() == [
        bytes.fromhex("93 48 5a"),
        bytes.fromhex("83 48 13"),
    ]


def test_forward_transform_exception_preserves_cause_and_releases_notes() -> None:
    source = testing.Input(stream="keys")
    output = testing.Output()
    source.inject(bytes.fromhex("90 3c 5a f8 f8"), clock=events.Clock(identity="keys"))
    failure = RuntimeError("transform failed")

    def transpose(message: messages.Message) -> Iterator[messages.Message | None]:
        if isinstance(message, messages.NoteOn):
            yield message.transpose(12)
        else:
            yield messages.NoteOn("C5")
            raise failure

    with pytest.raises(routing.RoutingError, match="transform failed") as caught:
        source.forward_to(output, duration=0.05, transform=transpose)
    assert caught.value.__cause__ is failure
    assert caught.value.report.confirmed == 1
    assert caught.value.report.recovery_sent == 1
    assert source.receive() == messages.TimingClock()
    assert output.drain_packets() == [
        bytes.fromhex("90 48 5a"),
        bytes.fromhex("80 48 00"),
    ]


@pytest.mark.parametrize(
    "make_invalid",
    [
        lambda: b"",
        lambda: b"\x90\x3c\x5a",
        lambda: midi.UmpWords(words=[0x20903C5A]),
        lambda: messages.TimedNote(0.5, "C4"),
        lambda: messages.ProgramChange(1, bank_msb=2, bank_lsb=0),
    ],
)
def test_forward_transform_rejects_non_message_results(
    make_invalid: Callable[[], object],
) -> None:
    source = testing.Input(stream="keys")
    output = testing.Output()
    source.inject(b"\xf8", clock=events.Clock(identity="keys"))

    def invalid(_: messages.Message) -> messages.Message:
        return cast(messages.Message, make_invalid())

    with pytest.raises(routing.RoutingError) as caught:
        source.forward_to(output, duration=0.05, transform=invalid)
    assert isinstance(caught.value.__cause__, TypeError)
    assert caught.value.report.confirmed == 0
    assert output.drain_packets() == []


def test_forward_transform_rejects_a_protocol_change() -> None:
    source = testing.Input(stream="keys")
    output = testing.Output()
    source.inject(b"\xf8", clock=events.Clock(identity="keys"))

    with pytest.raises(routing.RoutingError):
        source.forward_to(output, duration=0.05, transform=lambda _: ump.Noop())
    assert output.drain_packets() == []


def test_forward_transform_accepts_a_decoded_ump_packet() -> None:
    source = testing.Input(stream="keys", encoding=midi.Encoding.Ump)
    output = testing.Output(encoding=midi.Encoding.Ump)
    source.inject(
        midi.UmpWords(words=[0x00000000]), clock=events.Clock(identity="keys")
    )

    def replace_ticks(message: messages.Message) -> ump.JrClock:
        assert isinstance(message, ump.Noop)
        return ump.JrClock(ticks=123)

    report = source.forward_to(output, duration=0.05, transform=replace_ticks)
    assert report.confirmed == 1
    assert output.drain_packets() == [midi.UmpWords(words=[0x0010007B])]


@pytest.mark.parametrize(
    ("to_channel", "output_channel", "status"),
    [(None, None, 0x90), (3, None, 0x92), (3, 5, 0x94)],
)
def test_forward_transform_resolves_fresh_messages_without_a_channel(
    to_channel: int | None, output_channel: int | None, status: int
) -> None:
    source = testing.Input(stream="keys")
    output = testing.Output(channel=output_channel)
    source.inject(b"\xf8", clock=events.Clock(identity="keys"))

    report = source.forward_to(
        output,
        to_channel=to_channel,
        duration=0.05,
        transform=lambda _: messages.NoteOn("C4"),
    )
    assert report.confirmed == 1
    assert output.drain_packets() == [bytes([status, 60, 90])]


def test_forward_transform_bounds_iterables_that_yield_none() -> None:
    source = testing.Input(stream="keys")
    output = testing.Output()
    source.inject(b"\xf8", clock=events.Clock(identity="keys"))

    with pytest.raises(routing.RoutingError, match="128 returned items") as caught:
        source.forward_to(output, duration=0.05, transform=lambda _: repeat(None))
    assert isinstance(caught.value.__cause__, ValueError)
    assert caught.value.report.confirmed == 0
    assert output.drain_packets() == []


def test_forward_to_rejects_mismatched_encoding_before_consuming() -> None:
    source = testing.Input(stream="s")
    source.inject(b"\xf8", clock=events.Clock(identity="keys"))
    with pytest.raises(routing.RoutingError, match="matching") as failure:
        source.forward_to(testing.Output(encoding=midi.Encoding.Ump), duration=0.05)
    assert failure.value.report.received == 0
    assert list(failure.value.report.routes) == ["forward"]
    assert isinstance(failure.value.__cause__, ValueError)
    assert source.receive() == messages.TimingClock()
    with pytest.raises(ValueError, match="decoded"):
        midi.Input(raw=True).forward_to(testing.Output(), duration=0.05)


def test_forward_to_leaves_sysex_queued_when_preceding_batch_fails() -> None:
    source = testing.Input(stream="s")
    source.inject(
        bytes.fromhex("90 3c 5a 3d 5a f0 7d 01 02 f7 f8"),
        clock=events.Clock(identity="keys"),
    )
    with pytest.raises(routing.RoutingError) as failure:
        source.forward_to(testing.Output(packet_limit=1), duration=1)
    assert failure.value.report.confirmed == 1
    assert isinstance(failure.value.__cause__, events.PlaybackError)
    assert failure.value.__cause__.report.sent_events == 1
    assert source.receive() == messages.SysEx(bytes.fromhex("7d 01 02"))
    assert source.receive() == messages.TimingClock()


def test_forward_failure_counts_earlier_batches_in_the_routing_report() -> None:
    source = testing.Input(stream="s")
    output = testing.Output(packet_limit=4, sequence_event_limit=3)
    for pitch in range(60, 65):
        source.inject(bytes([0x90, pitch, 90]), clock=events.Clock(identity="keys"))
    with pytest.raises(routing.RoutingError) as failure:
        source.forward_to(output, duration=1)
    assert failure.value.report.confirmed == 4
    assert isinstance(failure.value.__cause__, events.PlaybackError)
    assert failure.value.__cause__.report.sent_events == 1


def test_routed_batch_failure_confirms_only_the_accepted_prefix() -> None:
    source = testing.Input(stream="s")
    output = testing.Output(packet_limit=1)
    router = routing.Router(routes=[route()], event_limit=3, byte_limit=9)
    clock = events.Clock(identity="keys")
    for status in (0x90, 0xB0, 0x80, 0xE0):
        source.inject(bytes([status, 60, 90]), clock=clock)

    with pytest.raises(routing.RoutingError) as failure:
        routing.run(router, source, {"out": output}, duration=1)

    assert isinstance(failure.value.__cause__, events.PlaybackError)
    assert failure.value.__cause__.report.sent_events == 1
    report = router.snapshot()
    assert report.confirmed == 1 and report.uncertain_delivery == 1
    assert report.pending == 2 and report.queued_bytes == 6
    assert report.routes["r"].confirmed == 1
    assert report.received == 3
    assert source.receive(timeout=0) is not None
    assert output.drain_packets() == [bytes([0x9F, 60, 90])]


def test_routing_sends_the_prefix_before_a_stream_diagnostic() -> None:
    source = testing.Input(stream="s")
    output = testing.Output()
    router = routing.Router(routes=[route()])
    source.inject(b"\x90\x3c\x5a\xf4\x90\x3d\x5a", clock=events.Clock(identity="keys"))
    report = routing.run(router, source, {"out": output}, duration=0.1)
    assert report.stopped and report.confirmed == 1
    assert output.drain_packets() == [b"\x9f\x3c\x5a"]
    assert isinstance(source.receive(timeout=0), messages.NoteOn)


def test_live_input_leaves_messages_after_the_routing_diagnostic(
    live_input: tuple[midi.Input, Callable[[bytes, int], None]],
) -> None:
    source, inject = live_input
    output = testing.Output()
    router = routing.Router(routes=[route(source=source.stream)])
    inject(bytes.fromhex("90 3c 5a 3d 5a f4 90 3e 5a"), 0)
    inject(bytes.fromhex("3f 5a"), 1)

    report = routing.run(router, source, {"out": output}, duration=1)

    assert report.stopped and report.confirmed == report.received == 2
    assert report.reason is not None and report.reason.startswith("input diagnostic:")
    assert output.drain_packets() == [b"\x9f\x3c\x5a", b"\x9f\x3d\x5a"]
    assert source.receive(timeout=0) == messages.NoteOn(62, 90, 1)
    assert source.receive(timeout=0) == messages.NoteOn(63, 90, 1)
    assert source.receive(timeout=0) is None


def test_live_input_keeps_the_diagnostic_when_preceding_send_fails(
    live_input: tuple[midi.Input, Callable[[bytes, int], None]],
) -> None:
    source, inject = live_input
    output = testing.Output()
    output.fail_next_send()
    inject(bytes.fromhex("90 3c 5a f4 90 3d 5a"), 0)

    with pytest.raises(routing.RoutingError) as failure:
        source.forward_to(output, duration=1)

    assert failure.value.report.confirmed == 0
    diagnostic = source.receive(timeout=0)
    assert isinstance(diagnostic, events.StreamDiagnostic)
    assert diagnostic.kind == "malformed"
    assert source.receive(timeout=0) == messages.NoteOn(61, 90, 1)


def test_live_input_leaves_the_unread_tail_after_a_batch_send_failure(
    live_input: tuple[midi.Input, Callable[[bytes, int], None]],
) -> None:
    source, inject = live_input
    output = testing.Output(packet_limit=4)
    router = routing.Router(
        routes=[route(source=source.stream)], event_limit=4, byte_limit=9
    )
    inject(bytes.fromhex("90 3c 5a 3d 5a 3e 5a 3f 5a 40 5a 41 5a 42 5a"), 0)
    inject(bytes.fromhex("43 5a"), 1)

    with pytest.raises(routing.RoutingError) as failure:
        routing.run(router, source, {"out": output}, duration=1)

    assert isinstance(failure.value.__cause__, events.PlaybackError)
    assert failure.value.__cause__.report.sent_events == 1
    report = router.snapshot()
    assert report.stopped and report.confirmed == 4 and report.uncertain_delivery == 4
    assert failure.value.report.confirmed == 4
    assert report.received == 6 and report.pending == 2 and report.queued_bytes == 6
    assert output.drain_packets() == [bytes([0x9F, n, 90]) for n in range(60, 64)]
    assert source.receive(timeout=0) == messages.NoteOn(66, 90, 1)
    assert source.receive(timeout=0) == messages.NoteOn(67, 90, 1)
    assert source.receive(timeout=0) is None


def test_routing_respects_the_destination_sequence_event_limits() -> None:
    source = testing.Input(stream="s")
    output = testing.Output(sequence_event_limit=2, sequence_byte_limit=6)
    router = routing.Router(routes=[route()], event_limit=3, byte_limit=9)
    clock = events.Clock(identity="keys")
    for i in range(7):
        source.inject(bytes([0xB0, 7, i]), clock=clock, timestamp_ns=i * 1_000_000_000)
    report = routing.run(router, source, {"out": output}, duration=0.05)
    assert report.confirmed == 7 and report.capacity_rejections == 0
    assert output.clock.now_ns == 0
    assert output.drain_packets() == [bytes([0xBF, 7, i]) for i in range(7)]


def route(
    *,
    source: str = "s",
    encoding: midi.Encoding = midi.Encoding.Midi1Bytes,
    include_system: bool | None = None,
) -> routing.Route:
    return routing.Route(
        name="r",
        source=source,
        destination="out",
        encoding=encoding,
        to_channel=16,
        include_system=include_system,
    )


def event(message: messages.Message) -> messages.Message:
    return (message).replace(
        stream="s",
        timestamp=events.Timestamp(ticks=-2, clock=events.Clock(identity="c")),
    )


def test_ump_router_remaps_channel_addressed_flex_data() -> None:
    router = routing.Router(routes=[route(encoding=midi.Encoding.Ump)])
    original = ump.packetize_flex_text(
        group=1, channel=3, status_bank=1, status=0, text="keys"
    )[0]
    original = original.replace(stream="s")
    router.feed(original)
    delivery = router.peek()
    assert delivery is not None
    assert isinstance(delivery.message, ump.FlexData)
    assert delivery.message.channel == 16
    assert delivery.message.stream == "s"
    assert original.channel == 3


def test_midi1_remap_retains_source_span_and_immutable_snapshot() -> None:
    router = routing.Router(routes=[route()])
    original = event(messages.ProgramChange(channel=1, program=128))
    original = original.replace(
        span=events.SourceSpan(
            first_packet=1,
            last_packet=3,
            first_timestamp=original.timestamp,
            last_timestamp=original.timestamp,
        )
    )
    router.feed(original)
    delivery = router.peek()
    assert delivery is not None
    assert delivery.message == messages.ProgramChange(channel=16, program=128)
    assert delivery.message.stream == original.stream
    assert delivery.message.timestamp == original.timestamp
    assert delivery.message.span == original.span
    assert original == messages.ProgramChange(channel=1, program=128)
    before = router.snapshot()
    with pytest.raises(ValueError, match="queue head"):
        router.confirm(delivery.id + 1)
    router.confirm(delivery.id)
    assert before.confirmed == 0 and router.snapshot().confirmed == 1
    assert before.recovery_sent == before.recovery_dropped == 0
    assert before.recovery_uncertain == 0
    before.routes.clear()
    detail = before.routes["r"]
    assert isinstance(detail, routing.RouteReport)
    assert detail.admitted == 1 and detail.confirmed == 0
    assert detail.capacity_rejections == 0
    assert router.snapshot().routes["r"].confirmed == 1
    with pytest.raises(AttributeError):
        detail.confirmed = 2  # ty: ignore[invalid-assignment]
    with pytest.raises(AttributeError):
        delivery.destination = "elsewhere"  # ty: ignore[invalid-assignment]


def test_nonchannel_opt_out_and_group_selection_are_explicit() -> None:
    router = routing.Router(routes=[route(include_system=False)])
    router.feed(event(messages.SystemReset()))
    assert router.peek() is None and router.snapshot().filtered == 1
    opted = routing.Router(routes=[route()])
    reset = event(messages.SystemReset())
    opted.feed(reset)
    delivery = opted.peek()
    assert delivery is not None and delivery.message == reset
    selected = routing.Router(
        routes=[
            routing.Route(
                name="ump",
                source="s",
                destination="out",
                encoding=midi.Encoding.Ump,
                group=2,
                to_group=16,
                channel=1,
            )
        ]
    )
    selected.feed(
        event(messages.NoteOn(channel=1, note=60, velocity=1).replace(group=1))
    )
    assert selected.peek() is None
    selected.feed(
        event(messages.NoteOn(channel=1, note=60, velocity=0).replace(group=2))
    )
    delivery = selected.peek()
    assert delivery is not None
    assert delivery.message == messages.NoteOn(channel=1, note=60, velocity=0).replace(
        group=16
    )


def test_route_report_retains_counts_after_capacity_failure() -> None:
    router = routing.Router(routes=[route()], event_limit=1)
    router.feed(event(messages.NoteOn(60, channel=1)))
    before = router.snapshot().routes["r"]
    with pytest.raises(ValueError):
        router.feed(event(messages.NoteOn(61, channel=1)))
    after = router.snapshot().routes["r"]
    assert before.admitted == after.admitted == 1
    assert before.confirmed == after.confirmed == 0
    assert before.capacity_rejections == 0 and after.capacity_rejections == 1


def test_failure_preserves_known_prefix_and_uncertain_delivery() -> None:
    router = routing.Router(routes=[route()])
    router.feed(event(messages.NoteOn(channel=1, note=60, velocity=1)))
    router.feed(event(messages.NoteOff(channel=1, note=60, velocity=0)))
    first = router.peek()
    assert first is not None
    router.confirm(first.id)
    second = router.peek()
    assert second is not None
    router.fail(second.id, "send may have taken effect")
    router.stop("later close failure")
    report = router.snapshot()
    assert report.stopped and report.confirmed == 1 and report.pending == 1
    assert report.uncertain_delivery == second.id
    assert report.reason == "send may have taken effect"
    assert router.peek() is None
    with pytest.raises(ValueError, match="stopped"):
        router.feed(event(messages.TimingClock()))


def test_file_only_packets_and_commands_are_not_implicitly_sent() -> None:
    router = routing.Router(
        routes=[route(encoding=midi.Encoding.Ump, include_system=True)]
    )
    with pytest.raises(ValueError, match="file-only"):
        router.feed(event(ump.DeltaClockstamp(ticks=1)))
    router = routing.Router(routes=[route()])
    with pytest.raises(ValueError, match="expanded"):
        router.feed(
            event(messages.ParameterSet(channel=1, parameter=0, value=2, resolution=7))
        )


def capture(*, gap: bool = False, stream: str = "s") -> bytes:
    data = BytesIO()
    writer = archive.Writer(data)
    writer.write(events.Clock(identity="c"))
    writer.write(archive.Stream(id=stream, label="", clock_identity="c"))
    for n in range(3):
        writer.write(
            event(messages.NoteOn(channel=1, note=60 + n, velocity=1)).replace(
                stream=stream
            )
        )
        if n == 0 and gap:
            writer.write(archive.Gap(stream=stream, lost=1, reason="loss"))
    writer.finish()
    return data.getvalue()


def test_preview_bounds_examples_and_never_calls_prefix_complete() -> None:
    report = routing.preview_file(BytesIO(capture()), routes=[route()], detail_limit=1)
    assert report.complete and report.failure is None
    assert report.routing.confirmed == 3 and len(report.examples) == 1
    assert report.omitted_examples == 2
    report = routing.preview_file(BytesIO(capture()), routes=[route()], byte_limit=3)
    assert len(report.examples) == 1 and report.omitted_examples == 2
    report = routing.preview_file(BytesIO(capture(gap=True)), routes=[route()])
    assert report.complete and report.routing.stopped and report.routing.confirmed == 1
    report = routing.preview_file(BytesIO(capture()[:-1]), routes=[route()])
    assert not report.complete and report.failure
    with pytest.raises(ValueError, match="absent"):
        routing.preview_file(
            BytesIO(capture()),
            routes=[
                routing.Route(
                    name="r",
                    source="missing",
                    destination="out",
                    encoding=midi.Encoding.Midi1Bytes,
                )
            ],
        )


def test_preview_matches_slash_delimited_source_descendants() -> None:
    report = routing.preview_file(BytesIO(capture(stream="s/keys")), routes=[route()])
    assert report.complete and report.routing.confirmed == 3
    assert all(delivery.message.stream == "s/keys" for delivery in report.examples)
    with pytest.raises(ValueError, match="absent"):
        routing.preview_file(BytesIO(capture(stream="synth/keys")), routes=[route()])


def test_route_configuration_rejects_ambiguous_identities() -> None:
    with pytest.raises(ValueError, match="unique"):
        routing.Router(routes=[route(), route()])
    with pytest.raises(ValueError, match="encoding"):
        routing.Route(
            name="r",
            source="s",
            destination="o",
            encoding=midi.Encoding.Midi1Bytes,
            group=1,
        )


def test_live_routing_requires_all_outputs_before_receiving_or_sending() -> None:
    source = testing.Input(stream="s")
    output = testing.Output()
    source.inject(b"\x90\x3d\x64", clock=events.Clock(identity="c"))
    unused = routing.Route(
        name="unused",
        source="other",
        destination="missing",
        encoding=midi.Encoding.Midi1Bytes,
    )
    router = routing.Router(routes=[route(), unused], event_limit=1)
    router.feed(event(messages.NoteOn(60, channel=1, velocity=100)))

    with pytest.raises(routing.RoutingError, match="missing") as failure:
        routing.run(router, source, {"out": output})
    assert isinstance(failure.value.__cause__, KeyError)
    assert failure.value.report.pending == 1

    report = router.snapshot()
    assert not report.stopped
    assert report.pending == 1
    assert report.uncertain_delivery is None
    assert output.snapshot().attempts == 0

    report = routing.run(
        router, source, {"out": output, "missing": testing.Output()}, duration=0.1
    )
    assert report.confirmed == 2


def test_live_routing_drains_pending_deliveries_before_receiving() -> None:
    source = testing.Input(stream="s")
    output = testing.Output()
    source.inject(b"\x90\x3d\x64", clock=events.Clock(identity="c"))
    router = routing.Router(routes=[route()], event_limit=1)
    router.feed(event(messages.NoteOn(60, channel=1, velocity=100)))

    report = routing.run(router, source, {"out": output}, duration=0.1)

    assert not report.stopped
    assert report.confirmed == 2
    assert output.drain_packets() == [b"\x9f\x3c\x64", b"\x9f\x3d\x64"]


def test_live_routing_stops_without_uncertainty_when_output_is_closed() -> None:
    source = testing.Input(stream="s")
    output = testing.Output()
    output.close()
    router = routing.Router(routes=[route()])
    router.feed(event(messages.NoteOn(60, channel=1, velocity=100)))

    with pytest.raises(routing.RoutingError, match="output is closed"):
        routing.run(router, source, {"out": output})

    report = router.snapshot()
    assert report.stopped
    assert report.pending == 1
    assert report.uncertain_delivery is None
    assert output.snapshot().attempts == 0


def test_live_driver_preserves_uncertain_send_and_leaves_connections_open() -> None:
    source = testing.Input(stream="s", encoding=midi.Encoding.Midi1Bytes)
    output = testing.Output(encoding=midi.Encoding.Midi1Bytes)
    source.inject(b"\x90\x3c\x5a", clock=events.Clock(identity="c"))
    output.fail_next_send(accepted=True)
    router = routing.Router(routes=[route()])
    with pytest.raises(routing.RoutingError, match="simulated send failure"):
        routing.run(router, source, {"out": output})
    report = router.snapshot()
    assert report.stopped and report.confirmed == 0
    assert report.uncertain_delivery == 0 and report.pending == 1
    assert output.take_packet() == b"\x9f\x3c\x5a"
    assert not source.closed and not output.closed
