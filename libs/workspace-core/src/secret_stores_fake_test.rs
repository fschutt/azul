//! The stand-in of the library: it refuses in the cases the library refuses, and its refusals
//! are the kinds the screens turn into words.

use super::*;

fn key(store: &str, scope: Scope, name: &str) -> SecretKey {
    SecretKey { store: store.to_string(), scope, name: name.to_string() }
}

fn org(name: &str) -> SecretKey {
    key(BUILT_IN_STORE, Scope::org(), name)
}

const TEAM: &str = "libsql://team-example.turso.io";

fn with_team(access: Access) -> FakeStores {
    let fake = FakeStores::new();
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(database_token(access))), Ok(access));
    fake
}

// ---- the start ----

#[test]
fn a_new_fake_has_the_built_in_store_active_and_empty() {
    let fake = FakeStores::new();
    let stores = fake.stores().expect("stores");
    assert_eq!(stores.len(), 1);
    assert_eq!(stores[0].name, BUILT_IN_STORE);
    assert_eq!(stores[0].kind, StoreKind::Azlin);
    assert_eq!(fake.active(), Ok(BUILT_IN_STORE.to_string()));
    assert_eq!(fake.list(BUILT_IN_STORE), Ok(Vec::new()));
    assert_eq!(fake.keyring_status(), Ok(()));
    assert_eq!(fake.caps(), Caps::default());
}

#[test]
fn the_caps_are_the_ones_the_library_has() {
    let caps = Caps::default();
    assert_eq!((caps.stores, caps.secrets, caps.name_chars, caps.value_bytes, caps.target_chars), (32, 4096, 80, 65536, 100));
}

// ---- connecting ----

#[test]
fn a_database_token_connects_and_says_what_it_may_do_and_the_active_store_stays() {
    let fake = FakeStores::new();
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadWrite))), Ok(Access::ReadWrite));
    assert_eq!(fake.connect("Mirror", StoreKind::Libsql, "libsql://mirror-example.turso.io", Some(database_token(Access::ReadOnly))), Ok(Access::ReadOnly));
    assert_eq!(fake.active(), Ok(BUILT_IN_STORE.to_string()), "connecting does not switch");
    let names: Vec<String> = fake.stores().expect("stores").into_iter().map(|s| s.name).collect();
    assert_eq!(names, vec![BUILT_IN_STORE, "Team", "Mirror"]);
    assert_eq!(fake.keyring_ids(), vec!["azlin-store-Mirror".to_string(), "azlin-store-Team".to_string()]);
}

#[test]
fn an_account_token_is_refused_before_anything_is_kept() {
    let fake = FakeStores::new();
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(account_token())), Err(StoreError::AccountToken));
    assert_eq!(fake.stores().expect("stores").len(), 1);
    assert!(fake.keyring_ids().is_empty(), "no token is kept");
}

#[test]
fn a_token_the_store_does_not_accept_is_not_kept() {
    let fake = FakeStores::new();
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(rejected_token())), Err(StoreError::TokenRejected));
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(Zeroizing::new("not-a-token".to_string()))), Err(StoreError::TokenRejected));
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, None), Err(StoreError::TokenRejected));
    assert_eq!(fake.stores().expect("stores").len(), 1);
    assert!(fake.keyring_ids().is_empty());
}

#[test]
fn a_store_that_cannot_be_reached_is_not_connected() {
    let fake = FakeStores::new();
    fake.set_reachable(TEAM, false);
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadWrite))), Err(StoreError::Unreachable));
    assert!(fake.keyring_ids().is_empty());
    fake.set_reachable(TEAM, true);
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadWrite))), Ok(Access::ReadWrite));
}

#[test]
fn a_name_that_is_taken_is_refused() {
    let fake = with_team(Access::ReadWrite);
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadWrite))), Err(StoreError::Exists));
    assert_eq!(fake.connect(BUILT_IN_STORE, StoreKind::Azlin, "", None), Err(StoreError::Exists));
}

