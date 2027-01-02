"""Public deterministic transports and selected toolkit conformance workflows."""

from collections.abc import Iterator

import pytest

from middy import (
    PlaybackOutput,
    archive,
    ci,
    events,
    messages,
    midi,
    midi1,
    routing,
    testing,
    ump,
)


def clock() -> events.Clock:
    return events.Clock(identity="simulation", origin="manual")


def test_testing_output_configuration_roundtrips_with_queue_limits() -> None:
    output = testing.Output(packet_limit=2, byte_limit="3 byte")
    settings = output.model_dump()
    assert settings["packet_limit"] == 2
    assert settings["byte_limit"] == 3
    restored = testing.Output(**settings)
    assert restored.model_dump() == settings
    restored.send(messages.NoteOn("C4", channel=1))
    with pytest.raises(events.PlaybackError, match="capacity"):
        restored.send(messages.NoteOn("D4", channel=1))
    assert restored.snapshot().queued_bytes == 3


def test_input_iteration_delivers_queued_items_before_terminal_failure() -> None:
    source = testing.Input(stream="s")
    assert list(source) == []
    assert list(source.items()) == []
    assert not source.closed

    for with_diagnostics in (False, True):
        source = testing.Input(stream="s")
        source.lose(1)
        source.inject(b"\x90\x3c\x64", clock=clock())
        source.fail("device failure")
        items = source.items() if with_diagnostics else iter(source)
        if with_diagnostics:
            diagnostic = next(items)
            assert isinstance(diagnostic, events.StreamDiagnostic)
            assert diagnostic.lost == 1
        assert next(items) == messages.NoteOn("C4", 100, channel=1)
        with pytest.raises(midi.WorkerError, match="device failure"):
            next(items)
        assert list(items) == []
        with pytest.raises(midi.WorkerError, match="device failure"):
            next(iter(source))
        assert isinstance(source.failure, midi.WorkerError)

    source.close()
    assert list(source) == []


def test_playback_output_accepts_live_and_simulated_outputs() -> None:
    assert PlaybackOutput is midi.PlaybackOutput
    with pytest.raises(TypeError, match="abstract"):
        PlaybackOutput()  # ty: ignore[abstract-class-instantiation]

    def close_output(output: PlaybackOutput) -> None:
        assert isinstance(output, PlaybackOutput)
        assert not output.closed
        output.close()
        assert output.closed
        with pytest.raises(midi.StateError):
            output.silence()

    close_output(midi.Output())
    close_output(testing.Output())


def test_fragments_reuse_running_status_and_preserve_signed_timestamp_spans() -> None:
    i = testing.Input(stream="s")
    assert i.inject(b"\x90\x3c", clock=clock(), timestamp_ns=-10)
    assert i.receive() is None
    assert i.inject(b"\x64\x3d\x65", clock=clock(), timestamp_ns=20)
    first = i.receive()
    second = i.receive()
    assert isinstance(first, messages.Message) and isinstance(second, messages.Message)
    assert first == messages.NoteOn(channel=1, note=60, velocity=100)
    assert second == messages.NoteOn(channel=1, note=61, velocity=101)
    assert first.timestamp is not None and first.timestamp.ticks == 20
    assert (
        first.span is not None
        and first.span.first_packet == 0
        and first.span.last_packet == 1
    )
    assert (
        first.span.first_timestamp is not None
        and first.span.first_timestamp.ticks == -10
    )
    assert i.receive() is None and i.snapshot().queued_bytes == 0


def test_raw_overflow_keeps_older_packets_and_reports_loss_even_after_silence() -> None:
    i = testing.Input(stream="s", encoding=midi.Encoding.Midi1Bytes, packet_limit=1)
    i.inject(b"\x90\x3c", clock=clock())
    assert not i.inject(b"\x64", clock=clock())
    saved = i.snapshot()
    loss = i.receive()
    assert isinstance(loss, events.StreamDiagnostic) and loss.lost == 1
    assert i.dropped_packets == 1 and saved.next_sequence == 2
    assert i.inject(b"\x90\x3d\x64", clock=clock())
    event = i.receive()
    assert isinstance(event, messages.Message) and event.span is not None
    assert event.span.first_packet == 2 and i.receive() is None
    assert saved.queued_packets == 1 and i.snapshot().queued_packets == 0
    with pytest.raises(AttributeError):
        saved.dropped_packets = 0  # ty: ignore[invalid-assignment]


