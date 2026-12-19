//! The registered commands of the band's bar: one name each, an action for every one, and the words a person would type.

use azul_appkit::command_bar_rules::check;

use super::*;

#[test]
fn every_command_has_its_own_name_and_an_action_that_is_its_position_and_runs() {
    assert_eq!(COMMANDS.len(), ACTIONS.len());
    for (i, command) in COMMANDS.iter().enumerate() {
        assert_eq!(command.action, i, "{}", command.name);
        assert!(action_of(command.action).is_some());
    }
    assert_eq!(action_of(ACTIONS.len()), None);
}

#[test]
fn the_table_has_no_problem_the_kit_knows_of() {
    assert_eq!(check(&COMMANDS), Vec::<String>::new());
}

#[test]
fn a_name_finds_the_command() {
    let run = |typed: &str| COMMANDS.iter().find(|c| c.name == typed).and_then(|c| action_of(c.action));
    assert_eq!(run("bold"), Some(Action::Bold));
    assert_eq!(run("percent"), Some(Action::FormatPercent));
    assert_eq!(run("fill green"), Some(Action::FillGreen));
    assert_eq!(run("fill"), Some(Action::FillYellow), "the exact name is not the longer one");
    assert_eq!(run("new sheet"), Some(Action::InsertSheet));
    assert_eq!(run("chart"), Some(Action::Chart));
    assert_eq!(run("collaboration"), Some(Action::ToggleCollab));
    assert_eq!(run("flow"), Some(Action::SetViewMode(ViewMode::Flow)));
    assert_eq!(run("page layout"), Some(Action::SetViewMode(ViewMode::Pages)));
    assert_eq!(run("merge"), Some(Action::MergeCenter));
    assert_eq!(run("no borders"), Some(Action::BordersNone));
    assert_eq!(run("fewer decimals"), Some(Action::DecimalLess));
    assert_eq!(run("unknown"), None);
}
