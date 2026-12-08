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
