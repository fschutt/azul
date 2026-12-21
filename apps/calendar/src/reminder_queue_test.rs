//! Two reminders at one time are both shown, one after the other.

use super::*;

#[test]
fn a_reminder_that_came_due_with_another_is_shown_once_that_one_is_dismissed() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
    let mut waiting: VecDeque<(String, NaiveDate)> = ["standup", "deleted", "dentist"]
        .into_iter()
        .map(|id| (id.to_string(), day))
        .collect();
    let is_there = |id: &str| id != "deleted";
    assert_eq!(next_reminder(&mut waiting, is_there), Some((String::from("standup"), day)));
    assert_eq!(next_reminder(&mut waiting, is_there), Some((String::from("dentist"), day)));
    assert_eq!(next_reminder(&mut waiting, is_there), None);
}
