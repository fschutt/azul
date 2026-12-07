//! The repeat presets read back as themselves, a preset sets its rule on a task, next week starts on
//! the week start of the settings.

use super::*;

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn every_repeat_preset_reads_back_as_itself() {
    let due = day(2026, 10, 1);
    for (index, name) in REPEATS.iter().enumerate().take(REPEATS.len() - 1).skip(1) {
        let rule = preset_repeat(index, due);
        assert_eq!(repeat_preset(rule.as_ref()), index, "{name}");
    }
    assert_eq!(repeat_preset(None), 0);
    assert_eq!(preset_repeat(0, due), None);
    assert_eq!(
        repeat_preset(Some(&Repeat::new(3, Unit::Day))),
        REPEATS.len() - 1,
        "every 3 days is a custom rule"
    );
    assert_eq!(
        repeat_preset(Some(&Repeat::daily().counting_from_completion(true))),
        REPEATS.len() - 1
    );
}

#[test]
fn next_week_starts_on_the_week_start_setting() {
    let thursday = day(2026, 10, 1);
    assert_eq!(next_week(thursday, Weekday::Mon), day(2026, 10, 5));
    assert_eq!(next_week(thursday, Weekday::Sun), day(2026, 10, 4));
    assert_eq!(next_week(day(2026, 10, 5), Weekday::Mon), day(2026, 10, 12));
}

#[test]
fn the_ribbons_presets_are_rules_at_once_and_skip_every_two_weeks_and_custom() {
    assert!(RIBBON_REPEATS.iter().all(|&i| i < REPEATS.len() - 1), "Custom needs the editor");
    assert!(!RIBBON_REPEATS.contains(&4), "every 2 weeks is the editor's");
    assert_eq!(RIBBON_REPEATS[0], 0, "Never first");
}

fn task() -> Task {
    Task::new("a".into(), "work".into(), "Rent".into(), day(2026, 10, 1).and_hms_opt(9, 0, 0).unwrap())
}

#[test]
fn a_preset_counts_from_the_due_day_and_gives_a_task_without_one_the_first_day() {
    let today = day(2026, 10, 1);
    let mut t = task();
    t.due = Some(day(2026, 10, 7));
    apply_repeat_preset(&mut t, 1, today);
    assert_eq!(repeat_preset(t.repeat.as_ref()), 1);
    assert_eq!(t.due, Some(day(2026, 10, 7)), "the due day stays");

    let mut undated = task();
    apply_repeat_preset(&mut undated, 3, today);
    assert_eq!(repeat_preset(undated.repeat.as_ref()), 3);
    assert!(undated.due.is_some_and(|d| d >= today), "a repeating task is due on a day the rule falls on");
}

#[test]
fn never_takes_the_repeat_away_and_leaves_the_due_day() {
    let today = day(2026, 10, 1);
    let mut t = task();
    t.due = Some(day(2026, 10, 7));
    apply_repeat_preset(&mut t, 1, today);
    assert!(t.repeat.is_some());
    apply_repeat_preset(&mut t, 0, today);
    assert_eq!(t.repeat, None);
    assert_eq!(t.due, Some(day(2026, 10, 7)));
}
