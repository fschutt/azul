//! The registered commands of the search line: one name each, a tag for every action, and the words a person would type.

use azul_appkit::command_line_rules::resolve;

use super::*;

#[test]
fn every_command_has_its_own_name_and_a_tag_that_is_its_position_and_runs_an_action() {
    assert_eq!(COMMANDS.len(), ACTIONS.len());
    for (i, spec) in COMMANDS.iter().enumerate() {
        assert_eq!(spec.tag, i, "{}", spec.name);
        assert!(action_of(spec.tag).is_some());
        assert_eq!(spec.name, spec.name.to_lowercase(), "names are in lower case");
        for other in &COMMANDS[i + 1..] {
            assert_ne!(spec.name, other.name);
        }
    }
    assert_eq!(action_of(ACTIONS.len()), None);
}

#[test]
fn what_a_person_types_finds_the_command() {
    let run = |typed: &str| resolve(typed, &COMMANDS).and_then(|(spec, _)| action_of(spec.tag));
    assert_eq!(run("bold"), Some(Action::Bold));
    assert_eq!(run("Percent"), Some(Action::FormatPercent));
    assert_eq!(run("fill green"), Some(Action::FillGreen));
    assert_eq!(run("fill"), Some(Action::FillYellow), "the exact name beats the longer one");
    assert_eq!(run("new sheet"), Some(Action::InsertSheet));
    assert_eq!(run("chart"), Some(Action::Chart));
    assert_eq!(run("unknown"), None);
}
