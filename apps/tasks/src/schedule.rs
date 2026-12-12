//! A task's schedule as the window offers it, without the window: the repeat presets (the Preview's
//! Schedule details and the ribbon's Repeat group both pick from them), the rule a preset sets on a
//! task, and the first day of next week. Plain Rust over the PIM crate's types: its tests
//! (`schedule_test.rs`) run anywhere the crate does.

use chrono::{Datelike, Duration, NaiveDate, Weekday};

use crate::{
    model::Task,
    recur::{Repeat, Unit},
};

/// The repeat control's presets (keys of the resources); the last opens the editor.
pub static REPEATS: [&str; 8] = [
    "aztasks-repeat-never",
    "aztasks-repeat-daily",
    "aztasks-repeat-weekdays",
    "aztasks-repeat-weekly",
    "aztasks-repeat-two-weeks",
    "aztasks-repeat-monthly",
    "aztasks-repeat-yearly",
    "aztasks-repeat-custom",
];

/// The presets of the ribbon's Repeat group: the ones that are a rule at once (Custom needs the
/// editor, which is behind the Preview's Schedule button).
pub static RIBBON_REPEATS: [usize; 6] = [0, 1, 2, 3, 5, 6];

/// Which preset a rule is (`REPEATS.len() - 1` for any other rule).
#[must_use]
pub fn repeat_preset(rule: Option<&Repeat>) -> usize {
    let Some(r) = rule else {
        return 0;
    };
    let plain_week = r.weekdays.len() <= 1;
    match (r.unit, r.every, r.from_completion) {
        (_, _, true) => 7,
        (Unit::Day, 1, _) => 1,
        (Unit::Week, 1, _) if r.is_weekdays() => 2,
        (Unit::Week, 1, _) if plain_week => 3,
        (Unit::Week, 2, _) if r.weekdays.is_empty() => 4,
        (Unit::Month, 1, _) => 5,
        (Unit::Year, 1, _) => 6,
        _ => 7,
    }
}

/// The rule preset `index` sets on a task due on `due`.
#[must_use]
pub fn preset_repeat(index: usize, due: NaiveDate) -> Option<Repeat> {
    let rule = match index {
        1 => Repeat::daily(),
        2 => Repeat::weekdays(),
        3 => Repeat::weekly().on_weekdays(&[due.weekday()]),
        4 => Repeat::new(2, Unit::Week),
        5 => Repeat::monthly(),
        6 => Repeat::yearly(),
        _ => return None,
    };
    Some(rule.anchored(due))
}

/// Sets preset `index` (not Custom) on `task` on `today`: the rule counts from the task's due day (or
/// today); a task with no due date gets the first day the rule falls on. "Never" takes the repeat away.
pub fn apply_repeat_preset(task: &mut Task, index: usize, today: NaiveDate) {
    let due = task.due.unwrap_or(today);
    task.repeat = preset_repeat(index, due);
    if let Some(rule) = &task.repeat {
        if task.due.is_none() {
            task.due = Some(rule.first_on_or_after(today));
        }
    }
}

/// The first day of next week (`start` is the week start of the settings).
#[must_use]
pub fn next_week(today: NaiveDate, start: Weekday) -> NaiveDate {
    let back = (7 + today.weekday().num_days_from_monday() - start.num_days_from_monday()) % 7;
    today - Duration::days(i64::from(back)) + Duration::days(7)
}

#[cfg(test)]
#[path = "schedule_test.rs"]
mod schedule_test;
