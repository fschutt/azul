//! The command table: every command is named once, the keys are written as the platform writes
//! them, the commands that stand together in the ribbon have icons that differ (a phone shows the
//! icon alone).

use super::*;
use crate::schedule::RIBBON_REPEATS;

#[test]
fn the_command_table_names_every_command_once() {
    let _words = crate::l10n::in_english();
    let labels: Vec<String> = COMMANDS.iter().map(|c| c.label()).collect();
    let mut unique = labels.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), labels.len(), "{labels:?}");
    assert_eq!(Command::Show(Smart::Upcoming).shown_shortcut(false), "Ctrl+2");
    assert_eq!(Command::Show(Smart::Upcoming).shown_shortcut(true), "\u{2318}2");
    assert_eq!(Command::NewTask.shown_shortcut(true), "N / \u{2318}N");
    assert_eq!(Command::NewTask.category(), "Task");
}

#[test]
fn the_table_holds_no_command_twice() {
    for (i, a) in COMMANDS.iter().enumerate() {
        assert!(!COMMANDS[i + 1..].contains(a), "{a:?} stands twice");
    }
}

#[test]
fn the_ribbons_repeat_presets_are_commands_of_the_table() {
    for &n in &RIBBON_REPEATS {
        assert!(COMMANDS.contains(&Command::Repeat(n)), "preset {n}");
    }
}

#[test]
fn the_commands_of_a_ribbon_group_have_icons_that_differ() {
    let group_icons: [Vec<&str>; 3] = [
        RIBBON_REPEATS.iter().map(|&n| Command::Repeat(n).icon()).collect(),
        crate::nav::LAYOUTS.iter().map(|&l| Command::Layout(l).icon()).collect(),
        vec![Command::MoveUp.icon(), Command::MoveDown.icon(), Command::Flag.icon(), Command::Delete.icon()],
    ];
    for icons in group_icons {
        let mut unique = icons.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), icons.len(), "{icons:?}");
    }
}

#[test]
fn a_repeat_command_names_its_rule() {
    let _words = crate::l10n::in_english();
    assert_eq!(Command::Repeat(1).label(), "Repeat: Daily");
    assert_eq!(Command::Repeat(0).label(), "Repeat: Never");
}

#[test]
fn the_ribbons_repeat_shows_the_rule_of_the_task_also_one_it_does_not_offer() {
    let (choices, at) = repeat_choices(Some(3));
    assert_eq!((choices.len(), choices[at]), (RIBBON_REPEATS.len(), Some(3)));
    let custom = schedule::REPEATS.len() - 1;
    let (choices, at) = repeat_choices(Some(custom));
    assert_eq!((choices.len(), choices[at]), (RIBBON_REPEATS.len() + 1, Some(custom)));
    let (choices, at) = repeat_choices(None);
    assert_eq!((choices[at], choices[1]), (None, Some(0)), "several tasks: the name first, then the rules");
}

#[test]
fn an_entry_of_the_ribbons_repeat_sets_its_rule_and_the_one_that_shows_does_nothing() {
    let weekly = RIBBON_REPEATS.iter().position(|&n| schedule::REPEATS[n] == "aztasks-repeat-weekly").expect("weekly is offered");
    let rule = Command::Repeat(RIBBON_REPEATS[weekly]);
    assert_eq!(repeat_command(Some(0), weekly), Some(rule), "a task without a repeat");
    assert_eq!(repeat_command(Some(RIBBON_REPEATS[weekly]), weekly), None, "it is weekly already");
    assert_eq!(repeat_command(Some(RIBBON_REPEATS[weekly]), 0), Some(Command::Repeat(0)), "Never takes it away");
    // several tasks: the name of the control stands first and does nothing
    assert_eq!(repeat_command(None, 0), None);
    assert_eq!(repeat_command(None, weekly + 1), Some(rule));
    // a rule of the task's own shows as the last entry
    let custom = schedule::REPEATS.len() - 1;
    assert_eq!(repeat_command(Some(custom), RIBBON_REPEATS.len()), None);
    assert_eq!(repeat_command(Some(custom), weekly), Some(rule));
    assert_eq!(repeat_command(Some(0), 99), None);
}
