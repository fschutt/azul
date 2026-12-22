//! The flows of the stores and secrets: the checks of what was typed, the user check before a
//! value, Edit and its conflict, and the delete that takes a name away from the runners.

use super::*;
use crate::{
    admin_model::{Person, Role, ServerRole},
    runners_sample::sample_with_runners,
    secret_stores::CheckError,
    secret_stores_fake::{account_token, database_token, FakeCheck, FakeStores, NoStores, BUILT_IN_STORE},
};

const TODAY: u32 = 20_833;

fn key(scope: Scope, name: &str) -> SecretKey {
    SecretKey { store: BUILT_IN_STORE.to_string(), scope, name: name.to_string() }
}

fn org(name: &str) -> SecretKey {
    key(Scope::org(), name)
}

fn words_key<T: fmt::Debug>(result: Outcome<T>) -> String {
    result.expect_err("a refusal").key
}

fn put_input(name: &str, kind: ScopeKind, target: &str, value: &str) -> PutInput {
    PutInput { name: name.to_string(), kind, target: target.to_string(), value: Zeroizing::new(value.to_string()) }
}

fn connect_input(name: &str, kind: StoreKind, address: &str, token: &str) -> ConnectInput {
    ConnectInput { name: name.to_string(), kind, address: address.to_string(), token: Zeroizing::new(token.to_string()) }
}

fn owner(ws: &Workspace) -> String {
    ws.people.iter().find(|p| p.role == Role::Owner).map(Person::address).expect("an owner")
}

fn member(ws: &Workspace) -> String {
    ws.people.iter().find(|p| p.local_part == "clara").map(Person::address).expect("a member")
}

const TEAM: &str = "libsql://team-example.turso.io";

// ---- what the page shows ----

#[test]
fn the_overview_has_the_stores_the_active_one_and_its_secrets() {
    let fake = FakeStores::sample();
    let found = overview(&fake);
    assert_eq!(found.keyring, None);
    assert_eq!(found.problem, None);
    assert_eq!(found.active, BUILT_IN_STORE);
    assert_eq!(found.stores.len(), 2);
    let names: Vec<&str> = found.secrets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["NPM_TOKEN", "PAGES_DEPLOY_KEY", "SIGNING_KEY"]);
}

#[test]
fn without_a_keyring_the_overview_says_so_and_reads_no_secret() {
    let fake = FakeStores::sample();
    fake.set_keyring(false);
    let found = overview(&fake);
    assert_eq!(found.keyring.expect("words").key, "azworkspace-store-err-no-keyring");
    assert_eq!(found.stores.len(), 2, "the names of the stores are a file and no secret");
    assert!(found.secrets.is_empty());
    assert_eq!(fake.count("list"), 0, "nothing was read");
}

#[test]
fn in_a_build_without_the_library_the_overview_says_it_is_not_built() {
    let found = overview(&NoStores);
    assert_eq!(found.keyring.expect("words").key, "azworkspace-store-err-not-built");
    assert!(found.stores.is_empty() && found.secrets.is_empty());
    assert_eq!(found.problem, None, "one line is enough");
}

#[test]
fn a_store_that_cannot_be_read_is_a_problem_of_the_list_and_not_of_the_page() {
    let fake = FakeStores::sample();
    fake.switch("team-turso").expect("switch");
    fake.set_reachable("libsql://team-ci-example.turso.io", false);
    let found = overview(&fake);
    assert_eq!(found.keyring, None);
    assert_eq!(found.problem.expect("words").key, "azworkspace-store-err-unreachable");
    assert_eq!(found.stores.len(), 2);
    assert_eq!(found.active, "team-turso");
}

#[test]
fn a_store_whose_key_is_not_in_the_keyring_of_this_computer_names_the_item() {
    let fake = FakeStores::sample();
    fake.switch("team-turso").expect("switch");
    fake.lose_key("team-turso");
    let found = overview(&fake);
    assert_eq!(found.keyring, None);
    let words = found.problem.expect("words");
    assert_eq!(words.key, "azworkspace-store-err-missing-key");
    assert_eq!(words.get("item"), Some("azlin-store-team-turso"));
    assert_eq!(found.stores.len(), 2, "the stores are still listed");
    assert!(found.secrets.is_empty());
}

#[test]
fn a_damaged_list_of_stores_is_said_in_words() {
    let fake = FakeStores::new();
    fake.fail_once("stores", StoreError::Damaged);
    let found = overview(&fake);
    assert_eq!(found.problem.expect("words").key, "azworkspace-store-err-damaged");
    assert!(found.stores.is_empty());
}

