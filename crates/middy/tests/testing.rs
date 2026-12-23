use middy::messages::Message;
use middy::{
    events::Clock,
    events::InputItem as Item,
    events::{Cancellation, PlaybackClock},
    messages::{Note, NoteOn, Rest},
    testing::{Input, ManualClock, Output},
    transport::{Encoding, Error, Packet},
};
use std::time::Duration;

#[test]
fn cancelled_waits_and_overflow_leave_playback_time_unchanged() {
    let mut clock = ManualClock::new(u64::MAX - 2);
    clock.advance(1).unwrap();
    assert_eq!(clock.now_ns(), u64::MAX - 1);
    assert!(matches!(clock.advance(2), Err(Error::Invalid(_))));
    assert_eq!(clock.now_ns(), u64::MAX - 1);
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(!clock.wait_until(u64::MAX, &cancel).unwrap());
    assert_eq!(clock.now_ns(), u64::MAX - 1);
    assert!(clock.deadlines_ns().is_empty());
}
fn clock() -> Clock {
    Clock::new("simulation".into(), 1, 1_000_000_000, "manual".into(), None).unwrap()
}
#[test]
fn dropped_new_packets_advance_sequence_and_silence_still_reports_loss() {
    let mut i = Input::new("s".into(), Encoding::Midi1Bytes, 1, 8, 1024, 64).unwrap();
    assert!(i
        .inject(Packet::Bytes(vec![0x90, 60]), clock(), Some(-10))
        .unwrap());
    assert!(!i
        .inject(Packet::Bytes(vec![100]), clock(), Some(0))
        .unwrap());
    let Item::Diagnostic(loss) = i.receive().unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(loss.lost, 1);
    assert_eq!(i.snapshot().next_sequence, 2);
    assert!(i
        .inject(Packet::Bytes(vec![0x90, 61, 100]), clock(), Some(5))
        .unwrap());
    let Item::Message(event) = i.receive().unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(event.span().unwrap().first_packet, 2);
    assert!(i.receive().unwrap().is_none());
}
#[test]
fn framing_and_overflow_are_shared_and_each_retained_stage_is_bounded() {
    let mut i = Input::new("s".into(), Encoding::Midi1Bytes, 8, 1, 128, 64).unwrap();
    i.inject(
        Packet::Bytes(vec![0x90, 60, 100, 61, 101]),
        clock(),
        Some(12),
    )
    .unwrap();
    let Item::Message(event) = i.receive().unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(event.timestamp().unwrap().ticks, 12);
    let Item::Diagnostic(d) = i.receive().unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(d.lost, 0);
    assert_eq!(i.snapshot().dropped_events, 1);
    assert!(i.snapshot().queued_bytes <= 128);
    assert!(i.receive().unwrap().is_none());
    i.lose(2).unwrap();
    let Item::Diagnostic(d) = i.receive().unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(d.lost, 2);
}
#[test]
fn output_failure_can_occur_after_acceptance_and_close_preserves_evidence() {
    let mut o = Output::new(Encoding::Midi1Bytes, 1, 3).unwrap();
    o.fail_next_send(true, "uncertain").unwrap();
    let failure = o.send(Packet::Bytes(vec![0x90, 60, 100])).unwrap_err();
    assert!(matches!(
        failure.cause,
        middy::events::PlaybackCause::Send(middy::midi::Error::Send(Error::Native(_)))
    ));
    assert_eq!(failure.report.sent_events, 0);
    assert_eq!(o.snapshot().attempts, 1);
    assert_eq!(o.snapshot().accepted, 1);
    assert!(o.send(Packet::Bytes(vec![0x80, 60, 0])).is_err());
    assert_eq!(o.snapshot().attempts, 1);
    o.close().unwrap();
    assert_eq!(o.take_packet(), Some(Packet::Bytes(vec![0x90, 60, 100])));
    assert!(o.take_packet().is_none());
}
#[test]
fn failure_close_capacity_and_manual_time_are_explicit() {
    let c = ManualClock::new(u64::MAX - 1);
    c.advance(1).unwrap();
    assert!(c.advance(1).is_err());
    assert_eq!(c.now_ns(), u64::MAX);
    let mut i = Input::new("s".into(), Encoding::Midi1Bytes, 1, 1, 2, 64).unwrap();
    assert!(!i
        .inject(Packet::Bytes(vec![0x90, 60, 100]), clock(), None)
        .unwrap());
    i.fail("disconnected");
    assert!(matches!(i.receive().unwrap(), Some(Item::Diagnostic(_))));
    assert!(matches!(i.receive(), Err(Error::Worker(_))));
    i.close();
    assert!(matches!(i.receive(), Err(Error::Closed)));
    let mut o = Output::new(Encoding::Midi1Bytes, 1, 3).unwrap();
    o.send(Packet::Bytes(vec![0x90, 60, 100])).unwrap();
    let failure = o.send(Packet::Bytes(vec![0x80, 60, 0])).unwrap_err();
    assert!(matches!(
        failure.cause,
        middy::events::PlaybackCause::Send(middy::midi::Error::Send(Error::Resource(_)))
    ));
    assert_eq!(o.snapshot().accepted, 1);
    assert_eq!(o.drain_packets(), [Packet::Bytes(vec![0x90, 60, 100])]);
    o.close().unwrap();
    assert_eq!(o.drain_packets(), [Packet::Bytes(vec![0x80, 60, 0])]);
}