#[test]
fn a_name_or_an_address_that_is_not_allowed_is_refused() {
    let fake = FakeStores::new();
    let token = || Some(database_token(Access::ReadWrite));
    assert_eq!(fake.connect("", StoreKind::Libsql, TEAM, token()), Err(StoreError::BadName));
    assert_eq!(fake.connect(&"x".repeat(101), StoreKind::Libsql, TEAM, token()), Err(StoreError::BadName));
    assert!(fake.connect(&"x".repeat(100), StoreKind::Libsql, TEAM, token()).is_ok(), "a store name may be as long as the target of a scope");
    assert_eq!(fake.connect("Team", StoreKind::Libsql, "http://insecure.example.org", token()), Err(StoreError::BadAddress));
    assert_eq!(fake.connect("Vault", StoreKind::Vault, "libsql://wrong-kind.example.org", token()), Err(StoreError::BadAddress));
    assert_eq!(fake.connect("Team", StoreKind::Libsql, &format!("https://{}", "a".repeat(2100)), token()), Err(StoreError::BadAddress), "an address is not longer than 2048 characters");
    assert_eq!(fake.connect("Team", StoreKind::Libsql, "https://user:pass@example.org", token()), Err(StoreError::BadAddress), "nothing secret in an address");
    assert_eq!(fake.connect("Team", StoreKind::Libsql, "https://example.org/db?token=1", token()), Err(StoreError::BadAddress));
    assert_eq!(fake.connect("Team", StoreKind::Azlin, "relative/file.db", None), Err(StoreError::BadAddress), "a file is a full path");
    assert!(fake.connect("Local-server", StoreKind::Vault, "http://localhost:8200", token()).is_ok(), "plain http only to this computer");
}

#[test]
fn a_store_name_is_one_word_and_a_token_is_one_word_of_at_most_8192_characters() {
    let fake = FakeStores::new();
    let token = || Some(database_token(Access::ReadWrite));
    for bad in ["Team name", "-lead", ".", "..", "a/b", "tëam"] {
        assert_eq!(fake.connect(bad, StoreKind::Libsql, TEAM, token()), Err(StoreError::BadName), "{bad}");
    }
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(Zeroizing::new("a".repeat(9000)))), Err(StoreError::TokenRejected));
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(Zeroizing::new("a b".to_string()))), Err(StoreError::TokenRejected));
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(Zeroizing::new(String::new()))), Err(StoreError::TokenRejected));
}

#[test]
fn a_local_file_needs_no_token_and_an_empty_address_is_the_default_file() {
    let fake = FakeStores::new();
    assert_eq!(fake.connect("Second", StoreKind::Azlin, "", None), Ok(Access::ReadWrite));
    let second = fake.stores().expect("stores").into_iter().find(|s| s.name == "Second").expect("the store");
    assert_eq!(second.address, BUILT_IN_ADDRESS);
}

#[test]
fn the_list_of_stores_is_full_at_the_cap() {
    let fake = FakeStores::new();
    for n in 1..32 {
        assert_eq!(fake.connect(&format!("file-{n}"), StoreKind::Azlin, &format!("/azlin-test-nothing-is-written-here/{n}.db"), None), Ok(Access::ReadWrite));
    }
    assert_eq!(fake.stores().expect("stores").len(), 32);
    assert_eq!(fake.connect("one-more", StoreKind::Azlin, "/azlin-test-nothing-is-written-here/more.db", None), Err(StoreError::TooMany { max: 32 }));
}

#[test]
fn without_a_keyring_nothing_is_connected_and_no_secret_is_read() {
    let fake = FakeStores::new();
    fake.set_keyring(false);
    assert_eq!(fake.keyring_status(), Err(StoreError::NoKeyring));
    assert_eq!(fake.connect("Team", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadWrite))), Err(StoreError::NoKeyring));
    assert_eq!(fake.list(BUILT_IN_STORE), Err(StoreError::NoKeyring));
    assert_eq!(fake.put(&org("NPM_TOKEN"), "x-value"), Err(StoreError::NoKeyring));
    assert_eq!(fake.stores().expect("the list is a file").len(), 1, "the names of the stores are no secret");
}