#[test]
fn a_scope_is_said_with_what_it_names() {
    let said = scope_words(&Scope::of(ScopeKind::Repo, " azlin/site "));
    assert_eq!((said.key.as_str(), said.get("target")), ("azworkspace-kept-scope-line-repo", Some("azlin/site")));
    assert_eq!(scope_words(&Scope::org()).key, "azworkspace-kept-scope-line-org");
    assert_eq!(scope_words(&Scope::of(ScopeKind::Org, "ignored")).get("target"), Some(""));
    assert_eq!(scope_words(&Scope::of(ScopeKind::Env, "production")).key, "azworkspace-kept-scope-line-env");
    assert_eq!(scope_words(&Scope::of(ScopeKind::Runner, "build-1")).key, "azworkspace-kept-scope-line-runner");
}

// ---- connecting a store ----

#[test]
fn a_form_with_a_missing_part_says_which_part_before_anything_is_asked() {
    let fake = FakeStores::new();
    let limits = Limits::default();
    let token = database_token(Access::ReadWrite);
    assert_eq!(words_key(connect(&fake, &connect_input("  ", StoreKind::Libsql, TEAM, &token), &limits)), "azworkspace-store-name-empty");
    assert_eq!(words_key(connect(&fake, &connect_input("Team", StoreKind::Libsql, " ", &token), &limits)), "azworkspace-store-address-empty");
    assert_eq!(words_key(connect(&fake, &connect_input("Team", StoreKind::Libsql, TEAM, "  \n"), &limits)), "azworkspace-store-token-empty");
    assert_eq!(fake.count("connect"), 0, "the library was not asked");
}

#[test]
fn a_form_with_a_text_over_its_cap_is_refused_with_the_cap() {
    let fake = FakeStores::new();
    let limits = Limits::default();
    let token = database_token(Access::ReadWrite);
    let long_name = connect(&fake, &connect_input(&"n".repeat(101), StoreKind::Libsql, TEAM, &token), &limits).expect_err("refused");
    assert_eq!((long_name.key.as_str(), long_name.get("max")), ("azworkspace-store-limit-name", Some("100")));
    let long_address = connect(&fake, &connect_input("Team", StoreKind::Libsql, &"a".repeat(2049), &token), &limits).expect_err("refused");
    assert_eq!((long_address.key.as_str(), long_address.get("max")), ("azworkspace-store-limit-address", Some("2048")));
    let long_token = connect(&fake, &connect_input("Team", StoreKind::Libsql, TEAM, &"t".repeat(8193)), &limits).expect_err("refused");
    assert_eq!((long_token.key.as_str(), long_token.get("max")), ("azworkspace-store-limit-token", Some("8192")));
    assert_eq!(fake.count("connect"), 0);
}

#[test]
fn a_database_token_connects_says_what_it_may_do_and_does_not_switch() {
    let fake = FakeStores::new();
    let limits = Limits::default();
    let access = connect(&fake, &connect_input(" Team ", StoreKind::Libsql, &format!(" {TEAM} "), &format!("{}\n", database_token(Access::ReadOnly).as_str())), &limits);
    assert_eq!(access, Ok(Access::ReadOnly), "the name, the address and the token are trimmed");
    assert_eq!(fake.active(), Ok(BUILT_IN_STORE.to_string()));
    assert_eq!(switch(&fake, "Team"), Ok(()));
    assert_eq!(fake.active(), Ok("Team".to_string()));
    assert_eq!(words_key(switch(&fake, "Nobody")), "azworkspace-store-err-not-found");
}

#[test]
fn an_account_token_is_refused_with_the_words_that_say_how_to_make_the_right_one() {
    let fake = FakeStores::new();
    let refused = connect(&fake, &connect_input("Team", StoreKind::Libsql, TEAM, &account_token()), &Limits::default());
    assert_eq!(words_key(refused), "azworkspace-store-err-account-token");
    assert!(fake.keyring_ids().is_empty(), "the account token was not kept");
    assert_eq!(fake.stores().expect("stores").len(), 1);
}

#[test]
fn the_other_refusals_of_the_library_come_as_words() {
    let fake = FakeStores::new();
    let limits = Limits::default();
    let token = database_token(Access::ReadWrite);
    assert_eq!(words_key(connect(&fake, &connect_input("Team", StoreKind::Libsql, "http://x.example.org", &token), &limits)), "azworkspace-store-err-bad-address");
    assert_eq!(words_key(connect(&fake, &connect_input("Team", StoreKind::Libsql, TEAM, "not-a-token"), &limits)), "azworkspace-store-err-token-rejected");
    fake.set_reachable(TEAM, false);
    assert_eq!(words_key(connect(&fake, &connect_input("Team", StoreKind::Libsql, TEAM, &token), &limits)), "azworkspace-store-err-unreachable");
    fake.set_reachable(TEAM, true);
    assert!(connect(&fake, &connect_input("Team", StoreKind::Libsql, TEAM, &token), &limits).is_ok());
    assert_eq!(words_key(connect(&fake, &connect_input("Team", StoreKind::Libsql, TEAM, &token), &limits)), "azworkspace-store-err-exists", "the name is taken as typed, as the library takes it");
    fake.set_keyring(false);
    assert_eq!(words_key(connect(&fake, &connect_input("Other", StoreKind::Libsql, TEAM, &token), &limits)), "azworkspace-store-err-no-keyring");
}

