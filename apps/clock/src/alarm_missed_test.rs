//! An alarm the computer slept through, or that came due while AzClock was closed.

use chrono::{TimeZone, Utc};
use chrono_tz::Europe::Berlin;

use super::*;

fn utc(d: u32, h: u32, mi: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 10, d, h, mi, 0).single().expect("a moment")
}

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, d).expect("a day")
}

#[test]
fn a_one_time_alarm_that_was_missed_switches_itself_off() {
    // 07:00 CEST is 05:00 UTC.
    let mut alarm = Alarm::new("a", 7, 0, day(5));
    assert!(!alarm.let_go(utc(5, 4, 0), &Berlin), "still to come");
    assert!(!alarm.let_go(utc(5, 5, 20), &Berlin), "late, and it still rings");
    assert!(alarm.due(utc(5, 5, 20), &Berlin).is_some());
    assert!(alarm.let_go(utc(5, 6, 0), &Berlin));
    assert!(!alarm.enabled);
}

#[test]
fn a_repeating_alarm_that_was_missed_stays_on() {
    let mut alarm = Alarm::new("a", 7, 0, day(5)).repeating("FREQ=DAILY");
    assert!(!alarm.let_go(utc(5, 9, 0), &Berlin));
    assert_eq!(alarm.next_ring(utc(5, 9, 0), &Berlin), Some(utc(6, 5, 0)));
}

#[test]
fn a_snooze_that_ended_long_ago_does_not_ring() {
    let mut alarm = Alarm::new("a", 7, 0, day(5));
    let ring = alarm.due(utc(5, 5, 0), &Berlin).expect("it rings");
    alarm.rang(ring);
    alarm.snooze(utc(5, 5, 1), 10);
    assert!(alarm.due(utc(5, 5, 11), &Berlin).is_some());
    assert_eq!(alarm.due(utc(6, 9, 0), &Berlin), None, "a day later");
    assert!(alarm.let_go(utc(6, 9, 0), &Berlin));
    assert_eq!((alarm.snoozed_until, alarm.enabled), (None, false));
}