#[test]
fn checking_a_store_again_finds_a_token_that_ran_out() {
    let fake = with_team(Access::ReadOnly);
    assert_eq!(fake.check_store("Team"), Ok(Access::ReadOnly));
    fake.revoke_token("Team");
    assert_eq!(fake.check_store("Team"), Err(StoreError::TokenRejected));
    assert_eq!(fake.list("Team"), Err(StoreError::TokenRejected));
    assert_eq!(fake.check_store("Nobody"), Err(StoreError::NotFound));
    assert_eq!(fake.check_store(BUILT_IN_STORE), Ok(Access::ReadWrite));
}

// ---- switching and deleting a store ----

#[test]
fn switching_makes_a_store_active_and_a_missing_one_is_not_found() {
    let fake = with_team(Access::ReadWrite);
    assert_eq!(fake.switch("Team"), Ok(()));
    assert_eq!(fake.active(), Ok("Team".to_string()));
    assert_eq!(fake.switch("Nobody"), Err(StoreError::NotFound));
    assert_eq!(fake.active(), Ok("Team".to_string()));
}

#[test]
fn the_active_store_and_the_built_in_one_are_not_deleted() {
    let fake = with_team(Access::ReadWrite);
    fake.switch("Team").expect("switch");
    assert_eq!(fake.delete_store("Team"), Err(StoreError::ActiveStore));
    assert_eq!(fake.delete_store(BUILT_IN_STORE), Err(StoreError::BuiltInStore), "also when it is not the active one");
    assert_eq!(fake.delete_store("Nobody"), Err(StoreError::NotFound));
    assert_eq!(fake.stores().expect("stores").len(), 2);
}

#[test]
fn deleting_a_store_removes_the_entry_and_the_keyring_item_and_nothing_at_the_service() {
    let fake = with_team(Access::ReadWrite);
    let secret = key("Team", Scope::org(), "REGISTRY_TOKEN");
    fake.put(&secret, "registry-value").expect("put");
    assert_eq!(fake.kept_at(TEAM), 1);
    assert_eq!(fake.delete_store("Team"), Ok(()));
    assert_eq!(fake.stores().expect("stores").len(), 1);
    assert!(fake.keyring_ids().is_empty(), "the token is gone from the keyring");
    assert_eq!(fake.kept_at(TEAM), 1, "what is kept at the service stays");
    assert_eq!(fake.list("Team"), Err(StoreError::NotFound));
    // connecting the address again shows the secret again
    fake.connect("team-again", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadWrite))).expect("connect");
    let listed = fake.list("team-again").expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "REGISTRY_TOKEN");
}

// ---- the secrets ----

#[test]
fn a_secret_gets_version_1_and_a_new_version_for_every_save() {
    let fake = FakeStores::new();
    assert_eq!(fake.put(&org("NPM_TOKEN"), "first-value"), Ok(1));
    assert_eq!(fake.put(&org("NPM_TOKEN"), "second-value"), Ok(2));
    assert_eq!(fake.get(&org("NPM_TOKEN")).map(|(version, value)| (version, value.to_string())), Ok((2, "second-value".to_string())));
    let listed = fake.list(BUILT_IN_STORE).expect("list");
    assert_eq!(listed.len(), 1, "one line for a secret, the newest version");
    assert_eq!(listed[0].version, 2);
    assert!(listed[0].created_at > 1_800_000_000);
}