#[test]
fn a_local_file_needs_no_token_and_no_address() {
    let fake = FakeStores::new();
    assert_eq!(connect(&fake, &connect_input("Second", StoreKind::Azlin, "", ""), &Limits::default()), Ok(Access::ReadWrite));
}

#[test]
fn a_store_is_tested_again_by_name() {
    let fake = FakeStores::sample();
    assert_eq!(check_store(&fake, "team-turso"), Ok(Access::ReadWrite));
    fake.revoke_token("team-turso");
    assert_eq!(words_key(check_store(&fake, "team-turso")), "azworkspace-store-err-token-rejected");
}

#[test]
fn the_form_never_prints_the_token() {
    let input = connect_input("Team", StoreKind::Libsql, TEAM, "super-secret-token-text");
    let shown = format!("{input:?}");
    assert!(!shown.contains("super-secret-token-text"));
    assert!(shown.contains("***"));
    let put = put_input("NPM_TOKEN", ScopeKind::Org, "", "super-secret-value-text");
    assert!(!format!("{put:?}").contains("super-secret-value-text"));
}

// ---- deleting a store ----

#[test]
fn deleting_a_store_gives_the_library_words_for_the_active_and_the_built_in_one() {
    let fake = FakeStores::sample();
    assert_eq!(words_key(delete_store(&fake, BUILT_IN_STORE)), "azworkspace-store-err-built-in");
    fake.switch("team-turso").expect("switch");
    assert_eq!(words_key(delete_store(&fake, "team-turso")), "azworkspace-store-err-active");
    assert_eq!(words_key(delete_store(&fake, "Nobody")), "azworkspace-store-err-not-found");
    assert_eq!(fake.stores().expect("stores").len(), 2, "nothing was deleted");
}

#[test]
fn a_store_that_is_not_active_is_deleted_with_its_token_and_the_remote_data_stays() {
    let fake = FakeStores::sample();
    assert_eq!(delete_store(&fake, "team-turso"), Ok(()));
    assert_eq!(fake.stores().expect("stores").len(), 1);
    assert!(fake.keyring_ids().is_empty());
    assert_eq!(fake.kept_at("libsql://team-ci-example.turso.io"), 2, "the data at the service stays");
}

// ---- saving a secret ----

#[test]
fn a_secret_is_saved_in_the_store_and_the_scope_of_the_form() {
    let fake = FakeStores::new();
    let saved = put(&fake, BUILT_IN_STORE, &put_input(" NPM_TOKEN ", ScopeKind::Env, " production ", "npm-value")).expect("saved");
    assert_eq!(saved, Saved { key: key(Scope::of(ScopeKind::Env, "production"), "NPM_TOKEN"), version: 1 });
    assert_eq!(fake.value_of(&saved.key), Some("npm-value".to_string()));
    let again = put(&fake, BUILT_IN_STORE, &put_input("NPM_TOKEN", ScopeKind::Env, "production", "newer-value")).expect("saved");
    assert_eq!(again.version, 2);
}

#[test]
fn a_form_with_a_missing_or_long_part_says_which_before_the_library_is_asked() {
    let fake = FakeStores::new();
    let key_of = |input: PutInput| words_key(put(&fake, BUILT_IN_STORE, &input));
    assert_eq!(key_of(put_input(" ", ScopeKind::Org, "", "v-value")), "azworkspace-kept-name-empty");
    assert_eq!(key_of(put_input(&"N".repeat(81), ScopeKind::Org, "", "v-value")), "azworkspace-kept-limit-name");
    assert_eq!(key_of(put_input("NPM_TOKEN", ScopeKind::Env, "  ", "v-value")), "azworkspace-kept-target-empty");
    assert_eq!(key_of(put_input("NPM_TOKEN", ScopeKind::Env, &"e".repeat(101), "v-value")), "azworkspace-kept-limit-target");
    assert_eq!(key_of(put_input("NPM_TOKEN", ScopeKind::Env, "two words", "v-value")), "azworkspace-kept-target-rule-env");
    assert_eq!(key_of(put_input("NPM_TOKEN", ScopeKind::Repo, "a/b/c", "v-value")), "azworkspace-kept-target-rule-repo");
    assert_eq!(key_of(put_input("NPM_TOKEN", ScopeKind::Runner, "my runner", "v-value")), "azworkspace-kept-target-rule-runner");
    assert_eq!(key_of(put_input("NPM_TOKEN", ScopeKind::Org, "", "")), "azworkspace-kept-value-empty");
    assert_eq!(key_of(put_input("NPM_TOKEN", ScopeKind::Org, "", &"v".repeat(65537))), "azworkspace-kept-limit-value");
    assert_eq!(key_of(put_input("NPM_TOKEN", ScopeKind::Org, "", "a\0b")), "azworkspace-kept-value-nul");
    assert_eq!(fake.count("put"), 0);
}

