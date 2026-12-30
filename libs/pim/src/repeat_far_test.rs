//! A shared list can hold any number in a repeat: ticking the task off ends no program.

use super::*;
use crate::task::{minutes_before, task_from_json, task_to_json, Reminder, Task};

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn a_repeat_that_leaves_the_calendar_has_no_next_date() {
    let today = day(2026, 10, 1);
    for unit in Unit::ALL {
        for every in [4_000_000_000, u32::MAX, 3_000_000] {
            let rule = Repeat::new(every, unit);
            assert_eq!(rule.next_after(today), None, "every {every} {unit:?}");
            assert_eq!(next_occurrence(&rule, today, today, today), None);
            assert_eq!(rule.on_weekdays(&[Weekday::Mon]).next_after(today), None);
        }
    }
    assert_eq!(Repeat::daily().next_after(day(9999, 12, 31)), None);
    // far, but there
    assert_eq!(Repeat::new(1_000, Unit::Year).next_after(today), Some(day(3026, 10, 1)));
}

#[test]
fn a_shared_task_with_any_number_in_it_is_ticked_off() {
    let now = day(2026, 10, 1).and_hms_opt(9, 0, 0).unwrap();
    let mut task = Task::new(
        "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a".to_string(),
        "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3".to_string(),
        "Water the ferns".to_string(),
        now,
    );
    task.due = Some(now.date());
    task.repeat = Some(Repeat::new(4_000_000_000, Unit::Day));
    task.reminder = Some(Reminder::Before(i64::MAX));
    let mut read = task_from_json(&task_to_json(&task)).unwrap();
    assert_eq!(read.complete("1".to_string(), now, now.and_utc()), None, "there is no next date");
    assert!(read.is_done());
    assert_eq!(minutes_before(now, i64::MAX), now);
    assert_eq!(minutes_before(now, 15), day(2026, 10, 1).and_hms_opt(8, 45, 0).unwrap());
}

#[test]
fn a_day_outside_the_calendar_is_not_read() {
    let now = day(2026, 10, 1).and_hms_opt(9, 0, 0).unwrap();
    let mut task = Task::new(
        "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a".to_string(),
        "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3".to_string(),
        "Water the ferns".to_string(),
        now,
    );
    task.due = Some(now.date());
    let json = task_to_json(&task).replace("\"due\": \"2026-10-01\"", "\"due\": \"+262142-12-31\"");
    assert!(json.contains("+262142"), "{json}");
    assert!(task_from_json(&json).is_err());
}
