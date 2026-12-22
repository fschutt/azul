//! The secrets store's screen without a window: what can name a store.

use super::*;

#[test]
fn a_store_is_a_git_address_or_a_folder() {
    for ok in [
        "git@github.com:acme/azlin-secrets.git",
        "ssh://git@example.com/secrets.git",
        "https://git.example.com/acme/secrets.git",
        "/Users/op/azlin-secrets",
        "~/azlin-secrets",
        "C:\\azlin-secrets",
    ] {
        assert!(store_place_ok(ok), "{ok}");
    }
    for bad in ["", "secrets", "git@host", "/a folder/with space", "ftp://x"] {
        assert!(!store_place_ok(bad), "{bad}");
    }
}

#[test]
fn a_store_made_here_and_this_computers_key_are_planned_first() {
    let make = SetupCall::SecretsInit { local: true, dry_run: true };
    assert_eq!(crate::setup::change_args(&make), ["setup", "secrets-init", "--local"]);
    assert_eq!(make.command(), crate::setup::SECRETS_INIT);
    let words = ["secrets-init", "--yes"];
    assert_eq!(SetupCall::of_args(&words), Some(SetupCall::SecretsInit { local: false, dry_run: false }));
    assert_eq!(SetupCall::of_args(&["secrets-init"]), None, "a change runs only planned or confirmed");
}