@pytest.mark.parametrize(("event_limit", "byte_limit"), [(1, 128), (8, 5)])
def test_decoded_overflow_is_terminal_after_the_accepted_prefix(
    event_limit: int, byte_limit: int
) -> None:
    i = testing.Input(stream="s", event_limit=event_limit, byte_limit=byte_limit)
    i.inject(b"\x90\x3c\x64\x3d\x65", clock=clock())
    assert isinstance(i.receive(), messages.Message)
    assert isinstance(i.failure, midi.ResourceError)
    with pytest.raises(midi.ResourceError, match="overflow"):
        i.receive()
    with pytest.raises(midi.ResourceError):
        i.inject(b"\xf8", clock=clock())
    assert i.snapshot().dropped_events == 1 and i.dropped_packets == 0


def test_loss_precedes_later_messages_even_with_a_tiny_byte_limit() -> None:
    i = testing.Input(stream="s", byte_limit=4)
    i.inject(b"\xf8", clock=clock())
    i.lose(1)
    assert i.receive() == messages.TimingClock()
    i.inject(b"\xf8", clock=clock())
    loss = i.receive()
    assert isinstance(loss, events.StreamDiagnostic) and loss.lost == 1
    assert i.receive() == messages.TimingClock()
    assert i.receive() is None
    assert i.snapshot().dropped_events == 0


def test_packet_and_event_byte_limits_are_independent() -> None:
    i = testing.Input(stream="s", byte_limit=3)
    assert i.inject(b"\xf8\xf8\xf8", clock=clock())
    assert i.receive() == messages.TimingClock()
    assert i.inject(b"\x90\x3c\x64", clock=clock())
    assert i.snapshot().queued_bytes == 5
    assert i.receive() == i.receive() == messages.TimingClock()
    assert i.receive() == messages.NoteOn(60, 100, 1)
    i.lose(2)
    loss = i.receive()
    assert isinstance(loss, events.StreamDiagnostic) and loss.lost == 2
    assert i.receive() is None


def test_ump_values_keep_native_width_and_protocol_mismatches_are_rejected() -> None:
    message = messages.ControlChange(
        version=2, group=4, channel=2, controller=7, value=0xFEDCBA98
    )
    o = testing.Output(encoding=midi.Encoding.Ump)
    o.send(message)
    packet = o.take_packet()
    assert isinstance(packet, midi.UmpWords)
    i = testing.Input(stream="s", encoding=midi.Encoding.Ump)
    i.inject(packet, clock=clock())
    result = i.receive()
    assert isinstance(result, messages.Message) and result == message
    with pytest.raises(ValueError):
        i.inject(b"\xf8", clock=clock())
    with pytest.raises(events.PlaybackError, match="group") as failure:
        o.send(messages.TimingClock())
    assert isinstance(failure.value.__cause__, ValueError)


def test_worker_failure_is_visible_and_close_retires_input_without_devices() -> None:
    i = testing.Input(stream="s", encoding=midi.Encoding.Midi1Bytes)
    i.inject(b"\xf8", clock=clock())
    i.fail("simulated disconnect")
    assert isinstance(i.failure, midi.WorkerError)
    assert isinstance(i.receive(), messages.Message)
    with pytest.raises(midi.WorkerError, match="disconnect"):
        i.receive()
    with pytest.raises(midi.WorkerError):
        i.inject(b"\xf8", clock=clock())
    i.close()
    assert i.closed and i.snapshot().queued_bytes == 0
    with pytest.raises(midi.StateError):
        i.receive()


