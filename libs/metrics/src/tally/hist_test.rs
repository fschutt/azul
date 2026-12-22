use super::{
    dice::Dice,
    hist::{band, Hist, BANDS, BORDERS},
};

#[test]
fn the_borders_rise_by_half_a_power_of_two() {
    assert_eq!(BORDERS[..5], [16, 22, 32, 45, 64]);
    assert!(BORDERS.windows(2).all(|two| two[1] > two[0] && two[1] * 100 <= two[0] * 146), "{BORDERS:?}");
    // 13 hours and a half.
    assert_eq!(BORDERS[BANDS - 1] / 3_600_000_000, 13);
}

#[test]
fn a_time_falls_into_the_band_that_ends_at_or_after_it() {
    for (time, want) in [(0, 0), (16, 0), (17, 1), (22, 1), (23, 2), (32, 2), (33, 3), (u64::MAX, BANDS - 1)] {
        assert_eq!(band(time), want, "{time}");
    }
}

#[test]
fn a_median_of_many_times_is_near_the_real_one() {
    let mut dice = Dice(1);
    let mut hist = Hist::default();
    let mut all: Vec<u64> = (0..20_000).map(|_| 2_000 + dice.below(8_000)).collect();
    all.iter().for_each(|time| hist.count(*time));
    all.sort_unstable();
    // No time is over 10,000 and the last band ends at 11,584, so the 99 % is the worst of them.
    for (percent, most) in [(25u64, 5), (50, 5), (95, 15), (99, 41)] {
        let real = all[usize::try_from(20_000 * percent / 100 - 1).unwrap()];
        let read = hist.at(percent).unwrap();
        assert!(read.abs_diff(real) * 100 < real * most, "{percent} %: {read} for {real}");
    }
}

#[test]
fn nothing_counted_has_no_median_and_the_last_band_says_at_least() {
    assert_eq!(Hist::default().at(50), None);
    let mut hist = Hist::default();
    hist.count(u64::MAX);
    assert_eq!(hist.at(50), Some(BORDERS[BANDS - 2]));
    let mut one = Hist::default();
    one.count(100);
    assert_eq!(one.at(0), one.at(1));
    assert_eq!(one.at(100), Some(128));
}

#[test]
fn a_sum_near_the_greatest_number_does_not_overflow() {
    let mut hist = Hist(Box::new([u64::MAX; BANDS]));
    hist.count(1);
    hist.add(&hist.clone());
    assert_eq!(hist.total(), u64::MAX);
    assert!(hist.at(95).is_some());
}
