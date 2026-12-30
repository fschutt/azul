use azlin_regbase::LeaderTime;
use azlin_seams::RestoreEpoch;
use azlin_space_log::{EntryNumber, MOST_LEFT_OUT};
use azlin_wire::ids::HeadNumber;

use super::{clocks_agree, head_after, next, NUMBER_MOST};

fn at(secs: u64) -> LeaderTime {
    LeaderTime::from_secs(secs)
}

fn head(number: u64) -> HeadNumber {
    HeadNumber::new(number).expect("a number from 1 on")
}

fn entry(number: u64) -> EntryNumber {
    EntryNumber::new(number).expect("a number from 1 on")
}

#[test]
fn a_restore_has_the_number_of_its_second() {
    let friday = at(1_900_000_000);
    let first = next(friday, RestoreEpoch::ZERO).expect("a number");
    assert_eq!(first.get(), 1_900_000_000);
    // the next one in the same second, or with a clock that was set back by an hour
    for now in [friday, at(1_900_000_000 - 3_600)] {
        assert_eq!(next(now, first).expect("a number").get(), 1_900_000_001);
    }
    assert_eq!(next(friday, RestoreEpoch::new(u64::MAX)), None);
    assert_eq!(next(friday, NUMBER_MOST), None);
    assert_eq!(next(at(NUMBER_MOST.get() + 1), RestoreEpoch::ZERO), None);
}

#[test]
fn clocks_that_are_ten_minutes_apart_are_the_last_ones_that_agree() {
    let now = 1_900_000_000;
    for (other, agree) in [(now, true), (now + 600, true), (now - 600, true)] {
        assert_eq!(clocks_agree(at(now), at(other)), agree);
    }
    for other in [now + 601, now - 601, 0] {
        assert!(!clocks_agree(at(now), at(other)));
        assert!(!clocks_agree(at(other), at(now)));
    }
}

#[test]
fn the_heads_go_on_above_everything_that_was_named() {
    assert_eq!(head_after(head(9), entry(9), None), Some(head(10)));
    assert_eq!(
        head_after(head(9), entry(9), Some(entry(4))),
        Some(head(10))
    );
    assert_eq!(
        head_after(head(9), entry(9), Some(entry(30))),
        Some(head(31))
    );
    // The space was set back before: head 12 points to entry 9.
    assert_eq!(head_after(head(12), entry(9), None), Some(head(13)));
}

#[test]
fn no_head_gets_a_number_that_no_device_follows() {
    let last = head(MOST_LEFT_OUT);
    assert_eq!(
        head_after(last, entry(1), None),
        Some(head(MOST_LEFT_OUT + 1))
    );
    assert_eq!(head_after(head(MOST_LEFT_OUT + 1), entry(1), None), None);
    // A head never stands below its entry.
    assert_eq!(head_after(head(3), entry(9), None), None);
    assert_eq!(head_after(head(u64::MAX), entry(u64::MAX), None), None);
}
