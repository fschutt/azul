//! The table of the bar's commands and what its words run.

use azul_appkit::command_bar_rules;

use super::*;
use crate::schedule::RIBBON_REPEATS;

#[test]
fn the_table_has_no_problem_the_kit_can_name() {
    assert_eq!(command_bar_rules::check(&BAR), Vec::<String>::new());
}

#[test]
fn every_row_has_an_icon_a_title_and_one_action_and_runs_a_command() {
    let mut seen: Vec<usize> = Vec::new();
    for row in &BAR {
        assert!(!row.icon.is_empty(), "{} has no icon", row.name);
        assert!(row.title.starts_with("aztasks-"), "{} has no title key", row.name);
        assert!(!seen.contains(&row.action), "{} repeats an action", row.name);
        seen.push(row.action);
        // the first word of a choice, or none
        let words = match row.args {
            Args::Choice(choices) => choices[0],
            _ => "",
        };
        assert!(command_of(row.action, words).is_ok(), "{} runs nothing", row.name);
    }
}

#[test]
fn the_repeat_words_are_the_presets_of_the_ribbon() {
    let mut presets: Vec<usize> = REPEAT_WORDS.iter().map(|(_, preset)| *preset).collect();
    presets.sort_unstable();
    let mut ribbon = RIBBON_REPEATS.to_vec();
    ribbon.sort_unstable();
    assert_eq!(presets, ribbon);
    assert_eq!(command_of(id::REPEAT, "Weekly"), Ok(Command::Repeat(3)));
    assert_eq!(command_of(id::REPEAT, "sometimes"), Err("aztasks-bar-repeat-word"));
}

#[test]
fn the_show_words_name_the_smart_lists_in_the_order_of_the_navigation_pane() {
    assert_eq!(SHOW_WORDS.len(), Smart::ALL.len());
    for (word, smart) in SHOW_WORDS.iter().zip(Smart::ALL) {
        assert_eq!(command_of(id::SHOW, word), Ok(Command::Show(smart)), "{word}");
    }
    assert_eq!(command_of(id::SHOW, "nothing"), Err("aztasks-bar-show-word"));
}

#[test]
fn a_choice_row_lists_the_words_command_of_takes() {
    for row in &BAR {
        let Args::Choice(choices) = row.args else {
            continue;
        };
        for word in choices {
            assert!(command_of(row.action, word).is_ok(), "/{} {word}", row.name);
        }
    }
    assert_eq!(command_of(id::LAYOUT, "board"), Ok(Command::Layout(Layout::Board)));
    assert_eq!(command_of(id::SORT, "priority"), Ok(Command::Sort(SortMode::Priority)));
    assert_eq!(command_of(id::SORT, "size"), Err("aztasks-bar-sort-word"));
    assert_eq!(command_of(id::MODE, "dark"), Ok(Command::ModeDark));
    assert_eq!(command_of(id::THEME, "tall"), Err("aztasks-bar-theme-word"));
    assert_eq!(command_of(id::LAYOUT, "grid"), Err("aztasks-bar-layout-word"));
    assert_eq!(command_of(999, ""), Err("aztasks-bar-unknown"));
}

#[test]
fn the_commands_that_act_on_the_selected_tasks_wait_while_none_is_selected() {
    for name in ["complete", "flag", "delete", "move up", "due today", "repeat"] {
        let row = BAR.iter().find(|r| r.name == name).expect("a row");
        assert!(needs_selection(row.action), "{name}");
    }
    for name in ["new task", "show", "layout", "import", "settings"] {
        let row = BAR.iter().find(|r| r.name == name).expect("a row");
        assert!(!needs_selection(row.action), "{name}");
    }
}