def test_input_batches_use_the_fifo_and_report_terminal_overflow_once() -> None:
    source = testing.Input(stream="s", event_limit=2)
    source.inject(b"\x90\x3c\x64", clock=clock())
    source.lose(1)
    source.inject(b"\x90\x3d\x64\x3e\x64", clock=clock())
    assert next(source.batches(1)) == [messages.NoteOn(60, 100, 1)]
    batches = source.batches()
    assert next(batches) == [messages.NoteOn(61, 100, 1)]
    assert source.snapshot().queued_bytes == 0
    source.close()
    with pytest.raises(midi.ResourceError, match="overflow"):
        next(batches)
    assert next(batches, None) is None


def test_input_batches_end_at_empty_queue_without_waiting() -> None:
    source = testing.Input(stream="s")
    assert list(source.batches()) == []
    assert source.inject(b"\xf8\xfa\xfc", clock=clock())
    taken = next(source.batches(2))
    assert taken == [messages.TimingClock(), messages.Start()]
    assert source.receive() == messages.Stop()
    assert list(source.batches()) == []


@pytest.mark.parametrize("accepted", [False, True])
def test_send_failure_records_explicit_sink_effect_without_claiming_a_returned_handoff(
    accepted: bool,
) -> None:
    o = testing.Output()
    o.fail_next_send(accepted=accepted, reason="uncertain")
    with pytest.raises(events.PlaybackError, match="uncertain") as failure:
        o.send(messages.TimingClock())
    assert isinstance(failure.value.__cause__, midi.SendError)
    assert failure.value.report.sent_events == 0
    report = o.snapshot()
    assert report.attempts == 1 and report.accepted == int(accepted)
    o.close()
    assert o.drain_packets() == ([b"\xf8"] if accepted else [])
    assert o.snapshot().accepted == int(accepted)
    with pytest.raises(events.PlaybackError) as failure:
        o.send(b"\xf8")
    assert isinstance(failure.value.__cause__, midi.StateError)


def test_output_capacity_never_discards_accepted_evidence() -> None:
    o = testing.Output(encoding=midi.Encoding.Midi1Bytes, packet_limit=1, byte_limit=3)
    o.send(b"\x90\x3c\x64")
    with pytest.raises(events.PlaybackError) as failure:
        o.send(b"\x80\x3c\x00")
    assert isinstance(failure.value.__cause__, midi.ResourceError)
    assert o.snapshot().attempts == 2 and o.snapshot().accepted == 1
    assert o.take_packet() == b"\x90\x3c\x64"
    o.send(b"\x80\x3c\x00")
    assert o.snapshot().accepted == 2


def test_drain_packets_shares_the_fifo_and_releases_capacity() -> None:
    o = testing.Output(packet_limit=3, byte_limit=9)
    packets = [b"\xf8", b"\xfa", b"\xfc"]
    for packet in packets:
        o.send(packet)
    assert o.take_packet() == packets[0]
    assert o.drain_packets() == packets[1:]
    assert o.drain_packets() == []
    assert o.take_packet() is None
    report = o.snapshot()
    assert report.attempts == report.accepted == 3
    assert report.queued_packets == report.queued_bytes == 0
    for packet in packets:
        o.send(packet)
    o.close()
    assert o.drain_packets() == packets


def test_drain_packets_preserves_ump_words_and_send_order() -> None:
    o = testing.Output(encoding=midi.Encoding.Ump)
    packets = [
        midi.UmpWords(words=[0x40903C00, 0xFFFF0000]),
        midi.UmpWords(words=[0x40803C00, 0xFEDC0000]),
    ]
    for packet in packets:
        o.send(packet)
    assert o.drain_packets() == packets


