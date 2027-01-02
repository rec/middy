use middy::{
    events::{InputItem, Payload},
    messages,
    messages::Message,
    notes::Tracker,
};

#[test]
fn transpose_applies_inclusive_bounds_to_the_result() {
    use middy::{notes, NoteOverflow, NoteRangeError};
    let low = NoteOverflow::Drop.with_range("C4", 127).unwrap();
    let high = NoteOverflow::Drop.with_range(0, notes::B4).unwrap();
    assert_eq!(notes::B3.transpose_with(1, low).unwrap(), Some(notes::C4));
    assert_eq!(notes::C5.transpose_with(-1, high).unwrap(), Some(notes::B4));
    assert_eq!(notes::C4.transpose_with(-1, low).unwrap(), None);
    assert_eq!(notes::B4.transpose_with(1, high).unwrap(), None);
    let single = NoteOverflow::Clip.with_range(61, 61).unwrap();
    assert_eq!(
        notes::C4.transpose_with(20, single).unwrap(),
        Some(notes::Db4)
    );
    assert_eq!(
        notes::Db4
            .transpose_with(0, single)
            .unwrap()
            .unwrap()
            .name(),
        "Db4"
    );
    let strict = NoteOverflow::Fail.with_range(60, 71).unwrap();
    assert_eq!(
        notes::B4.transpose_with(1, strict),
        Err(NoteRangeError {
            number: 72,
            min: 60,
            max: 71
        })
    );
}

#[test]
fn fold_uses_whole_octaves_even_for_extreme_shifts() {
    use middy::{notes, NoteOverflow};
    let register = NoteOverflow::Fold.with_range("C4", notes::B4).unwrap();
    for shift in [i64::MIN, -35, -1, 0, 11, 12, 50, i64::MAX] {
        let note = notes::C4.transpose_with(shift, register).unwrap().unwrap();
        assert_eq!(note.number(), 60 + shift.rem_euclid(12) as u8);
    }
    assert!(NoteOverflow::Fold.with_range(60, 70).is_err());
    assert!(NoteOverflow::Drop.with_range(61, 60).is_err());
    assert!(NoteOverflow::Clip.with_range(-1, 127).is_err());
    assert!(NoteOverflow::Fail.with_range(0, 128).is_err());
}

