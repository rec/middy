//! A separate test process keeps changes to the global tempo out of other tests.
use middy::{testing, Beats, Output, Rest, TimedNote};
use std::time::Duration;

#[test]
fn outputs_inherit_tempo_and_snapshot_it_before_reading_the_source() {
    let mut live = Output::new();
    let mut output = testing::Output::new();
    assert_eq!(middy::bpm(), None);
    assert_eq!(output.bpm(), 120.into());
    middy::set_bpm(60).unwrap();
    assert!(middy::set_bpm(0).is_err());
    assert!(middy::set_bpm(-1).is_err());
    assert_eq!(middy::bpm(), Some(60.into()));
    assert_eq!(live.bpm(), 60.into());
    assert_eq!(live.bpm_override(), None);
    live.set_bpm(90).unwrap();

    let source = std::iter::once_with(|| {
        middy::set_bpm(240).unwrap();
        Rest::new(Beats::from(1))
    });
    let note = || TimedNote::new(Beats::from(1), 60).unwrap();
    output
        .send((source, note(), Rest::new(Duration::from_millis(100))))
        .unwrap();
    assert_eq!(output.clock().now_ns(), 2_100_000_000);
    output.send(note()).unwrap();
    assert_eq!(output.clock().now_ns(), 2_350_000_000);
    assert_eq!(live.bpm(), 90.into());
    live.clear_bpm();
    assert_eq!(live.bpm(), 240.into());
    middy::clear_bpm();
    assert_eq!(middy::bpm(), None);
    assert_eq!(live.bpm(), 120.into());
    assert_eq!(output.bpm(), 120.into());
}