#[test]
fn the_limit_words_carry_the_cap_of_the_library() {
    let fake = FakeStores::new();
    fake.set_caps(Caps { name_chars: 10, value_bytes: 20, target_chars: 8, ..Caps::default() });
    let name = put(&fake, BUILT_IN_STORE, &put_input("ABCDEFGHIJK", ScopeKind::Org, "", "v-value")).expect_err("refused");
    assert_eq!(name.get("max"), Some("10"));
    let value = put(&fake, BUILT_IN_STORE, &put_input("NPM_TOKEN", ScopeKind::Org, "", &"v".repeat(21))).expect_err("refused");
    assert_eq!(value.get("max"), Some("20"));
    let target = put(&fake, BUILT_IN_STORE, &put_input("NPM_TOKEN", ScopeKind::Env, "123456789", "v-value")).expect_err("refused");
    assert_eq!(target.get("max"), Some("8"));
}

#[test]
fn the_library_refuses_a_free_text_name_and_a_name_that_only_differs_in_case() {
    let fake = FakeStores::new();
    assert_eq!(words_key(put(&fake, BUILT_IN_STORE, &put_input("Pages deploy key", ScopeKind::Org, "", "v-value"))), "azworkspace-store-err-bad-name");
    put(&fake, BUILT_IN_STORE, &put_input("NPM_TOKEN", ScopeKind::Org, "", "v-value")).expect("saved");
    assert_eq!(words_key(put(&fake, BUILT_IN_STORE, &put_input("npm_token", ScopeKind::Org, "", "w-value"))), "azworkspace-store-err-exists");
}

#[test]
fn a_read_only_store_refuses_a_save_with_words_that_say_what_to_do() {
    let fake = FakeStores::new();
    fake.connect("Mirror", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadOnly))).expect("connect");
    assert_eq!(words_key(put(&fake, "Mirror", &put_input("NPM_TOKEN", ScopeKind::Org, "", "v-value"))), "azworkspace-store-err-read-only");
}

// ---- rotating ----

#[test]
fn rotate_makes_a_new_version_with_a_value_nobody_typed() {
    let fake = FakeStores::new();
    let saved = put(&fake, BUILT_IN_STORE, &put_input("SIGNING_KEY", ScopeKind::Org, "", "typed-value")).expect("saved");
    assert_eq!(rotate_key(&fake, &saved.key), Ok(2));
    let value = fake.value_of(&saved.key).expect("a value");
    assert_ne!(value, "typed-value");
    assert_eq!(value.len(), 40);
    assert!(value.chars().all(|c| c.is_ascii_alphanumeric()), "letters and digits, as the library makes them");
}

#[test]
fn rotate_on_the_form_makes_a_secret_that_is_not_there_yet() {
    let fake = FakeStores::new();
    let made = rotate(&fake, BUILT_IN_STORE, &put_input("SIGNING_KEY", ScopeKind::Env, "production", "")).expect("made");
    assert_eq!(made, Saved { key: key(Scope::of(ScopeKind::Env, "production"), "SIGNING_KEY"), version: 1 });
    assert_eq!(words_key(rotate(&fake, BUILT_IN_STORE, &put_input("", ScopeKind::Org, "", ""))), "azworkspace-kept-name-empty");
    assert_eq!(words_key(rotate(&fake, BUILT_IN_STORE, &put_input("Bad name", ScopeKind::Org, "", ""))), "azworkspace-store-err-bad-name");
}

#[test]
fn rotate_on_a_read_only_store_is_refused() {
    let fake = FakeStores::new();
    fake.connect("Mirror", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadOnly))).expect("connect");
    let secret = SecretKey { store: "Mirror".to_string(), scope: Scope::org(), name: "NPM_TOKEN".to_string() };
    assert_eq!(words_key(rotate_key(&fake, &secret)), "azworkspace-store-err-read-only");
}

// ---- showing a value ----

#[test]
fn a_value_is_read_only_after_the_person_said_yes_and_the_dialog_names_the_secret() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "the-value").expect("put");
    let check = FakeCheck::allow();
    let shown = reveal(&fake, &check, &org("NPM_TOKEN"), CheckFor::Show).expect("shown");
    assert_eq!((shown.version, shown.value.as_str()), (1, "the-value"));
    assert_eq!(check.asked(), vec!["azworkspace-kept-check-show".to_string()]);
    assert_eq!(fake.count("get"), 1);
}

