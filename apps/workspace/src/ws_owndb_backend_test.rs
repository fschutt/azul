use azproxy::Failure;

use super::*;

#[test]
fn a_failure_of_azproxy_has_a_sentence_of_the_app_or_its_own() {
    let _words = crate::l10n::in_english();
    for code in ["database-not-ours", "database-data-left", "database-port", "database-disk", "database-no-sudo", "database-no-systemd", "database-no-packages", "database-user-mode", "database-no-site", "database-backup-damaged", "database-away", "server-too-old", "ssh-unreachable"] {
        let words = words_of(&Failure::new(1, code, "the English of azproxy"), "vps1");
        let text = crate::ws_look::say(&words);
        assert!(!text.contains("the English of azproxy") && !text.contains("azworkspace-"), "{code}: {text}");
    }
    let other = crate::ws_look::say(&words_of(&Failure::new(1, "database-restore", "vps1: 3 of 12 tables arrived"), "vps1"));
    assert!(other.contains("3 of 12 tables arrived"), "{other}");
}

/// A server that cannot be reached is one that did not answer, and the others are asked all the same.
#[test]
fn a_computer_without_servers_has_no_databases_and_says_no_error() {
    let dir = azul_storage::testing::TempDir::new("owndb");
    let backend = AzproxyOwnDb(AzproxyConnect::at(dir.path().join("home"), dir.path().join("ssh"), None));
    assert_eq!(backend.look().unwrap(), []);
}
