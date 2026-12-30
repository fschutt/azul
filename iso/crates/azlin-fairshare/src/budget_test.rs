use azlin_proto::time::days_from_civil;
use azlin_proto::units::{ByteSize, NodeClock, Throughput, UnixSecs};

use super::{BudgetRules, DownloadBudget, MonthKey};
use crate::plan::{Pace, SlowRate};

const SLOW: SlowRate = SlowRate::fixed(Throughput::mb_per_sec(2));

fn rules(quota: ByteSize) -> BudgetRules {
    BudgetRules {
        quota,
        factor: 3,
        slow: SLOW,
    }
}

/// The last second of a day.
fn end_of(year: i64, month: u32, day: u32) -> UnixSecs<NodeClock> {
    UnixSecs::new(days_from_civil(year, month, day) * 86_400 + 86_399)
}

#[test]
fn a_month_ends_with_its_last_second() {
    let last = end_of(2026, 12, 31);
    let next = UnixSecs::<NodeClock>::new(last.get() + 1);
    assert!(MonthKey::of(next) > MonthKey::of(last));
    assert_eq!(MonthKey::of(next), MonthKey::of(end_of(2027, 1, 30)));
    assert!(MonthKey::of(end_of(2028, 3, 1)) > MonthKey::of(end_of(2028, 2, 29)));
}

#[test]
fn f18_the_first_byte_beyond_three_times_the_plan_makes_downloads_slow() {
    let december = MonthKey::of(end_of(2026, 12, 1));
    let mut budget = DownloadBudget::new(rules(ByteSize::gib(50)), december, ByteSize::ZERO);
    budget.add(december, ByteSize::gib(150));
    assert_eq!(budget.pace(december), Pace::Free);
    budget.add(december, ByteSize::new(1));
    assert_eq!(budget.pace(december), Pace::AtMost(SLOW));

    // a bigger plan helps at once, and what was downloaded stays counted
    budget.change(rules(ByteSize::gib(100)));
    assert_eq!(budget.pace(december), Pace::Free);
    budget.change(rules(ByteSize::gib(50)));
    assert_eq!(budget.pace(december), Pace::AtMost(SLOW));
}

#[test]
fn f18_a_new_month_begins_at_zero_and_a_wrong_clock_does_not() {
    let november = MonthKey::of(end_of(2026, 11, 5));
    let december = MonthKey::of(end_of(2026, 12, 5));
    let january = MonthKey::of(end_of(2027, 1, 5));
    let mut budget = DownloadBudget::new(rules(ByteSize::gib(1)), december, ByteSize::gib(4));
    assert_eq!(
        budget.pace(december),
        Pace::AtMost(SLOW),
        "what the rows said counts"
    );

    assert_eq!(budget.pace(november), Pace::AtMost(SLOW));
    budget.add(november, ByteSize::gib(1));
    assert_eq!(budget.so_far(), (december, ByteSize::gib(5)));

    assert_eq!(budget.pace(january), Pace::Free);
    budget.add(january, ByteSize::gib(1));
    assert_eq!(budget.so_far(), (january, ByteSize::gib(1)));
    assert_eq!(budget.pace(january), Pace::Free);
}