#[test]
fn a_no_from_the_person_never_reaches_the_library() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "the-value").expect("put");
    for (error, words) in [
        (CheckError::Denied, "azworkspace-kept-check-denied"),
        (CheckError::Cancelled, "azworkspace-kept-check-cancelled"),
        (CheckError::Unavailable, "azworkspace-kept-check-unavailable"),
    ] {
        let check = FakeCheck::refuse(error);
        assert_eq!(words_key(reveal(&fake, &check, &org("NPM_TOKEN"), CheckFor::Show)), words);
        assert_eq!(words_key(reveal(&fake, &check, &org("NPM_TOKEN"), CheckFor::Edit)), words);
    }
    assert_eq!(fake.count("get"), 0, "the value was never read");
}

#[test]
fn edit_asks_with_its_own_words() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "the-value").expect("put");
    let check = FakeCheck::allow();
    reveal(&fake, &check, &org("NPM_TOKEN"), CheckFor::Edit).expect("shown");
    assert_eq!(check.asked(), vec!["azworkspace-kept-check-edit".to_string()]);
    assert_eq!(CheckFor::Edit.words("NPM_TOKEN").get("name"), Some("NPM_TOKEN"));
}

#[test]
fn a_secret_that_is_gone_is_not_found_after_the_check() {
    let fake = FakeStores::new();
    let check = FakeCheck::allow();
    assert_eq!(words_key(reveal(&fake, &check, &org("NPM_TOKEN"), CheckFor::Show)), "azworkspace-store-err-not-found");
}

#[test]
fn a_shown_value_prints_as_stars() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "do-not-print-this").expect("put");
    let shown = reveal(&fake, &FakeCheck::allow(), &org("NPM_TOKEN"), CheckFor::Show).expect("shown");
    assert!(!format!("{shown:?}").contains("do-not-print-this"));
}

// ---- edit ----

#[test]
fn an_edit_saves_the_next_version_when_nobody_changed_the_secret() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "old-value").expect("put");
    let shown = reveal(&fake, &FakeCheck::allow(), &org("NPM_TOKEN"), CheckFor::Edit).expect("shown");
    assert_eq!(edit(&fake, &shown.key, shown.version, "new-value"), Ok(Edited::Saved { version: 2 }));
    assert_eq!(fake.value_of(&org("NPM_TOKEN")), Some("new-value".to_string()));
}

#[test]
fn an_edit_after_somebody_else_changed_the_secret_is_a_conflict_that_writes_nothing() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "old-value").expect("put");
    let shown = reveal(&fake, &FakeCheck::allow(), &org("NPM_TOKEN"), CheckFor::Edit).expect("shown");
    fake.write_elsewhere(&org("NPM_TOKEN"), "their-value");
    assert_eq!(edit(&fake, &shown.key, shown.version, "my-value"), Ok(Edited::Conflict { current: 2 }));
    assert_eq!(fake.value_of(&org("NPM_TOKEN")), Some("their-value".to_string()));
    // reload, then edit again
    let reloaded = reveal(&fake, &FakeCheck::allow(), &org("NPM_TOKEN"), CheckFor::Edit).expect("shown");
    assert_eq!((reloaded.version, reloaded.value.as_str()), (2, "their-value"));
    assert_eq!(edit(&fake, &reloaded.key, reloaded.version, "my-value"), Ok(Edited::Saved { version: 3 }));
    assert_eq!(StoreError::Conflict { current: 2 }.words().get("version"), Some("2"));
}

#[test]
fn an_edit_with_an_empty_or_too_large_value_is_refused_before_the_library_is_asked() {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "old-value").expect("put");
    assert_eq!(words_key(edit(&fake, &org("NPM_TOKEN"), 1, "")), "azworkspace-kept-value-empty");
    assert_eq!(words_key(edit(&fake, &org("NPM_TOKEN"), 1, &"v".repeat(70_000))), "azworkspace-kept-limit-value");
    assert_eq!(fake.count("edit"), 0);
}

#[test]
fn an_edit_of_a_secret_that_is_gone_or_in_a_read_only_store_is_an_error_with_words() {
    let fake = FakeStores::new();
    assert_eq!(words_key(edit(&fake, &org("NPM_TOKEN"), 1, "new-value")), "azworkspace-store-err-not-found");
    fake.connect("Mirror", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadOnly))).expect("connect");
    let secret = SecretKey { store: "Mirror".to_string(), scope: Scope::org(), name: "NPM_TOKEN".to_string() };
    assert_eq!(words_key(edit(&fake, &secret, 1, "new-value")), "azworkspace-store-err-not-found", "an edit reads before it writes");
    fake.write_elsewhere(&secret, "old-value").expect("a secret");
    assert_eq!(words_key(edit(&fake, &secret, 1, "new-value")), "azworkspace-store-err-read-only");
}

