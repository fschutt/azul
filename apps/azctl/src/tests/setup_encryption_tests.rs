//! The encryption screen without a window: every check of the library has words, and the
//! checklist's line is done only when nothing is open.

use super::*;
use crate::setup::StepState;

fn check(id: &str, state: Seal, have: u64, of: u64) -> EncryptionCheck {
    EncryptionCheck { id: id.to_string(), state, have, of }
}

#[test]
fn every_check_the_library_makes_has_words_and_a_tooltip() {
    let _words = crate::l10n::in_english();
    for id in [
        "secrets-store",
        "key-store",
        "control-token",
        "token-master",
        "node-tokens",
        "block-keys",
        "block-secrets",
        "offsite",
        "backups",
        "client",
    ] {
        let w = words(id).unwrap_or_else(|| panic!("{id} has no words"));
        assert_ne!(t(w.title), w.title);
        assert!(t(w.tip).contains(' '), "{id}");
        assert_ne!(t(w.ok), w.ok);
        assert_ne!(t(w.open), w.open);
    }
}

#[test]
fn the_line_is_done_only_when_nothing_is_open() {
    let _words = crate::l10n::in_english();
    let fine = vec![
        check("secrets-store", Seal::Encrypted, 6, 6),
        check("node-tokens", Seal::NoneYet, 0, 0),
        check("client", Seal::ByDesign, 0, 0),
    ];
    assert_eq!(summary(&fine).state, StepState::Done);
    let mut open = fine.clone();
    open.push(check("offsite", Seal::Open, 0, 0));
    let st = summary(&open);
    assert_eq!(st.state, StepState::ToDo);
    assert!(st.detail.contains(&t("azctl-setup-enc-offsite")), "{}", st.detail);
    let mut unknown = fine;
    unknown.push(check("block-keys", Seal::Unknown, 0, 0));
    assert_eq!(summary(&unknown).state, StepState::Unknown);
}

#[test]
fn a_counted_check_says_how_many_of_how_many() {
    let _words = crate::l10n::in_english();
    let line = found(&check("node-tokens", Seal::Open, 2, 3));
    assert!(line.contains('2') && line.contains('3'), "{line}");
    assert_eq!(encryption_fetch().args, ["setup", "encryption"]);
}

/// The local environment's database token and its servers' database access are sealed by design
/// and say why in its own words, never "kept in this computer's key store".
#[test]
fn the_local_environments_database_access_says_it_needs_no_seal() {
    let _words = crate::l10n::in_english();
    let token = check("control-token", Seal::ByDesign, 0, 0);
    assert_eq!(found_on(&token, true), crate::l10n::t("azctl-setup-enc-local"));
    assert_ne!(found_on(&token, false), found_on(&token, true), "a real one keeps its own words");
    let keys = check("block-keys", Seal::Encrypted, 1, 1);
    assert_eq!(found_on(&keys, true), found(&keys), "what the local environment seals says so");
}

/// K5 (TESTREVIEW27): no check is no evidence: the line is unknown, never "everything
/// encrypted" as `summary(&[])` was.
#[test]
fn no_checks_is_unknown_not_done() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        summary(&[]).state,
        StepState::Unknown,
        "K5: no encryption check reads as done"
    );
}
