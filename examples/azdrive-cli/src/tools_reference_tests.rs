//! The reference file holds the text that `azdrive help markdown` prints, so the reference cannot
//! say something else than the program.

use crate::tools::reference::{markdown, BEGIN, END};

static REFERENCE: &str = include_str!("../REFERENCE.md");

fn generated_block() -> &'static str {
    let start = REFERENCE.find(BEGIN).expect("REFERENCE.md has the BEGIN marker");
    let end = REFERENCE.find(END).expect("REFERENCE.md has the END marker") + END.len();
    &REFERENCE[start..end]
}

#[test]
fn the_generated_block_of_the_reference_is_what_the_program_prints() {
    let printed = markdown();
    assert_eq!(
        generated_block().trim_end(),
        printed.trim_end(),
        "examples/azdrive-cli/REFERENCE.md is out of date. Run `azdrive help markdown` and put its output between the markers."
    );
}

#[test]
fn the_reference_says_who_holds_which_key() {
    assert!(REFERENCE.contains("public key"), "the reference must say that a backup host holds a public key");
    assert!(REFERENCE.contains("secret key"), "the reference must say that a restore needs the secret key");
}

#[test]
fn every_command_has_a_section() {
    for command in crate::tools::spec::COMMANDS {
        assert!(
            markdown().contains(&format!("### `azdrive {}`", command.name)),
            "{} has no section",
            command.name
        );
    }
}