// ---- who may ----

#[test]
fn only_those_who_may_change_the_runners_may_change_secrets() {
    let ws = sample_with_runners();
    assert_eq!(ws.may_manage_secrets(&owner(&ws)), Ok(()));
    assert_eq!(words_key(ws.may_manage_secrets(&member(&ws))), "azworkspace-kept-not-allowed");
    assert_eq!(words_key(ws.may_manage_secrets("nobody@example.org")), "azworkspace-model-unknown");
}

// ---- the runners and the names ----

/// The sample with runners, plus the name NPM_TOKEN that the first two runners may see.
fn with_npm_token() -> (Workspace, String) {
    let mut ws = sample_with_runners();
    let actor = owner(&ws);
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let id = ws.add_secret(&c, "NPM_TOKEN").expect("a name").id;
    for server in ws.runner_servers().into_iter().take(2).map(|s| s.id.clone()).collect::<Vec<_>>() {
        ws.set_secret_access(&c, &server, &id, true).expect("access");
    }
    (ws, actor)
}

#[test]
fn the_runners_that_may_see_a_secret_are_found_by_its_name_without_regard_to_case() {
    let (ws, _) = with_npm_token();
    assert_eq!(ws.runners_seeing_secret("NPM_TOKEN"), vec!["Build runner 1".to_string(), "Build runner 2".to_string()]);
    assert_eq!(ws.runners_seeing_secret("npm_token"), vec!["Build runner 1".to_string(), "Build runner 2".to_string()]);
    assert!(ws.runners_seeing_secret("OTHER_TOKEN").is_empty());
}

#[test]
fn a_saved_name_is_put_into_the_list_of_the_runners_once() {
    let mut ws = sample_with_runners();
    let actor = owner(&ws);
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let before = ws.runners.secrets.len();
    assert_eq!(ws.link_secret_name(&c, "NPM_TOKEN"), Ok(true));
    assert_eq!(ws.link_secret_name(&c, "npm_token"), Ok(false), "it is there");
    assert_eq!(ws.runners.secrets.len(), before + 1);
    let rev = ws.runners.rev;
    assert_eq!(ws.link_secret_name(&c, "NPM_TOKEN"), Ok(false));
    assert_eq!(ws.runners.rev, rev, "nothing changed");
}

// ---- deleting a secret ----

fn stored() -> FakeStores {
    let fake = FakeStores::new();
    fake.put(&org("NPM_TOKEN"), "one-value").expect("put");
    fake.put(&org("NPM_TOKEN"), "two-value").expect("put");
    fake
}

#[test]
fn the_plan_of_a_delete_lists_the_runners_that_may_see_the_secret() {
    let (ws, _) = with_npm_token();
    let fake = stored();
    let plan = plan_delete(&ws, &fake.list(BUILT_IN_STORE).expect("list"), &org("NPM_TOKEN"));
    assert!(plan.last_of_name);
    assert_eq!(plan.runners, vec!["Build runner 1".to_string(), "Build runner 2".to_string()]);
}

#[test]
fn a_delete_takes_the_name_from_every_runner_then_deletes_and_says_how_many_versions_went() {
    let (mut ws, actor) = with_npm_token();
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let fake = stored();
    let plan = plan_delete(&ws, &fake.list(BUILT_IN_STORE).expect("list"), &org("NPM_TOKEN"));
    let rev = ws.runners.rev;
    let ticket = begin_delete(&mut ws, &c, &plan).expect("begun");
    assert!(ws.runners.secrets.iter().all(|s| s.name != "NPM_TOKEN"), "the name is not in the list any more");
    assert!(ws.runners_seeing_secret("NPM_TOKEN").is_empty());
    assert!(ws.runners.settings.iter().all(|setting| setting.secrets.iter().all(|id| ws.runners.secret(id).is_some())), "no runner lists an id that is not a name");
    assert!(ws.runners.rev > rev, "the signed settings change");
    let done = finish_delete(&mut ws, ticket, fake.delete_secret(&org("NPM_TOKEN"))).expect("done");
    assert_eq!(done, Deleted { key: org("NPM_TOKEN"), versions: 2, runners: 2 });
    assert_eq!(fake.list(BUILT_IN_STORE), Ok(Vec::new()), "it is gone");
    assert!(ws.runners_seeing_secret("NPM_TOKEN").is_empty());
}

