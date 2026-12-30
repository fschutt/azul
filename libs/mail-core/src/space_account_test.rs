//! What a mail program decides before it asks a server. The way through the servers is tested in `azlin-cloud-kit` (`tests/`), with the same
//! functions.

use azcloud_kit::StateDir;
use azul_storage::{footprint::Allow, testing::TempDir};

use super::*;

const PROGRAM: Program = Program {
    name: "Azlin Bridge",
    keys: "bridge",
    version: "1.2.3",
};

/// A storage that no test reaches: 203.0.113.0/24 is for examples.
fn storage_line() -> String {
    format!("azlin://203.0.113.7:12611/{}?map={}", "a1".repeat(48), "5c".repeat(48))
}

fn folder_in(dir: &TempDir) -> AccountFolder {
    let state = StateDir::open(&dir.0).unwrap().allowing_plain_secrets(Allow::PlainSecrets);
    AccountFolder::of(&state)
}

#[test]
fn a_folder_without_an_account_has_no_mailbox_and_that_is_no_error() {
    let dir = TempDir::new("space-account-nobody");
    assert!(Mailbox::open(folder_in(&dir), PROGRAM).unwrap().is_none());
}

#[test]
fn a_folder_that_cannot_be_read_is_never_taken_for_an_empty_one() {
    let dir = TempDir::new("space-account-odd");
    let folder = folder_in(&dir);
    std::fs::create_dir_all(dir.0.join("account")).unwrap();
    std::fs::write(dir.0.join("account/account.json"), b"{\"form\": 99}").unwrap();
    assert!(Mailbox::open(folder.clone(), PROGRAM).is_err());
    let mut was_shown = false;
    let joined = join(folder.clone(), PROGRAM, |_| {
        was_shown = true;
        Ok(storage_line())
    });
    assert!(matches!(joined, Err(NotIn::Fault(_))), "{joined:?}");
    assert!(!was_shown, "no code is shown for a folder that may have an account");
}

#[test]
fn the_other_computer_gets_a_code_and_six_words_and_only_a_line_for_a_device_counts() {
    let dir = TempDir::new("space-account-lines");
    let folder = folder_in(&dir);
    let try_with = |line: Result<String, String>| {
        join(folder.clone(), PROGRAM, |shown| {
            assert!(!shown.code.is_empty());
            assert_eq!(shown.words.split_whitespace().count(), 6, "{}", shown.words);
            line
        })
        .unwrap_err()
    };
    assert_eq!(try_with(Ok(storage_line())), NotIn::NoAccountInIt);
    assert_eq!(try_with(Ok(String::from("azlin://drive/x"))), NotIn::NoAccountInIt);
    assert!(matches!(try_with(Ok(String::new())), NotIn::BadLine(_)));
    assert!(matches!(try_with(Ok(String::from("https://example.org"))), NotIn::BadLine(_)));
    assert_eq!(try_with(Err(String::from("the window was closed"))), NotIn::NoLine(String::from("the window was closed")));
    // The folder is as before, so the next try can begin.
    assert_eq!(here(&folder).unwrap(), Here::Nobody);
}

#[test]
fn a_program_names_its_version_and_an_odd_one_is_the_oldest() {
    assert_eq!(PROGRAM.version(), ClientVersion::new(1, 2, 3));
    let odd = Program {
        version: "next",
        ..PROGRAM
    };
    assert_eq!(odd.version(), ClientVersion::new(0, 0, 0));
}
