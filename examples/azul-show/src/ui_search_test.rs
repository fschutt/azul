//! The commands of the band's search line.

use azul_appkit::command_line_rules::resolve;

use super::*;

#[test]
fn every_command_has_its_own_name_and_a_tag_that_is_its_position_and_runs_something() {
    for (i, spec) in COMMANDS.iter().enumerate() {
        assert_eq!(spec.tag, i, "{}", spec.name);
        assert!(command_of(spec.tag).is_some(), "{}", spec.name);
        assert_eq!(spec.name, spec.name.to_lowercase());
        for other in &COMMANDS[i + 1..] {
            assert_ne!(spec.name, other.name);
        }
    }
    assert!(command_of(COMMANDS.len()).is_none());
}

#[test]
fn what_a_person_types_finds_the_command() {
    let run = |typed: &str| resolve(typed, &COMMANDS).and_then(|(spec, _)| command_of(spec.tag));
    assert_eq!(run("new slide"), Some(Command::NewSlide(NEW_SLIDE_LAYOUT)));
    assert_eq!(run("Theme"), Some(Command::NextTheme));
    assert_eq!(run("present here"), Some(Command::StartShow { from_current: true }));
    assert_eq!(run("present"), Some(Command::StartShow { from_current: false }), "the exact name beats the longer one");
    assert_eq!(run("sorter"), Some(Command::View(View::Sorter)));
    assert_eq!(run("zzz"), None);
}