def test_empty_receive_and_cancellation_never_advance_manual_time() -> None:
    time = testing.ManualClock(now_ns=100)
    with testing.Input(stream="s", encoding=midi.Encoding.Midi1Bytes) as i:
        assert i.receive() is None and time.now_ns == 100
        assert i.receive(timeout=0) is None
        assert i.receive(timeout="5 s") is None and time.now_ns == 100
        assert i.inject(b"\xf8", clock=clock())
        for timeout in (True, -1, 1e30, float("nan")):
            with pytest.raises(ValueError, match="timeout"):
                i.receive(timeout=timeout)
        cancel = events.Cancellation()
        cancel.cancel()
        with pytest.raises(ValueError, match="timeout"):
            i.receive(timeout=-1, cancel=cancel)
        with pytest.raises(InterruptedError):
            i.receive(cancel=cancel)
        assert i.receive(timeout="0 ms") == messages.TimingClock()
        time.advance(10)
        assert time.now_ns == 110
    assert i.closed
    last = testing.ManualClock(now_ns=2**64 - 1)
    with pytest.raises(ValueError):
        last.advance(1)
    assert last.now_ns == 2**64 - 1


def test_routing_conformance_uses_shared_injected_decode_and_recorded_output() -> None:
    i = testing.Input(stream="s", encoding=midi.Encoding.Midi1Bytes)
    o = testing.Output(encoding=midi.Encoding.Midi1Bytes)
    router = routing.Router(
        routes=[
            routing.Route(
                name="r",
                source="s",
                destination="out",
                encoding=midi.Encoding.Midi1Bytes,
                to_channel=2,
            )
        ]
    )
    i.inject(b"\x90\x3c\x64", clock=clock(), timestamp_ns=10)
    event = i.receive()
    assert isinstance(event, messages.Message)
    router.feed(event)
    delivery = router.peek()
    assert delivery is not None
    o.send(delivery.message)
    router.confirm(delivery.id)
    assert o.take_packet() == b"\x91\x3c\x64" and router.snapshot().confirmed == 1
    i.lose(1)
    loss = i.receive()
    assert isinstance(loss, events.StreamDiagnostic)
    router.feed(loss)
    assert router.snapshot().stopped


@pytest.mark.parametrize("group", [None, 3])
def test_ci_browser_conformance_uses_caller_driven_time_and_in_memory_endpoints(
    group: int | None,
) -> None:
    encoding = midi.Encoding.Midi1Bytes if group is None else midi.Encoding.Ump
    i = testing.Input(stream="s", encoding=encoding)
    o = testing.Output(encoding=encoding)
    time = testing.ManualClock()
    identity = ci.Identity(
        manufacturer=b"\x7d\x00\x00", family=1, model=1, revision=b"\x00" * 4
    )
    b = ci.Browser(
        local_muid=1,
        identity=identity,
        route=ci.Route(input="s", output="out", group=group),
    )

    def packets(message: messages.Message) -> list[bytes | midi.UmpWords]:
        wire = midi1.encode(message)
        if group is None:
            return [wire]
        return [
            midi.UmpWords(words=ump.encode(p))
            for p in ump.packetize_sysex7(messages.SysEx(wire[1:-1], group=group))
        ]

    def send(action: ci.Action) -> None:
        for p in packets(action.message):
            o.send(p)
        assert b.report_send(token=action.token, sent=True, now_ns=time.now_ns) == []

    def receive(message: messages.Message) -> list[ci.Action]:
        for p in packets(message):
            i.inject(p, clock=clock(), timestamp_ns=time.now_ns)
        assembler = ump.Assembler()
        while (item := i.receive()) is not None:
            assert isinstance(item, messages.Message)
            if group is None:
                return b.feed(item, input="s", now_ns=time.now_ns)
            for observation in assembler.feed(item):
                value = observation.value
                assert isinstance(value, ump.AssembledData)
                return b.feed(
                    messages.SysEx(data=value.data),
                    input="s",
                    group=group,
                    now_ns=time.now_ns,
                )
        raise AssertionError("complete management reply was not decoded")

    send(b.start(time.now_ns)[0])
    header = ci.Header(source_muid=2, destination_muid=1)
    assert (
        receive(
            ci.DiscoveryReply(
                header=header,
                info=ci.DiscoveryInfo(
                    identity=identity, capabilities=0, max_sysex=1024, output_path=0
                ),
            )
        )
        == []
    )
    time.advance(3_000_000_000)
    send(b.poll(time.now_ns)[0])
    assert (
        receive(ci.EndpointReply(header=header, product_instance_id="simulation")) == []
    )
    assert b.snapshot().status == "completed"
    assert b.snapshot().peers[0].product_instance_id == "simulation"
    assert o.snapshot().accepted >= 2


