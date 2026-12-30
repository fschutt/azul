use super::*;

fn at(secs: i64) -> UnixSecs<AnyClock> {
    UnixSecs::new(1_760_000_000 + secs)
}

#[test]
fn the_twenty_first_order_of_an_hour_is_told_and_only_once() {
    let mut watch = Watch::new();
    for second in 0..20 {
        assert_eq!(watch.saw(at(second)), None);
    }
    assert_eq!(watch.saw(at(20)), Some(Many { count: 21 }));
    for second in 21..500 {
        assert_eq!(watch.saw(at(second)), None, "it was told already");
    }
}

/// Twenty in every hour are in order, day after day. RED when the count goes on over the hour.
#[test]
fn an_order_counts_for_one_hour() {
    let mut watch = Watch::new();
    for number in 0..500 {
        assert_eq!(watch.saw(at(number * 180)), None);
    }
}

#[test]
fn the_next_flood_is_told_again() {
    let mut watch = Watch::new();
    let flood = |watch: &mut Watch, from: i64| -> usize {
        (0..30).filter_map(|n| watch.saw(at(from + n))).count()
    };
    assert_eq!(flood(&mut watch, 0), 1);
    assert_eq!(flood(&mut watch, 10_000), 1);
}

/// Somebody sets the clock of the operator's computer back after each order.
#[test]
fn a_clock_that_goes_back_does_not_begin_again() {
    let mut watch = Watch::new();
    let told = (0..30).filter_map(|n| watch.saw(at(-7_200 * n))).count();
    assert_eq!(told, 1);
}

#[test]
fn it_does_not_grow_without_end() {
    let mut watch = Watch::new();
    for _ in 0..5_000 {
        watch.saw(at(0));
    }
    assert_eq!(watch.seen.len(), KEPT);
}
