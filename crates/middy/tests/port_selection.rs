use middy::midi::select_port_index;

#[test]
fn names_match_in_full_with_only_star_as_a_wildcard() {
    let names = ["FLOW 8 MIDI", "Other", "Clavé", "Keys[1]", "Keys1", "Why?"];
    for (pattern, expected) in [
        ("FLOW* MIDI", 0),
        ("*8*", 0),
        ("F**8*M*I", 0),
        ("Clav*", 2),
        ("Keys[1]", 3),
        ("Why?", 5),
    ] {
        assert_eq!(
            select_port_index(names, Some(pattern)).unwrap(),
            expected,
            "{pattern}"
        );
    }
}

#[test]
fn selection_rejects_empty_ambiguous_and_missing_patterns() {
    assert_eq!(select_port_index(["first", "second"], None).unwrap(), 0);
    for (names, pattern) in [
        (vec![], None),
        (vec!["one"], Some("")),
        (vec!["same", "same"], Some("same")),
        (vec!["Grand Piano"], Some("Piano")),
        (vec!["Piano"], Some("piano")),
        (vec!["Keys1"], Some("Keys[1]")),
        (vec!["Keys1"], Some("Keys?")),
        (vec!["ABC"], Some("AB*BC")),
        (vec!["first", "second"], Some("*")),
        (vec!["one"], Some("two")),
        (vec!["Other"], Some("O[z-a]her")),
    ] {
        assert!(select_port_index(names, pattern).is_err());
    }
}