def test_output_accepts_messages_packets_and_compound_commands() -> None:
    output = testing.Output(encoding=midi.Encoding.Midi1Bytes)
    note = messages.NoteOn(channel=1, note=60, velocity=100)
    output.send(note)
    output.send(b"\x90\x3c\x64")
    output.send(
        messages.ControlChange(resolution=14, channel=1, controller=7, value=128)
    )
    assert [output.take_packet() for _ in range(4)] == [
        b"\x90\x3c\x64",
        b"\x90\x3c\x64",
        b"\xb0\x07\x01",
        b"\xb0\x27\x00",
    ]
    assert output.snapshot().accepted == 4


def test_compound_output_failure_preserves_prefix_and_reports_progress() -> None:
    output = testing.Output(encoding=midi.Encoding.Midi1Bytes, packet_limit=1)
    with pytest.raises(events.PlaybackError) as failure:
        output.send(
            messages.ControlChange(resolution=14, channel=1, controller=7, value=128)
        )
    cause = failure.value.__cause__
    assert isinstance(cause, midi.CompoundSendError)
    assert cause.completed_messages == 1
    assert cause.total_messages == 2
    assert isinstance(cause.__cause__, midi.ResourceError)
    assert output.take_packet() == b"\xb0\x07\x01"
    assert output.take_packet() is None


def test_output_schedules_notes_and_rest_then_cleans_up_held_notes() -> None:
    time = testing.ManualClock(now_ns=7)
    with testing.Output(clock=time, channel=2) as output:
        report = output.send(messages.TimedNote("10 ms", 60), messages.Rest("5 ms"))
        assert report.sent_events == 2
        assert time.now_ns == 15_000_007
        assert time.deadlines_ns == [7, 10_000_007, 15_000_007]
        assert output.drain_packets() == [b"\x91\x3c\x5a", b"\x81\x3c\x00"]
        report = output.send(messages.NoteOn(note=62))
        assert report.sent_events == 1 and report.max_lateness_ns == 0
    assert time.deadlines_ns[-1] == 15_000_007
    assert output.drain_packets() == [b"\x91\x3e\x5a", b"\x81\x3e\x00"]


def test_mpe_packets_keep_output_cleanup_in_sync() -> None:
    with testing.Output() as output:
        output.send(messages.PitchBend(value=100, channel=2), messages.NoteOn(60))
        output.send(messages.TimedNote("10 ms", 65).bend(at="5 ms", semitones=2))
        output.send(b"\x3d\x5a")
        output.drain_packets()
    assert output.drain_packets() == [b"\x80\x3c\x00"]


def test_rejected_mpe_attack_does_not_release_a_held_note() -> None:
    with testing.Output() as output:
        output.send(b"\x91\x41\x5a" * 4096)
        output.drain_packets()
        note = messages.TimedNote("10 ms", 65).bend(at="5 ms", semitones=2)
        with pytest.raises(events.PlaybackError, match="held note limit"):
            output.send(note)
        assert b"\x81\x41\x00" not in output.drain_packets()
        output.silence([2])


def test_dropped_chord_notes_do_not_delay_the_next_message() -> None:
    chord = messages.Chord(
        messages.TimedNote("1 beat", 110, 71, 3, start="20 ms"),
        messages.TimedNote(2, 120),
    )
    with testing.Output() as output:
        output.send(chord.transpose(12), chord.transpose(18), messages.TimingClock())
        assert output.clock.now_ns == 520_000_000
        assert output.drain_packets() == [b"\x92\x7a\x47", b"\x82\x7a\x00", b"\xf8"]