#[test]
fn when_the_library_does_not_delete_the_lists_of_the_runners_are_as_they_were() {
    let (mut ws, actor) = with_npm_token();
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let fake = stored();
    fake.fail_once("delete_secret", StoreError::Unreachable);
    let before = ws.runners.clone();
    let plan = plan_delete(&ws, &fake.list(BUILT_IN_STORE).expect("list"), &org("NPM_TOKEN"));
    let ticket = begin_delete(&mut ws, &c, &plan).expect("begun");
    assert_ne!(ws.runners, before, "the lists were changed for the call");
    let refused = finish_delete(&mut ws, ticket, fake.delete_secret(&org("NPM_TOKEN")));
    assert_eq!(words_key(refused), "azworkspace-store-err-unreachable");
    assert_eq!(ws.runners, before, "every field is back: names, switches, the counter and the revision");
    assert_eq!(ws.runners_seeing_secret("NPM_TOKEN").len(), 2);
    assert_eq!(fake.list(BUILT_IN_STORE).expect("list").len(), 1, "the secret is still there");
}

#[test]
fn a_read_only_store_does_not_delete_and_the_lists_come_back() {
    let (mut ws, actor) = with_npm_token();
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let fake = FakeStores::new();
    fake.connect("Mirror", StoreKind::Libsql, TEAM, Some(database_token(Access::ReadOnly))).expect("connect");
    let secret = SecretKey { store: "Mirror".to_string(), scope: Scope::org(), name: "NPM_TOKEN".to_string() };
    let before = ws.runners.clone();
    let plan = plan_delete(&ws, &[SecretInfo { name: "NPM_TOKEN".to_string(), scope: Scope::org(), version: 1, created_at: 1 }], &secret);
    let ticket = begin_delete(&mut ws, &c, &plan).expect("begun");
    let refused = finish_delete(&mut ws, ticket, fake.delete_secret(&secret));
    assert_eq!(words_key(refused), "azworkspace-store-err-read-only");
    assert_eq!(ws.runners, before);
}

#[test]
fn a_secret_whose_name_is_also_kept_in_another_scope_leaves_the_runners_alone() {
    let (mut ws, actor) = with_npm_token();
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let fake = stored();
    fake.put(&key(Scope::of(ScopeKind::Env, "production"), "NPM_TOKEN"), "env-value").expect("put");
    let listed = fake.list(BUILT_IN_STORE).expect("list");
    let plan = plan_delete(&ws, &listed, &org("NPM_TOKEN"));
    assert!(!plan.last_of_name, "the environment's secret still has the name");
    assert!(plan.runners.is_empty(), "nothing changes for a runner");
    let before = ws.runners.clone();
    let ticket = begin_delete(&mut ws, &c, &plan).expect("begun");
    assert_eq!(ws.runners, before);
    let done = finish_delete(&mut ws, ticket, fake.delete_secret(&org("NPM_TOKEN"))).expect("done");
    assert_eq!((done.versions, done.runners), (2, 0));
    assert_eq!(ws.runners_seeing_secret("NPM_TOKEN").len(), 2, "they still see the name, now of the environment's secret");
}

#[test]
fn a_secret_that_no_runner_sees_is_deleted_without_touching_the_lists() {
    let mut ws = sample_with_runners();
    let actor = owner(&ws);
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let fake = stored();
    let before = ws.runners.clone();
    let plan = plan_delete(&ws, &fake.list(BUILT_IN_STORE).expect("list"), &org("NPM_TOKEN"));
    assert!(plan.last_of_name && plan.runners.is_empty());
    let ticket = begin_delete(&mut ws, &c, &plan).expect("begun");
    assert_eq!(ws.runners, before);
    assert!(finish_delete(&mut ws, ticket, fake.delete_secret(&org("NPM_TOKEN"))).is_ok());
}

#[test]
fn a_person_who_may_not_changes_nothing_and_the_library_is_not_asked() {
    let (mut ws, _) = with_npm_token();
    let actor = member(&ws);
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let fake = stored();
    let before = ws.runners.clone();
    let plan = plan_delete(&ws, &fake.list(BUILT_IN_STORE).expect("list"), &org("NPM_TOKEN"));
    assert_eq!(words_key(begin_delete(&mut ws, &c, &plan)), "azworkspace-kept-not-allowed");
    assert_eq!(ws.runners, before);
    assert_eq!(fake.count("delete_secret"), 0);
}

#[test]
fn a_secret_that_was_deleted_meanwhile_is_not_found_and_the_lists_come_back() {
    let (mut ws, actor) = with_npm_token();
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let fake = stored();
    let before = ws.runners.clone();
    let plan = plan_delete(&ws, &fake.list(BUILT_IN_STORE).expect("list"), &org("NPM_TOKEN"));
    fake.delete_secret(&org("NPM_TOKEN")).expect("somebody else deleted it");
    let ticket = begin_delete(&mut ws, &c, &plan).expect("begun");
    let refused = finish_delete(&mut ws, ticket, fake.delete_secret(&org("NPM_TOKEN")));
    assert_eq!(words_key(refused), "azworkspace-store-err-not-found");
    assert_eq!(ws.runners, before);
}