#[test]
fn playback_schedules_notes_and_rest_then_cleans_up_held_notes() {
    let time = ManualClock::new(7);
    let mut output = Output::new(Encoding::Midi1Bytes, 8, 1024)
        .unwrap()
        .with_channel(2)
        .unwrap()
        .with_clock(time.clone());
    let report = output
        .send((
            Note::new(Duration::from_millis(10), 60).unwrap(),
            Rest::new(Duration::from_millis(5)),
        ))
        .unwrap();
    assert_eq!(report.sent_events, 2);
    assert_eq!(time.now_ns(), 15_000_007);
    assert_eq!(time.deadlines_ns(), [7, 10_000_007, 15_000_007]);
    assert_eq!(
        output.drain_packets(),
        [
            Packet::Bytes(vec![0x91, 60, 90]),
            Packet::Bytes(vec![0x81, 60, 0])
        ]
    );
    let report = output.send(NoteOn::new(62).unwrap()).unwrap();
    assert_eq!(report.max_lateness_ns, 0);
    output.close().unwrap();
    assert_eq!(time.deadlines_ns().last(), Some(&15_000_007));
    assert_eq!(
        output.drain_packets(),
        [
            Packet::Bytes(vec![0x91, 62, 90]),
            Packet::Bytes(vec![0x81, 62, 0])
        ]
    );
}

#[test]
fn silence_defaults_to_all_channels_and_validates_the_selection() {
    let mut output = Output::new(Encoding::Midi1Bytes, 16, 1024)
        .unwrap()
        .with_channel(2)
        .unwrap();
    output.send(NoteOn::new(60).unwrap()).unwrap();
    output.drain_packets();
    assert!(output.silence_with([2, 17], 1).is_err());
    assert!(output.drain_packets().is_empty());
    output.silence().unwrap();
    let expected: Vec<_> = (0xb0..=0xbf)
        .map(|status| Packet::Bytes(vec![status, 120, 0]))
        .collect();
    assert_eq!(output.drain_packets(), expected);
    output.close().unwrap();
    assert!(output.drain_packets().is_empty());
}

#[test]
fn silence_addresses_explicit_ump_group_and_channels() {
    let mut output = Output::new(Encoding::Ump, 8, 1024).unwrap();
    output.silence_with([16, 2], 3).unwrap();
    output.close().unwrap();
    assert_eq!(
        output.drain_packets(),
        [
            Packet::Ump(vec![0x22bf_7800]),
            Packet::Ump(vec![0x22b1_7800])
        ]
    );
}

#[test]
fn an_oversized_diagnostic_cannot_let_later_events_overtake_the_loss_boundary() {
    let mut i = Input::new("s".into(), Encoding::Midi1Bytes, 4, 8, 4, 64).unwrap();
    i.inject(Packet::Bytes(vec![0xf8]), clock(), None).unwrap();
    i.lose(1).unwrap();
    assert!(matches!(i.receive().unwrap(), Some(Item::Message(_))));
    i.inject(Packet::Bytes(vec![0xf8]), clock(), None).unwrap();
    assert!(matches!(i.receive().unwrap(), Some(Item::Diagnostic(_))));
    assert_eq!(i.snapshot().dropped_events, 2);
    assert_eq!(i.snapshot().dropped_packets, 1);
    assert!(i.receive().unwrap().is_none());
}