def test_send_ignores_none_in_arguments_and_iterables() -> None:
    tick = messages.TimingClock()
    with testing.Output(sequence_event_limit=2) as output:
        assert output.send(None, None, None).sent_events == 0
        assert output.clock.deadlines_ns == []
        report = output.send(tick, None, tick, [None, None, None, tick, None])
        assert report.sent_events == 3
        assert output.drain_packets() == [b"\xf8"] * 3
        with testing.Output() as baseline:
            baseline.send(tick, tick, [tick])
            assert output.clock.deadlines_ns == baseline.clock.deadlines_ns


def test_send_keeps_timestamps_across_dropped_messages() -> None:
    source_clock = clock()
    with testing.Output() as output:
        report = output.send(
            messages.TimingClock().replace(
                timestamp=events.Timestamp(ticks=tick, clock=source_clock)
            )
            if tick is not None
            else None
            for tick in (None, 100, None, 130, None)
        )
        assert report.sent_events == 2
        assert output.clock.deadlines_ns == [0, 30]


def test_twelve_playback_arguments_preserve_independent_timing_origins() -> None:
    source_clock = clock()

    def timed(start: int) -> list[messages.TimingClock]:
        return [
            messages.TimingClock().replace(
                timestamp=events.Timestamp(ticks=tick, clock=source_clock)
            )
            for tick in (start, start + 10)
        ]

    with testing.Output() as output:
        rest, message = messages.Rest("5 ns"), messages.TimingClock()
        report = output.send(
            timed(100),
            rest,
            message,
            timed(1),
            rest,
            message,
            timed(1000),
            rest,
            message,
            timed(0),
            rest,
            message,
        )
        assert report.sent_events == 12
        assert output.clock.deadlines_ns == [
            0,
            10,
            15,
            15,
            15,
            25,
            30,
            30,
            30,
            40,
            45,
            45,
            45,
            55,
            60,
            60,
        ]


@pytest.mark.parametrize(
    ("barrier", "reason"),
    [
        (archive.Gap(stream="s", lost=2, reason="overflow"), "input loss"),
        (archive.Discontinuity(stream="s", reason="restart"), "a discontinuity"),
        (archive.Opaque(kind=99, data=b""), "an unknown archive record"),
        (
            events.PacketDecoder(stream="s", encoding=midi.Encoding.Midi1Bytes).loss(
                lost=2, reason="overflow"
            ),
            r"s: loss at packet 0 \(lost 2\): overflow",
        ),
    ],
)
def test_timed_playback_preserves_the_reason_it_stopped(
    barrier: object, reason: str
) -> None:
    message = messages.TimingClock().replace(
        timestamp=events.Timestamp(ticks=0, clock=clock())
    )
    with testing.Output() as output:
        with pytest.raises(events.PlaybackError, match=reason) as failure:
            output.send([message, barrier])
        assert failure.value.report.sent_events == 1
        assert output.drain_packets() == [b"\xf8"]


def test_untimed_batch_checks_absolute_deadline_before_sending() -> None:
    time = testing.ManualClock(now_ns=2**64 - 2)
    with testing.Output(clock=time) as output:
        with pytest.raises(events.PlaybackError, match="sequence deadline") as caught:
            output.send(messages.NoteOn(60), messages.Rest("2 ns"))
        assert caught.value.report.sent_events == 0
        assert time.deadlines_ns == []
        assert output.drain_packets() == []


def test_with_gap_rejects_timestamped_items_before_sending() -> None:
    note = messages.NoteOn(60).replace(
        timestamp=events.Timestamp(ticks=0, clock=clock())
    )
    with pytest.raises(ValueError, match="with_gap requires"):
        next(events.with_gap([note], "0 ns"))
    with testing.Output() as output:
        with pytest.raises(events.PlaybackError, match="with_gap requires") as caught:
            output.send(events.with_gap([note], "0 ns"))
        assert caught.value.report.sent_events == 0
        assert output.drain_packets() == []


