//! The commands of the band's bar.

use azul_appkit::command_bar_rules::check;

use super::*;

#[test]
fn every_command_has_its_own_name_and_an_action_that_is_its_position_and_runs_something() {
    for (i, command) in COMMANDS.iter().enumerate() {
        assert_eq!(command.action, i, "{}", command.name);
        assert!(command_of(command.action).is_some(), "{}", command.name);
    }
    assert!(command_of(COMMANDS.len()).is_none());
}

#[test]
fn the_table_has_no_problem_the_kit_knows_of() {
    assert_eq!(check(&COMMANDS), Vec::<String>::new());
}

#[test]
fn a_name_finds_the_command() {
    let run = |typed: &str| COMMANDS.iter().find(|c| c.name == typed).and_then(|c| command_of(c.action));
    assert_eq!(run("new slide"), Some(Command::NewSlide(NEW_SLIDE_LAYOUT)));
    assert_eq!(run("theme"), Some(Command::NextTheme));
    assert_eq!(run("present here"), Some(Command::StartShow { from_current: true }));
    assert_eq!(run("present"), Some(Command::StartShow { from_current: false }), "the exact name is not the longer one");
    assert_eq!(run("sorter"), Some(Command::View(View::Sorter)));
    assert_eq!(run("flow"), Some(Command::View(View::Flow)));
    assert_eq!(run("slides"), Some(Command::View(View::Slides)));
    assert_eq!(run("collaboration"), Some(Command::ToggleCollab), "collaboration is switched with a command: the rows carry no invitation");
    assert_eq!(run("zzz"), None);
}