#[test]
fn the_same_name_in_two_scopes_is_two_secrets() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "org-value").expect("put");
    fake.put(&key(BUILT_IN_STORE, Scope::of(ScopeKind::Env, "production"), "NPM_TOKEN"), "env-value").expect("put");
    fake.put(&key(BUILT_IN_STORE, Scope::of(ScopeKind::Repo, "azlin/site"), "NPM_TOKEN"), "repo-value").expect("put");
    fake.put(&key(BUILT_IN_STORE, Scope::of(ScopeKind::Runner, "build-1"), "NPM_TOKEN"), "runner-value").expect("put");
    let listed = fake.list(BUILT_IN_STORE).expect("list");
    let scopes: Vec<String> = listed.iter().map(|i| i.scope.id()).collect();
    assert_eq!(scopes, vec!["org", "repo:azlin/site", "env:production", "runner:build-1"], "the narrowest is last");
    assert!(ScopeKind::Org < ScopeKind::Repo && ScopeKind::Repo < ScopeKind::Env && ScopeKind::Env < ScopeKind::Runner);
}

#[test]
fn a_name_must_work_as_a_variable_and_not_look_like_a_value() {
    let fake = FakeStores::new();
    let (too_long, longest) = ("A".repeat(81), "A".repeat(80));
    for bad in ["Pages deploy key", "", "1TOKEN", "NPM-TOKEN", "NPM.TOKEN", "ghp_ExampleOnlyNotARealToken0123456789", too_long.as_str()] {
        assert_eq!(fake.put(&org(bad), "some-value"), Err(StoreError::BadName), "{bad:?}");
    }
    for good in ["NPM_TOKEN", "_hidden", "token2", longest.as_str()] {
        assert!(fake.put(&org(good), "some-value").is_ok(), "{good:?}");
    }
}

#[test]
fn two_names_that_differ_only_in_case_are_refused() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "one-value").expect("put");
    assert_eq!(fake.put(&org("npm_token"), "other-value"), Err(StoreError::Exists));
    assert_eq!(fake.rotate(&org("Npm_Token")), Err(StoreError::Exists));
    assert_eq!(fake.put(&org("NPM_TOKEN"), "newer-value"), Ok(2), "the same spelling is a new version");
    // another scope has its own names
    assert!(fake.put(&key(BUILT_IN_STORE, Scope::of(ScopeKind::Env, "staging"), "npm_token"), "x-value").is_ok());
}

#[test]
fn the_target_of_a_scope_follows_its_rule() {
    let caps = Caps::default();
    assert!(valid_target(ScopeKind::Org, "", &caps));
    assert!(!valid_target(ScopeKind::Org, "x", &caps));
    assert!(valid_target(ScopeKind::Repo, "site", &caps));
    assert!(valid_target(ScopeKind::Repo, "azlin/site.v2", &caps));
    assert!(!valid_target(ScopeKind::Repo, "azlin/", &caps));
    // the name that a run on another server than GitHub reads
    assert!(valid_target(ScopeKind::Repo, "gitlab.com/group/alice/shop", &caps));
    assert!(!valid_target(ScopeKind::Repo, "a//c", &caps));
    assert!(!valid_target(ScopeKind::Repo, "a/../c", &caps));
    assert!(valid_target(ScopeKind::Env, "production", &caps));
    assert!(!valid_target(ScopeKind::Env, "two words", &caps));
    assert!(!valid_target(ScopeKind::Env, "", &caps));
    assert!(valid_target(ScopeKind::Runner, "build-runner_1.example", &caps));
    assert!(!valid_target(ScopeKind::Runner, &"r".repeat(101), &caps));
    let fake = FakeStores::new();
    assert_eq!(fake.put(&key(BUILT_IN_STORE, Scope::of(ScopeKind::Env, "two words"), "NPM_TOKEN"), "x-value"), Err(StoreError::BadName));
}