def test_send_snapshots_tempo_before_pulling_any_source() -> None:
    with testing.Output(bpm=120) as output:

        def source() -> Iterator[messages.Rest]:
            output.bpm = "60 bpm"
            yield messages.Rest("1 beat")

        note = messages.TimedNote("1 beat", 60)
        output.send(source(), note)
        assert output.clock.now_ns == 1_000_000_000
        output.send(note)
        assert output.clock.now_ns == 2_000_000_000


def test_with_gap_schedules_beats_at_the_output_tempo() -> None:
    with testing.Output(bpm=120) as output:
        report = output.send(events.with_gap([b"\xf8", b"\xf8"], "1 beat"))
        assert report.sent_events == 2
        assert output.clock.deadlines_ns == [0, 500_000_000, 1_000_000_000]


@pytest.mark.parametrize("timestamped", [False, True])
@pytest.mark.parametrize("fails", [False, True])
def test_cancellation_during_source_pull_preserves_eof_and_errors(
    timestamped: bool, fails: bool
) -> None:
    cancel = events.Cancellation()
    failure = OSError("source stopped with an error")

    def source() -> Iterator[messages.NoteOn]:
        note = messages.NoteOn(60)
        if timestamped:
            note = note.replace(timestamp=events.Timestamp(ticks=0, clock=clock()))
        yield note
        cancel.cancel()
        if fails:
            raise failure

    with testing.Output() as output:
        if fails:
            with pytest.raises(events.PlaybackError) as caught:
                output.send(source(), cancel=cancel)
            assert caught.value.__cause__ is failure
            report = caught.value.report
        else:
            report = output.send(source(), cancel=cancel)
            assert report.cancelled
        assert report.sent_events == int(timestamped)
        assert len(output.drain_packets()) == int(timestamped)


def test_ump_close_releases_only_notes_still_held_in_their_groups() -> None:
    with testing.Output(encoding=midi.Encoding.Ump) as output:
        output.send(
            messages.NoteOn(60, channel=2, group=4),
            messages.NoteOn(60, channel=2, version=2, group=7),
            messages.PitchBend(value=100, channel=2, version=2, group=7),
        )
        output.drain_packets()
        output.silence([2], group=4)
    assert output.drain_packets() == [
        midi.UmpWords(words=[0x23B17800]),
        midi.UmpWords(words=[0x46813C00, 0]),
        midi.UmpWords(words=[0x46E10000, 0x80000000]),
    ]


def test_test_output_exposes_only_device_free_operations() -> None:
    with testing.Output() as output:
        assert not hasattr(output, "ports")
        assert not hasattr(output, "connect")
        assert not hasattr(output, "create_virtual")
        assert not hasattr(output, "open")


def test_silence_defaults_to_all_channels_and_validates_the_selection() -> None:
    with testing.Output(channel=2) as output:
        output.send(messages.NoteOn(note=60))
        output.drain_packets()
        with pytest.raises(ValueError):
            output.silence([2, 17])
        assert output.drain_packets() == []
        time = output.clock.now_ns
        output.silence()
        assert output.clock.now_ns == time
        assert output.drain_packets() == [bytes((0xB0 + c, 120, 0)) for c in range(16)]
    assert output.drain_packets() == []


@pytest.mark.parametrize(
    ("group", "error"),
    [(17, "group must be in"), (2, "selecting a group requires UMP output")],
)
def test_silence_validates_group_before_iterating_channels(
    group: int, error: str
) -> None:
    class Channels:
        def __iter__(self) -> Iterator[int]:
            raise AssertionError("channels were read")

    with testing.Output() as output:
        with pytest.raises(ValueError, match=error):
            output.silence(Channels(), group=group)
        assert output.drain_packets() == []


def test_silence_addresses_explicit_ump_group_and_channels() -> None:
    with testing.Output(encoding=midi.Encoding.Ump) as output:
        output.silence([16, 2, 16], group=3)
    assert output.drain_packets() == [
        midi.UmpWords(words=[0x22BF7800]),
        midi.UmpWords(words=[0x22B17800]),
    ]
