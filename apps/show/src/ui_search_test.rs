//! The commands of the band's bar.

use azul_appkit::command_bar_rules::check;

use super::*;

#[test]
fn every_command_runs_something_and_the_apps_own_have_their_position() {
    for command in &COMMANDS {
        assert!(command_of(command.action).is_some(), "{}", command.name);
    }
    let own: Vec<usize> = COMMANDS.iter().map(|command| command.action).filter(|action| TextTool::of_command(*action).is_none()).collect();
    assert_eq!(own, (0..own.len()).collect::<Vec<_>>());
    assert!(command_of(own.len()).is_none());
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
