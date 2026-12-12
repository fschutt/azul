//! The "/" commands of the search bar: the tables line up and the kit's own check passes.

use super::*;

#[test]
fn every_command_runs_the_action_of_its_number() {
    assert_eq!(COMMANDS.len(), ACTIONS.len());
    for (i, command) in COMMANDS.iter().enumerate() {
        assert_eq!(command.action, i, "{}", command.name);
        assert!(action_of(command.action).is_some(), "{}", command.name);
    }
    assert_eq!(action_of(ACTIONS.len()), None, "a number past the table runs nothing");
}

#[test]
fn the_names_say_what_they_run() {
    let run = |name: &str| COMMANDS.iter().find(|c| c.name == name).and_then(|c| action_of(c.action));
    assert_eq!(run("reply"), Some(Action::Reply));
    assert_eq!(run("reply all"), Some(Action::ReplyAll));
    assert_eq!(run("forward"), Some(Action::Forward));
    assert_eq!(run("archive"), Some(Action::Archive));
    assert_eq!(run("junk"), Some(Action::Junk));
    assert_eq!(run("delete"), Some(Action::Delete));
    assert_eq!(run("new"), Some(Action::NewMail));
    assert_eq!(run("flag"), Some(Action::ToggleFlag));
    assert_eq!(run("read"), Some(Action::ToggleRead));
    assert_eq!(run("sync"), Some(Action::SendReceive));
}

#[test]
fn the_kits_check_finds_nothing_in_the_table() {
    assert_eq!(azul_appkit::command_bar_rules::check(&COMMANDS), Vec::<String>::new());
}
