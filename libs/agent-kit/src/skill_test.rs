use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use super::*;

const SKILL: &str = "---\nname: demo\n---\nUse demo.\n";

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| w.to_string()).collect()
}

#[test]
fn the_skill_is_printed_without_the_last_newline() {
    assert_eq!(command("demo", "skill", SKILL, &words(&["claude"])).unwrap(), SKILL.trim_end());
}

#[test]
fn the_skill_is_written_to_a_file_that_is_not_there_and_never_over_one_that_is() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/agent-kit-tests").join(format!("skill-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("SKILL.md").display().to_string();
    let said = command("demo", "skill", SKILL, &words(&["claude", "--to", &file])).unwrap();
    assert_eq!(said, format!("the skill of demo is in {file}"));
    assert_eq!(fs::read_to_string(&file).unwrap(), SKILL);
    let again = command("demo", "skill", SKILL, &words(&["claude", "--to", &file])).unwrap_err();
    assert!(again.contains("never replaced"), "{again}");
    assert_eq!(fs::read_to_string(&file).unwrap(), SKILL, "the file is as it was");
}

#[test]
fn the_folders_of_the_file_are_made_when_they_are_missing() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/agent-kit-tests").join(format!("skill-deep-{}-{stamp}", std::process::id()));
    let file = folder.join(".claude/skills/demo/SKILL.md").display().to_string();
    command("demo", "skill", SKILL, &words(&["claude", "--to", &file])).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), SKILL);
}

#[test]
fn another_agent_and_a_wrong_line_are_refused_with_the_usage_of_the_word_that_was_typed() {
    let other = command("demo", "skill", SKILL, &words(&["cursor"])).unwrap_err();
    assert!(other.contains("only claude is built") && other.contains("usage: demo skill claude [--to FILE]"), "{other}");
    assert_eq!(command("demo", "install", SKILL, &[]).unwrap_err(), "usage: demo install claude [--to FILE]");
    assert!(command("demo", "skill", SKILL, &words(&["claude", "--to"])).is_err());
    assert!(command("demo", "skill", SKILL, &words(&["claude", "--into", "x"])).is_err());
}
