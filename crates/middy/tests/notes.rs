use middy::{
    events::{InputItem, Payload},
    messages,
    messages::Message,
    notes::Tracker,
};

#[test]
fn sources_are_independent_and_loss_before_notes_remains_visible() {
    let mut tracker = Tracker::new(3).unwrap();
    let on = Payload::Message(messages::AnyMessage::NoteOn(
        messages::NoteOn::new(60)
            .and_then(|m| m.with_velocity(1))
            .and_then(|m| m.with_channel(1))
            .unwrap(),
    ));
    tracker
        .feed(&InputItem::Message(Box::new(
            on.clone().with_stream("left").unwrap(),
        )))
        .unwrap();
    tracker.invalidate("right");
    tracker
        .feed(&InputItem::Message(Box::new(
            on.clone().with_stream("right").unwrap(),
        )))
        .unwrap();
    tracker.invalidate("left");
    let report = tracker.snapshot();
    assert!(report.channels[0].notes.is_empty());
    assert!(report.channels[0].uncertain);
    assert_eq!(report.channels[1].notes[0].held, 1);
    assert_eq!(
        tracker.channel_states("right", None, 1),
        report.channels[1..]
    );
    assert!(tracker.channel_states("right", None, 2).is_empty());
    assert!(report.channels[1].uncertain);
    assert_eq!(report.boundaries, 2);
}

#[test]
fn source_and_channel_storage_are_bounded_without_eviction() {
    let mut tracker = Tracker::new(1).unwrap();
    let on = Payload::Message(messages::AnyMessage::NoteOn(
        messages::NoteOn::new(60)
            .and_then(|m| m.with_velocity(1))
            .and_then(|m| m.with_channel(1))
            .unwrap(),
    ));
    tracker
        .feed(&InputItem::Message(Box::new(
            on.clone().with_stream("first").unwrap(),
        )))
        .unwrap();
    tracker
        .feed(&InputItem::Message(Box::new(
            on.clone().with_stream("second").unwrap(),
        )))
        .unwrap();
    tracker
        .feed(&InputItem::Message(Box::new(
            on.clone().with_stream("first").unwrap(),
        )))
        .unwrap();
    let report = tracker.snapshot();
    assert_eq!(report.channels.len(), 1);
    assert_eq!(report.channels[0].notes[0].held, 2);
    assert_eq!(report.omitted_events, 1);
}

#[test]
fn note_names_round_trip_in_all_octave_conventions() {
    use middy::notes::{name, number};
    assert_eq!(name(60, None).unwrap(), "C4");
    assert_eq!(number("Db4", None).unwrap(), 61);
    for octave in 3..=5 {
        for note in 0..=127 {
            let text = name(note, Some(octave)).unwrap();
            assert_eq!(i64::from(number(&text, Some(octave)).unwrap()), note);
        }
    }
    assert!(number("G#9", None).is_err());
    assert!(name(-1, None).is_err());
}