#[test]
fn a_value_over_the_cap_a_full_store_and_a_bad_value_are_refused() {
    let fake = FakeStores::new();
    assert_eq!(fake.put(&org("BIG"), &"v".repeat(65537)), Err(StoreError::TooLarge { max: 65536 }));
    assert!(fake.put(&org("BIG"), &"v".repeat(65536)).is_ok());
    assert!(matches!(fake.put(&org("EMPTY"), ""), Err(StoreError::Other(_))));
    assert!(matches!(fake.put(&org("ZERO"), "a\0b"), Err(StoreError::Other(_))));
    fake.set_caps(Caps { secrets: 2, ..Caps::default() });
    assert!(fake.put(&org("SECOND"), "x-value").is_ok());
    assert_eq!(fake.put(&org("THIRD"), "x-value"), Err(StoreError::TooMany { max: 2 }));
    assert_eq!(fake.put(&org("SECOND"), "y-value"), Ok(2), "a new version is no new secret");
}

#[test]
fn a_read_only_store_refuses_every_write_and_still_reads() {
    let fake = with_team(Access::ReadOnly);
    let secret = key("Team", Scope::org(), "REGISTRY_TOKEN");
    assert_eq!(fake.put(&secret, "x-value"), Err(StoreError::ReadOnly));
    assert_eq!(fake.rotate(&secret), Err(StoreError::ReadOnly));
    assert_eq!(fake.edit(&secret, 1, "x-value"), Err(StoreError::NotFound), "an edit reads first, as the library does");
    assert_eq!(fake.write_elsewhere(&secret, "written-with-a-key-that-may-write"), Some(1));
    assert_eq!(fake.edit(&secret, 9, "x-value"), Err(StoreError::Conflict { current: 1 }), "a version that is not there is a conflict before the write is refused");
    assert_eq!(fake.edit(&secret, 1, "x-value"), Err(StoreError::ReadOnly));
    assert_eq!(fake.delete_secret(&secret), Err(StoreError::ReadOnly));
    assert_eq!(fake.list("Team").map(|list| list.len()), Ok(1));
}

#[test]
fn rotate_makes_a_random_new_version_and_a_missing_secret() {
    let fake = FakeStores::new();
    assert_eq!(fake.rotate(&org("SIGNING_KEY")), Ok(1), "a missing secret is made");
    let first = fake.value_of(&org("SIGNING_KEY")).expect("a value");
    assert_eq!(first.len(), 40, "the library makes 40 letters and digits");
    assert!(first.chars().all(|c| c.is_ascii_alphanumeric()));
    assert_eq!(fake.rotate(&org("SIGNING_KEY")), Ok(2));
    let second = fake.value_of(&org("SIGNING_KEY")).expect("a value");
    assert_ne!(first, second);
}

#[test]
fn an_edit_against_the_version_that_was_read_is_saved_as_the_next_version() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "old-value").expect("put");
    assert_eq!(fake.edit(&org("NPM_TOKEN"), 1, "new-value"), Ok(2));
    assert_eq!(fake.value_of(&org("NPM_TOKEN")), Some("new-value".to_string()));
}

#[test]
fn an_edit_against_an_old_version_is_a_conflict_and_writes_nothing() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "old-value").expect("put");
    assert_eq!(fake.write_elsewhere(&org("NPM_TOKEN"), "their-value"), Some(2));
    assert_eq!(fake.edit(&org("NPM_TOKEN"), 1, "my-value"), Err(StoreError::Conflict { current: 2 }));
    assert_eq!(fake.value_of(&org("NPM_TOKEN")), Some("their-value".to_string()), "nothing was overwritten");
    assert_eq!(fake.list(BUILT_IN_STORE).expect("list")[0].version, 2, "no version was made");
    assert_eq!(fake.edit(&org("GONE"), 1, "x-value"), Err(StoreError::NotFound));
}