#[test]
fn transpose_handles_overflow_without_losing_pitch_class() {
    use middy::{Note, NoteOverflow, NoteRangeError};
    for (number, shift, folded, clipped) in [
        (127, 2, 117, 127),
        (0, -2, 10, 0),
        (60, 68, 116, 127),
        (60, -61, 11, 0),
        (127, i64::MAX, 122, 127),
        (0, i64::MIN, 4, 0),
    ] {
        let note = Note::new(number).unwrap();
        assert_eq!(note.transpose(shift), None);
        assert_eq!(note.transpose_with(shift, NoteOverflow::Drop), Ok(None));
        assert_eq!(
            note.transpose_with(shift, NoteOverflow::Fold).unwrap(),
            Some(Note::new(folded).unwrap())
        );
        assert_eq!(
            note.transpose_with(shift, NoteOverflow::Clip).unwrap(),
            Some(Note::new(clipped).unwrap())
        );
        assert_eq!(
            note.transpose_with(shift, NoteOverflow::Fail),
            Err(NoteRangeError {
                number: i128::from(number) + i128::from(shift),
                min: 0,
                max: 127,
            })
        );
    }
}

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
    assert_eq!(report.channels[1].notes[0].note.name(), "C4");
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
fn grouped_reset_only_invalidates_existing_and_future_channels_in_its_group() {
    let mut tracker = Tracker::default();
    let attack = messages::NoteOn::new(60).unwrap().with_channel(1).unwrap();
    for group in [1, 2] {
        let payload = Payload::from(attack.clone().with_group(group).unwrap());
        tracker.feed(&payload.with_stream("keys").unwrap()).unwrap();
    }
    let reset = messages::SystemReset::new().unwrap().with_group(1).unwrap();
    let reset = Payload::from(reset).with_stream("keys").unwrap();
    tracker.feed(&reset).unwrap();
    for group in [1, 2] {
        let payload = Payload::from(
            attack
                .clone()
                .with_group(group)
                .unwrap()
                .with_channel(2)
                .unwrap(),
        );
        tracker.feed(&payload.with_stream("keys").unwrap()).unwrap();
    }
    assert!(tracker.channel_states("keys", Some(1), 1)[0]
        .notes
        .is_empty());
    assert_eq!(
        tracker.channel_states("keys", Some(2), 1)[0].notes[0].held,
        1
    );
    for channel in [1, 2] {
        assert!(tracker.channel_states("keys", Some(1), channel)[0].uncertain);
        assert!(!tracker.channel_states("keys", Some(2), channel)[0].uncertain);
    }
    assert_eq!(tracker.snapshot().boundaries, 1);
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
fn note_names_round_trip_in_all_conventions() {
    use middy::{Note, NoteNamer};
    for middle in 3..=5 {
        for flats in [false, true] {
            for unicode in [false, true] {
                let namer = NoteNamer::new(middle, flats, unicode).unwrap();
                for n in 0..=127 {
                    let note = Note::new(n).unwrap();
                    assert_eq!(namer.parse(&namer.name(&note)).unwrap(), note);
                }
            }
        }
    }
    assert!(NoteNamer::new(2, false, true).is_err());
}

#[test]
fn written_spelling_survives_messages_but_not_wire_encoding() {
    use middy::{Note, NoteOn, PrimitiveMessage};
    let pitch = Note::new("db4").unwrap();
    let on = NoteOn::new(&pitch).unwrap().with_channel(1).unwrap();
    assert_eq!(on.note().name(), "Db4");
    assert_eq!(on.note().to_string(), "C♯4");
    assert_eq!(on, NoteOn::new("C#4").unwrap().with_channel(1).unwrap());
    assert_eq!(on.encode().unwrap(), [0x90, 61, 90]);
    assert_eq!(NoteOn::new_midi2("D♭4").unwrap().note().name(), "D♭4");
    assert_eq!(
        messages::PerNotePitchBend::new(1, 1, "D♭4", 0)
            .unwrap()
            .note()
            .name(),
        "D♭4"
    );
}

#[test]
fn accidentals_and_arithmetic_cross_octaves() {
    use middy::{notes, Note};
    assert_eq!(notes::Cs4.name(), "C♯4");
    assert_eq!(notes::Cs4, notes::db4);
    assert_eq!(notes::C_1, 0);
    assert_eq!(notes::Css4, notes::D4);
    assert_eq!(Note::new("C_1").unwrap(), 0);
    let b = Note::new("Bs3").unwrap();
    assert_eq!(b.name(), "B♯3");
    assert_eq!(b.octave(), 3);
    assert_eq!(b.pitch_class(), 0);
    assert_eq!(b.transpose(7).unwrap().spell('F').unwrap().name(), "F𝄪4");
    assert_eq!(Note::new("A𝄫4").unwrap().distance(&b), 7);
    assert_eq!(Note::new("F##4").unwrap().unicode().name(), "F𝄪4");
    assert_eq!(Note::new("Abb4").unwrap().accidental(), -2);
    assert!(b.transpose(i64::MAX).is_none());
    for name in ["C#b4", "G#9", "Cb-1", "C+4", "C", "H4"] {
        assert!(Note::new(name).is_err())
    }
}

#[test]
fn transposition_keeps_middle_c_convention() {
    for middle_c in [3, 5] {
        let namer = middy::NoteNamer::new(middle_c, true, false).unwrap();
        let note = namer.parse(&format!("Db{middle_c}")).unwrap();
        assert_eq!(note.transpose(0).unwrap().name(), note.name());
        let shifted = note.transpose(12).unwrap();
        assert_eq!(shifted.number(), 73);
        assert_eq!(shifted.name(), format!("C♯{}", middle_c + 1));
        assert_eq!(shifted.middle_c(), middle_c);
    }
}