// ---- the caps are in the table ----

#[test]
fn the_new_caps_of_the_screens_are_realistic_and_not_zero() {
    let limits = Limits::default();
    assert_eq!((limits.store_address_chars, limits.store_token_chars), (2048, 8192));
    assert!(limits.store_token_chars >= 1024, "a Turso token is about 500 characters");
}

// ---- a secret in a job ----

#[test]
fn a_secret_says_the_line_that_hands_it_to_a_job() {
    let line = |scope: Scope, active: bool| job_line("team", active, &SecretInfo { name: "GH_TOKEN".to_string(), scope, version: 1, created_at: 0 });
    assert_eq!(line(Scope::org(), true), "azci run --secret GH_TOKEN -- 'COMMAND'");
    assert_eq!(line(Scope::of(ScopeKind::Repo, "me/ci"), true), "azci run --secret GH_TOKEN --repo me/ci -- 'COMMAND'");
    assert_eq!(line(Scope::of(ScopeKind::Env, "production"), true), "azci run --secret GH_TOKEN --env production -- 'COMMAND'");
    assert_eq!(line(Scope::of(ScopeKind::Runner, "build-runner-1"), true), "azci run --secret GH_TOKEN --node build-runner-1 -- 'COMMAND'");
    assert_eq!(line(Scope::of(ScopeKind::Runner, LOCAL_RUNNER), true), "azci run --secret GH_TOKEN -- 'COMMAND'");
    assert_eq!(line(Scope::org(), false), "azci run --secret GH_TOKEN --store team -- 'COMMAND'");
}

#[test]
fn a_secret_is_kept_for_a_runner_under_the_name_its_azci_goes_by() {
    let ws = sample_with_runners();
    let targets = ws.runner_targets();
    assert_eq!(targets.len(), ws.runner_servers().len());
    let caps = Caps::default();
    for (name, target) in &targets {
        assert!(valid_target(ScopeKind::Runner, target, &caps), "{name}: {target}");
    }
}

#[test]
fn a_runner_is_refused_a_secret_until_it_may_see_it() {
    let mut ws = sample_with_runners();
    let actor = owner(&ws);
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let (name, target) = ws.runner_targets().remove(0);
    let not_ticked = Some(Unseen::NotTicked(name));
    assert_eq!(ws.runner_refused(&target, "GH_TOKEN"), not_ticked, "no list names it");
    let added = ws.add_secret(&c, "GH_TOKEN").expect("a name");
    assert_eq!(ws.runner_refused(&target, "GH_TOKEN"), not_ticked, "a new name is seen by nobody");
    let server = ws.runner_servers()[0].id.clone();
    ws.set_secret_access(&c, &server, &added.id, true).expect("access");
    assert_eq!(ws.runner_refused(&target, "gh_token"), None);
    assert_eq!(ws.runner_refused(LOCAL_RUNNER, "OTHER"), None, "this computer");
    assert_eq!(ws.runner_refused(LOCAL_RUNNER, "GH_TOKEN"), None, "this computer");
}

#[test]
fn a_machine_that_is_no_runner_gets_nothing_the_workspace_decides_about() {
    let mut ws = sample_with_runners();
    let actor = owner(&ws);
    let limits = Limits::default();
    let c = RunnersCtx { actor: &actor, today: TODAY, limits: &limits };
    let (_, target) = ws.runner_targets().remove(0);
    let added = ws.add_secret(&c, "GH_TOKEN").expect("a name");
    let server = ws.runner_servers()[0].id.clone();
    ws.set_secret_access(&c, &server, &added.id, true).expect("access");
    // the runner may see it; the same runner under another name of the network, and a machine of the terminal, may not
    assert_eq!(ws.runner_refused(&target, "GH_TOKEN"), None);
    for other in [format!("{target}-2"), "a-machine-of-the-terminal".to_string()] {
        assert_eq!(ws.runner_refused(&other, "GH_TOKEN"), Some(Unseen::NoRunner), "{other}");
        assert_eq!(ws.runner_refused(&other, "NOT_IN_THE_LIST"), Some(Unseen::NoRunner), "{other}");
    }
    // the last runner is gone: the names the workspace has are still its to decide
    for server in &mut ws.servers {
        server.roles.retain(|role| *role != ServerRole::Runner);
    }
    assert_eq!(ws.runner_refused(&target, "GH_TOKEN"), Some(Unseen::NoRunner));
    assert_eq!(ws.runner_refused(&target, "NOT_IN_THE_LIST"), None, "neither the machine nor the secret is of this workspace");
}