#[test]
fn a_secret_that_is_not_there_is_not_found_and_a_delete_says_how_many_versions_went() {
    let fake = FakeStores::new();
    assert_eq!(fake.get(&org("NPM_TOKEN")).map(|(v, _)| v), Err(StoreError::NotFound));
    assert_eq!(fake.delete_secret(&org("NPM_TOKEN")), Err(StoreError::NotFound));
    fake.put(&org("NPM_TOKEN"), "one-value").expect("put");
    fake.put(&org("NPM_TOKEN"), "two-value").expect("put");
    fake.put(&org("NPM_TOKEN"), "three-value").expect("put");
    assert_eq!(fake.delete_secret(&org("NPM_TOKEN")), Ok(3));
    assert_eq!(fake.list(BUILT_IN_STORE), Ok(Vec::new()), "it is gone, no trash");
    assert_eq!(fake.get(&org("NPM_TOKEN")).map(|(v, _)| v), Err(StoreError::NotFound));
}

#[test]
fn a_store_that_is_not_there_is_not_found_for_every_secret_call() {
    let fake = FakeStores::new();
    let secret = key("Nobody", Scope::org(), "NPM_TOKEN");
    assert_eq!(fake.list("Nobody"), Err(StoreError::NotFound));
    assert_eq!(fake.put(&secret, "x-value"), Err(StoreError::NotFound));
    assert_eq!(fake.rotate(&secret), Err(StoreError::NotFound));
    assert_eq!(fake.get(&secret).map(|(v, _)| v), Err(StoreError::NotFound));
    assert_eq!(fake.delete_secret(&secret), Err(StoreError::NotFound));
}

#[test]
fn a_failure_that_was_asked_for_comes_once() {
    let fake = FakeStores::new();
    fake.fail_once("put", StoreError::Unreachable);
    assert_eq!(fake.put(&org("NPM_TOKEN"), "x-value"), Err(StoreError::Unreachable));
    assert_eq!(fake.put(&org("NPM_TOKEN"), "x-value"), Ok(1));
}

#[test]
fn the_calls_are_written_down_without_a_value() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "very-secret-value").expect("put");
    fake.get(&org("NPM_TOKEN")).expect("get");
    assert_eq!(fake.count("put"), 1);
    assert_eq!(fake.count("get"), 1);
    assert!(fake.calls().iter().all(|call| !call.contains("very-secret-value")));
}

#[test]
fn the_sample_has_two_stores_with_secrets_and_no_call_in_the_log() {
    let fake = FakeStores::sample();
    assert_eq!(fake.stores().expect("stores").len(), 2);
    assert_eq!(fake.list(BUILT_IN_STORE).expect("list").len(), 3);
    assert_eq!(fake.list("team-turso").expect("list").len(), 2);
    assert_eq!(fake.active(), Ok(BUILT_IN_STORE.to_string()));
    assert_eq!(fake.count("put"), 0);
}

// ---- the tokens of the tests ----

#[test]
fn the_tokens_of_the_tests_look_like_the_real_ones() {
    let account = account_token();
    assert_eq!(account.split('.').count(), 3);
    assert!(is_account_token(&account));
    assert!(!is_account_token(&database_token(Access::ReadWrite)));
    assert_eq!(access_of(&database_token(Access::ReadOnly)), Some(Access::ReadOnly));
    assert_eq!(access_of(&database_token(Access::ReadWrite)), Some(Access::ReadWrite));
    assert_eq!(access_of(&rejected_token()), None);
    assert_eq!(access_of("plain text"), None);
}

// ---- the order of the checks and the missing key ----

#[test]
fn a_store_whose_key_is_not_on_this_computer_says_which_item_is_missing() {
    let fake = with_team(Access::ReadWrite);
    fake.lose_key("Team");
    let item = "azlin-store-Team".to_string();
    assert_eq!(fake.list("Team"), Err(StoreError::MissingKey(item.clone())));
    assert_eq!(fake.get(&key("Team", Scope::org(), "REGISTRY_TOKEN")), Err(StoreError::MissingKey(item.clone())));
    assert_eq!(fake.put(&key("Team", Scope::org(), "REGISTRY_TOKEN"), "value"), Err(StoreError::MissingKey(item)));
    assert_eq!(fake.list(BUILT_IN_STORE), Ok(Vec::new()), "the other stores still work");
}

