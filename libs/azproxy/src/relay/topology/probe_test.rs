use super::*;

fn at(number: u64) -> Position {
    let text = format!("0-1-{number}");
    Position::mariadb(&text, &text, "").unwrap()
}

#[test]
fn a_replica_is_as_far_behind_as_the_first_write_it_does_not_have() {
    let mut history = History::default();
    assert_eq!(history.lag_ms(0, &at(1)), None, "nothing is known of the primary");
    for second in 0..10u64 {
        history.add(second * 1_000, &at(second * 10));
    }
    assert_eq!(history.lag_ms(9_500, &at(90)), Some(0));
    assert_eq!(history.lag_ms(9_500, &at(200)), Some(0));
    assert_eq!(history.lag_ms(9_500, &at(89)), Some(0), "90 was seen with the last answer");
    assert_eq!(history.lag_ms(9_500, &at(45)), Some(4_000), "50 was seen at 5 s");
    assert_eq!(history.lag_ms(99_000, &at(45)), Some(4_000), "the primary is dead: nothing new is missing");
    history.samples.pop_front();
    assert_eq!(history.lag_ms(9_500, &at(5)), None, "behind everything that is kept");
}

#[test]
fn a_quiet_primary_does_not_make_a_replica_look_old() {
    let mut history = History::default();
    history.add(0, &at(5));
    history.add(60_000, &at(5));
    assert_eq!(history.lag_ms(60_000, &at(5)), Some(0));
}

#[test]
fn a_busy_primary_does_not_push_the_old_positions_out() {
    let mut history = History::default();
    for write in 0..5_000u64 {
        history.add(write, &at(write + 1));
    }
    assert!(history.samples.len() <= 6, "{}", history.samples.len());
    assert_eq!(history.lag_ms(5_000, &at(5_000)), Some(0));
    let behind = history.lag_ms(5_000, &at(2_500)).unwrap();
    assert!((2_500..=3_500).contains(&behind), "at most a second too much: {behind}");
}