#[test]
fn the_name_and_the_value_are_checked_before_the_store_is_opened() {
    let fake = FakeStores::new();
    let nowhere = key("nowhere", Scope::org(), "NPM_TOKEN");
    assert_eq!(fake.put(&nowhere, "value"), Err(StoreError::NotFound));
    assert_eq!(fake.put(&key("nowhere", Scope::org(), "no good"), "value"), Err(StoreError::BadName));
    assert_eq!(fake.put(&nowhere, ""), Err(StoreError::Other("a value is not empty and has no zero byte".to_string())));
    assert_eq!(fake.put(&nowhere, &"v".repeat(65537)), Err(StoreError::TooLarge { max: 65536 }));
}

#[test]
fn a_secret_is_found_by_its_exact_name_and_a_second_name_in_other_case_is_refused() {
    let fake = FakeStores::new();
    fake.put(&org("Npm_Token"), "value").expect("put");
    assert_eq!(fake.get(&org("NPM_TOKEN")), Err(StoreError::NotFound));
    assert_eq!(fake.edit(&org("NPM_TOKEN"), 1, "other"), Err(StoreError::NotFound));
    assert_eq!(fake.delete_secret(&org("NPM_TOKEN")), Err(StoreError::NotFound));
    assert_eq!(fake.put(&org("NPM_TOKEN"), "other"), Err(StoreError::Exists));
    assert_eq!(fake.put(&key(BUILT_IN_STORE, Scope::of(ScopeKind::Env, "production"), "NPM_TOKEN"), "other"), Ok(1), "another scope is another secret");
    assert_eq!(fake.get(&org("Npm_Token")).map(|(version, _)| version), Ok(1));
}

#[test]
fn an_edit_on_a_read_only_store_against_an_old_version_is_a_conflict_first() {
    let fake = with_team(Access::ReadWrite);
    let secret = key("Team", Scope::org(), "REGISTRY_TOKEN");
    fake.put(&secret, "one").expect("put");
    fake.put(&secret, "two").expect("put");
    fake.connect("Mirror", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadOnly))).expect("connect");
    let mirror = key("Mirror", Scope::org(), "REGISTRY_TOKEN");
    assert_eq!(fake.edit(&mirror, 1, "three"), Err(StoreError::Conflict { current: 2 }));
    assert_eq!(fake.edit(&mirror, 2, "three"), Err(StoreError::ReadOnly));
}

// ---- the question to the person ----

#[test]
fn the_check_answers_what_it_was_told_and_remembers_what_it_was_asked() {
    let check = FakeCheck::allow();
    assert_eq!(check.confirm(&Words::new("azworkspace-kept-check-show").arg("name", "NPM_TOKEN")), Ok(()));
    check.answer(Err(CheckError::Denied));
    assert_eq!(check.confirm(&Words::new("azworkspace-kept-check-edit")), Err(CheckError::Denied));
    assert_eq!(check.asked(), vec!["azworkspace-kept-check-show".to_string(), "azworkspace-kept-check-edit".to_string()]);
    assert_eq!(FakeCheck::refuse(CheckError::Cancelled).confirm(&Words::new("x")), Err(CheckError::Cancelled));
}

#[test]
fn a_build_without_the_library_says_so_for_every_call_and_cannot_ask() {
    let none = NoStores;
    assert_eq!(none.keyring_status(), Err(StoreError::NotBuilt));
    assert_eq!(none.stores(), Err(StoreError::NotBuilt));
    assert_eq!(none.list("local"), Err(StoreError::NotBuilt));
    assert_eq!(none.put(&org("NPM_TOKEN"), "x-value"), Err(StoreError::NotBuilt));
    assert_eq!(none.delete_secret(&org("NPM_TOKEN")), Err(StoreError::NotBuilt));
    assert_eq!(NoCheck.confirm(&Words::new("x")), Err(CheckError::Unavailable));
}
