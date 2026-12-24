use std::sync::Arc;

use azul::biometric::BiometricResult;
use azworkspace_core::{
    limits::Limits,
    runners_sample::sample_with_runners,
    secret_stores::{Access, CheckError, Scope, ScopeKind, SecretKey, StoreError, StoreKind},
    secret_stores_fake::{account_token, database_token, rejected_token, FakeCheck, FakeStores, NoCheck},
};

use super::*;
use crate::{ws::Services, ws_e2e::press, ws_jobs::WsResult};

/// A window on the sample runners, with fakes it holds on to: the stores, and the person who answers the check.
struct Bench {
    ws: Ws,
    fake: Arc<FakeStores>,
    check: Arc<FakeCheck>,
}

fn bench() -> Bench {
    let fake = Arc::new(FakeStores::sample());
    let check = Arc::new(FakeCheck::allow());
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.services.secrets = SecretServices { stores: fake.clone(), check: check.clone(), system: None, keeper: None };
    Bench { ws, fake, check }
}

/// A bench whose first look was made.
fn looked() -> Bench {
    let mut b = bench();
    press(&mut b.ws, Act::Secrets(SecretsAct::Reload));
    b
}

fn secrets(act: SecretsAct) -> Act {
    Act::Secrets(act)
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn arg(ws: &Ws, name: &str) -> String {
    ws.notice.as_ref().and_then(|words| words.get(name)).unwrap_or_default().to_string()
}

fn key(store: &str, scope: Scope, name: &str) -> SecretKey {
    SecretKey { store: store.to_string(), scope, name: name.to_string() }
}

fn local(name: &str) -> SecretKey {
    key("local", Scope::org(), name)
}

fn names(ws: &Ws) -> Vec<String> {
    ws.secrets_ui.view.secrets.iter().map(|s| s.name.clone()).collect()
}

fn stores(ws: &Ws) -> Vec<String> {
    ws.secrets_ui.view.stores.iter().map(|s| s.name.clone()).collect()
}

/// The buttons as a worker and the window do them, one at a time: the job, its answer, what the answer asks for.
fn go(ws: &mut Ws, act: SecretsAct) -> Option<Next> {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    let mut next = None;
    for effect in out {
        let Effect::Job(job) = effect else { continue };
        let WsJob::Secrets(job) = *job else { panic!("a job of the secrets") };
        ws.running = ws.running.saturating_sub(1);
        let answer = run(*job, &ws.limits);
        next = Some(apply(ws, answer));
    }
    ws.busy = None;
    next
}

fn type_in(ws: &mut Ws, field: SecretField, text: &str) {
    ws.drafts.secrets.set(field, text);
}

fn is_rotated_value(text: &str) -> bool {
    text.len() == 40 && text.chars().all(|c| c.is_ascii_alphanumeric())
}

// ---- the first look ----

#[test]
fn the_first_look_reads_the_stores_and_the_secrets_of_the_active_one() {
    let mut b = bench();
    assert!(!b.ws.secrets_ui.loaded);
    press(&mut b.ws, secrets(SecretsAct::Reload));
    assert!(b.ws.secrets_ui.loaded);
    assert_eq!(stores(&b.ws), vec!["local", "team-turso"]);
    assert_eq!(b.ws.secrets_ui.view.active, "local");
    assert_eq!(names(&b.ws), vec!["NPM_TOKEN", "PAGES_DEPLOY_KEY", "SIGNING_KEY"]);
    assert!(b.ws.notice.is_none());
    assert_eq!(b.ws.running, 0);
    assert!(b.ws.busy.is_none());
}

#[test]
fn the_look_is_asked_for_only_by_the_open_tab_of_a_real_run() {
    let mut b = bench();
    b.ws.open_section(Section::Runners);
    let stores = b.ws.views().iter().position(|view| *view == View::Stores).expect("a tab");
    // a sample run never looks by itself
    b.ws.open_section(Section::Runners);
    b.ws.tab = stores;
    assert_eq!(due(&b.ws, 0), None);
    b.ws.services.sample_dns = None;
    assert_eq!(due(&b.ws, 0), Some(SecretsAct::Reload));
    // another tab, another section
    b.ws.tab = stores - 1;
    assert_eq!(due(&b.ws, 0), None);
    b.ws.open_section(Section::Overview);
    assert_eq!(due(&b.ws, 0), None);
    // work is running, or the first start is open
    b.ws.open_section(Section::Runners);
    b.ws.tab = stores;
    b.ws.running = 1;
    assert_eq!(due(&b.ws, 0), None);
    b.ws.running = 0;
    b.ws.onboarding_open = true;
    assert_eq!(due(&b.ws, 0), None);
    b.ws.onboarding_open = false;
    // once read, it is not asked again
    b.ws.secrets_ui.loaded = true;
    assert_eq!(due(&b.ws, 0), None);
}

#[test]
fn a_build_without_the_library_says_so_and_nothing_can_be_saved() {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.services.secrets = SecretServices::real();
    press(&mut ws, secrets(SecretsAct::Reload));
    assert!(ws.secrets_ui.loaded);
    assert_eq!(ws.secrets_ui.view.keyring.as_ref().map(|w| w.key.as_str()), Some("azworkspace-store-err-not-built"));
    assert!(ws.secrets_ui.view.stores.is_empty());
    press(&mut ws, secrets(SecretsAct::Save));
    assert_eq!(notice(&ws), Some("azworkspace-store-err-not-built"));
}

#[test]
fn a_save_before_the_first_look_says_that_the_stores_are_not_read() {
    let mut b = bench();
    let mut out = Vec::new();
    reduce(&mut b.ws, SecretsAct::Save, &mut out);
    assert!(out.is_empty());
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-not-loaded"));
    assert_eq!(b.fake.calls().len(), 0);
}

// ---- who may ----

#[test]
fn a_member_may_not_change_a_store_or_a_secret_or_see_a_value() {
    let mut b = looked();
    let ben = b.ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "ben")).map(|p| p.id.clone()).expect("a member");
    assert!(b.ws.workspace.may_manage_secrets(&ben).is_err());
    b.ws.groups_ui.actor = Some(ben);
    let before = b.fake.calls().len();
    let team = key("team-turso", Scope::org(), "REGISTRY_TOKEN");
    for act in [
        SecretsAct::Sheet(SecretSheet::Connect),
        SecretsAct::Sheet(SecretSheet::New),
        SecretsAct::AskDelete(local("NPM_TOKEN")),
        SecretsAct::Connect,
        SecretsAct::Switch("team-turso".to_string()),
        SecretsAct::CheckStore("team-turso".to_string()),
        SecretsAct::DeleteStore("team-turso".to_string()),
        SecretsAct::Save,
        SecretsAct::MakeRandom,
        SecretsAct::Show(local("NPM_TOKEN")),
        SecretsAct::EditOpen(local("NPM_TOKEN")),
        SecretsAct::Rotate(team),
    ] {
        b.ws.notice = None;
        let mut out = Vec::new();
        reduce(&mut b.ws, act.clone(), &mut out);
        assert!(out.is_empty(), "{act:?} started work");
        assert_eq!(notice(&b.ws), Some("azworkspace-kept-not-allowed"), "{act:?}");
        assert_eq!(b.ws.sheet, Sheet::None, "{act:?}");
    }
    assert_eq!(b.fake.calls().len(), before, "nothing reached the stores");
    assert!(b.check.asked().is_empty(), "nobody was asked");
}

// ---- connecting, switching, testing, forgetting a store ----

fn fill_connect(ws: &mut Ws, name: &str, address: &str, token: &str) {
    press(ws, secrets(SecretsAct::Sheet(SecretSheet::Connect)));
    assert_eq!(ws.sheet, Sheet::Secrets(SecretSheet::Connect));
    type_in(ws, SecretField::StoreName, name);
    type_in(ws, SecretField::StoreAddress, address);
    type_in(ws, SecretField::StoreToken, token);
}

#[test]
fn a_token_that_may_write_is_tested_kept_and_the_active_store_stays() {
    let mut b = looked();
    fill_connect(&mut b.ws, "team-two", "libsql://team-two-example.turso.io", &database_token(Access::ReadWrite));
    press(&mut b.ws, secrets(SecretsAct::Connect));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-connected-rw"));
    assert_eq!(arg(&b.ws, "name"), "team-two");
    assert_eq!(b.ws.sheet, Sheet::None);
    assert_eq!(stores(&b.ws), vec!["local", "team-turso", "team-two"]);
    assert_eq!(b.ws.secrets_ui.view.active, "local");
    assert_eq!(b.ws.secrets_ui.access_of("team-two"), Some(Access::ReadWrite));
    assert!(b.fake.keyring_ids().contains(&"azlin-store-team-two".to_string()));
    // the form is wiped with its sheet
    assert!(b.ws.drafts.secrets.get(SecretField::StoreToken).is_empty());
    assert!(b.ws.drafts.secrets.get(SecretField::StoreName).is_empty());
}

#[test]
fn a_token_that_may_only_read_is_said_to_be_read_only() {
    let mut b = looked();
    fill_connect(&mut b.ws, "team-ro", "libsql://team-ro-example.turso.io", &database_token(Access::ReadOnly));
    press(&mut b.ws, secrets(SecretsAct::Connect));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-connected-ro"));
    assert_eq!(b.ws.secrets_ui.access_of("team-ro"), Some(Access::ReadOnly));
}

#[test]
fn an_account_token_and_a_token_the_store_does_not_take_are_refused_and_wiped() {
    for (token, words) in [(account_token(), "azworkspace-store-err-account-token"), (rejected_token(), "azworkspace-store-err-token-rejected")] {
        let mut b = looked();
        fill_connect(&mut b.ws, "team-bad", "libsql://team-bad-example.turso.io", &token);
        press(&mut b.ws, secrets(SecretsAct::Connect));
        assert_eq!(notice(&b.ws), Some(words));
        assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::Connect), "the form stays open");
        assert!(b.ws.drafts.secrets.get(SecretField::StoreToken).is_empty(), "the token is not kept in the form");
        assert_eq!(b.ws.drafts.secrets.get(SecretField::StoreName), "team-bad");
        assert_eq!(stores(&b.ws), vec!["local", "team-turso"]);
        assert!(!b.fake.keyring_ids().contains(&"azlin-store-team-bad".to_string()));
    }
}

#[test]
fn a_form_with_a_missing_part_or_a_taken_name_is_refused_with_words() {
    let mut b = looked();
    fill_connect(&mut b.ws, "", "libsql://x-example.turso.io", &database_token(Access::ReadWrite));
    press(&mut b.ws, secrets(SecretsAct::Connect));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-name-empty"));
    type_in(&mut b.ws, SecretField::StoreName, "team-turso");
    press(&mut b.ws, secrets(SecretsAct::Connect));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-exists"));
    type_in(&mut b.ws, SecretField::StoreName, "two words");
    press(&mut b.ws, secrets(SecretsAct::Connect));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-bad-name"));
    type_in(&mut b.ws, SecretField::StoreName, "team-three");
    type_in(&mut b.ws, SecretField::StoreAddress, "http://x-example.turso.io");
    press(&mut b.ws, secrets(SecretsAct::Connect));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-bad-address"));
    assert_eq!(stores(&b.ws), vec!["local", "team-turso"]);
}

#[test]
fn a_local_file_store_is_connected_without_a_token() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::Sheet(SecretSheet::Connect)));
    press(&mut b.ws, secrets(SecretsAct::PickKind(StoreKind::Azlin)));
    assert_eq!(b.ws.secrets_ui.kind, StoreKind::Azlin);
    type_in(&mut b.ws, SecretField::StoreName, "second-file");
    type_in(&mut b.ws, SecretField::StoreAddress, "/azworkspace-test-second-file.db");
    press(&mut b.ws, secrets(SecretsAct::Connect));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-connected-rw"));
    assert!(stores(&b.ws).contains(&"second-file".to_string()));
}

#[test]
fn the_store_in_use_is_switched_and_its_secrets_are_read() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::Switch("team-turso".to_string())));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-switched"));
    assert_eq!(arg(&b.ws, "name"), "team-turso");
    assert_eq!(b.ws.secrets_ui.view.active, "team-turso");
    assert_eq!(names(&b.ws), vec!["CHAT_WEBHOOK", "REGISTRY_TOKEN"]);
    press(&mut b.ws, secrets(SecretsAct::Switch("nowhere".to_string())));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-not-found"));
    assert_eq!(b.ws.secrets_ui.view.active, "team-turso");
}

#[test]
fn the_token_of_a_store_is_tested_again_and_a_revoked_one_says_so() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::CheckStore("team-turso".to_string())));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-tested-rw"));
    assert_eq!(b.ws.secrets_ui.access_of("team-turso"), Some(Access::ReadWrite));
    b.fake.revoke_token("team-turso");
    press(&mut b.ws, secrets(SecretsAct::CheckStore("team-turso".to_string())));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-token-rejected"));
    b.fake.set_reachable("libsql://team-ci-example.turso.io", false);
    press(&mut b.ws, secrets(SecretsAct::CheckStore("team-turso".to_string())));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-unreachable"));
}

#[test]
fn a_store_is_forgotten_here_and_nothing_is_deleted_at_the_service() {
    let mut b = looked();
    let address = "libsql://team-ci-example.turso.io";
    assert_eq!(b.fake.kept_at(address), 2);
    press(&mut b.ws, secrets(SecretsAct::Sheet(SecretSheet::DeleteStore("team-turso".to_string()))));
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::DeleteStore("team-turso".to_string())));
    press(&mut b.ws, secrets(SecretsAct::DeleteStore("team-turso".to_string())));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-deleted"));
    assert_eq!(b.ws.sheet, Sheet::None);
    assert_eq!(stores(&b.ws), vec!["local"]);
    assert!(!b.fake.keyring_ids().contains(&"azlin-store-team-turso".to_string()), "its token left the keyring");
    assert_eq!(b.fake.kept_at(address), 2, "the secrets stay at the service");
    assert_eq!(b.ws.secrets_ui.access_of("team-turso"), None);
}

#[test]
fn the_store_in_use_and_the_built_in_store_are_not_forgotten() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::Sheet(SecretSheet::DeleteStore("local".to_string()))));
    press(&mut b.ws, secrets(SecretsAct::DeleteStore("local".to_string())));
    assert!(matches!(notice(&b.ws), Some("azworkspace-store-err-active" | "azworkspace-store-err-built-in")));
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::DeleteStore("local".to_string())), "the question stays with the refusal");
    press(&mut b.ws, secrets(SecretsAct::Switch("team-turso".to_string())));
    press(&mut b.ws, secrets(SecretsAct::DeleteStore("team-turso".to_string())));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-active"));
    assert_eq!(stores(&b.ws), vec!["local", "team-turso"]);
}

#[test]
fn a_store_whose_key_is_lost_on_this_computer_is_said_with_the_item() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::Switch("team-turso".to_string())));
    b.fake.lose_key("team-turso");
    press(&mut b.ws, secrets(SecretsAct::Reload));
    let problem = b.ws.secrets_ui.view.problem.as_ref().expect("the list could not be read");
    assert_eq!(problem.key, "azworkspace-store-err-missing-key");
    assert_eq!(problem.get("item"), Some("azlin-store-team-turso"));
}

// ---- a new secret ----

fn open_new(ws: &mut Ws, name: &str, value: &str) {
    press(ws, secrets(SecretsAct::Sheet(SecretSheet::New)));
    assert_eq!(ws.sheet, Sheet::Secrets(SecretSheet::New));
    type_in(ws, SecretField::Name, name);
    type_in(ws, SecretField::Value, value);
}

#[test]
fn a_new_secret_is_saved_in_the_active_store_and_its_name_goes_into_the_list_of_the_runners() {
    let mut b = looked();
    open_new(&mut b.ws, "RELEASE_KEY", "first-value");
    assert!(b.ws.workspace.runners.secrets.iter().all(|s| s.name != "RELEASE_KEY"));
    let next = go(&mut b.ws, SecretsAct::Save).expect("a job");
    assert!(next.save, "the list of the runners changed");
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-saved"));
    assert_eq!(arg(&b.ws, "version"), "1");
    assert_eq!(b.ws.sheet, Sheet::None);
    assert!(names(&b.ws).contains(&"RELEASE_KEY".to_string()));
    assert!(b.ws.workspace.runners.secrets.iter().any(|s| s.name == "RELEASE_KEY"));
    assert_eq!(b.fake.value_of(&local("RELEASE_KEY")).as_deref(), Some("first-value"));
    assert!(b.ws.drafts.secrets.get(SecretField::Value).is_empty(), "the value is not kept in the form");
    // a second version of the same name: the lists of the runners stay, nothing to save
    open_new(&mut b.ws, "RELEASE_KEY", "second-value");
    let next = go(&mut b.ws, SecretsAct::Save).expect("a job");
    assert!(!next.save);
    assert_eq!(arg(&b.ws, "version"), "2");
    assert_eq!(b.ws.workspace.runners.secrets.iter().filter(|s| s.name == "RELEASE_KEY").count(), 1);
}

#[test]
fn a_secret_of_a_scope_with_a_target_is_saved_in_that_scope() {
    let mut b = looked();
    open_new(&mut b.ws, "DEPLOY_HOOK", "hook-value");
    press(&mut b.ws, secrets(SecretsAct::PickScope(ScopeKind::Repo)));
    press(&mut b.ws, secrets(SecretsAct::Save));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-target-empty"));
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::New), "the form stays");
    type_in(&mut b.ws, SecretField::Target, "azlin/site");
    press(&mut b.ws, secrets(SecretsAct::Save));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-saved"));
    let saved = key("local", Scope::of(ScopeKind::Repo, "azlin/site"), "DEPLOY_HOOK");
    assert_eq!(b.fake.value_of(&saved).as_deref(), Some("hook-value"));
    // a change of scope clears what the old scope named
    open_new(&mut b.ws, "OTHER", "v");
    press(&mut b.ws, secrets(SecretsAct::PickScope(ScopeKind::Env)));
    type_in(&mut b.ws, SecretField::Target, "production");
    press(&mut b.ws, secrets(SecretsAct::PickScope(ScopeKind::Runner)));
    assert!(b.ws.drafts.secrets.get(SecretField::Target).is_empty());
    press(&mut b.ws, secrets(SecretsAct::PickTarget("build-runner-1".to_string())));
    assert_eq!(b.ws.drafts.secrets.get(SecretField::Target), "build-runner-1");
}

#[test]
fn a_name_a_value_or_a_target_against_the_rules_is_refused_and_nothing_is_written() {
    let mut b = looked();
    let caps = b.ws.secret_caps();
    for (name, value, words) in [
        ("", "v", "azworkspace-kept-name-empty"),
        ("not a name", "v", "azworkspace-store-err-bad-name"),
        ("FINE_NAME", "", "azworkspace-kept-value-empty"),
        ("FINE_NAME", "a\0b", "azworkspace-kept-value-nul"),
    ] {
        open_new(&mut b.ws, name, value);
        press(&mut b.ws, secrets(SecretsAct::Save));
        assert_eq!(notice(&b.ws), Some(words), "{name:?}");
        assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::New));
    }
    open_new(&mut b.ws, &"N".repeat(caps.name_chars + 1), "v");
    press(&mut b.ws, secrets(SecretsAct::Save));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-limit-name"));
    open_new(&mut b.ws, "FINE_NAME", &"x".repeat(caps.value_bytes + 1));
    press(&mut b.ws, secrets(SecretsAct::Save));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-limit-value"));
    assert_eq!(b.fake.count("put"), 1, "only the name that is no variable name reached the library: the rule of a name is the library's");
    assert_eq!(b.fake.value_of(&local("FINE_NAME")), None);
}

#[test]
fn a_secret_made_at_random_gets_forty_letters_and_digits_and_no_typed_value() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::Sheet(SecretSheet::New)));
    type_in(&mut b.ws, SecretField::Name, "GENERATED_KEY");
    press(&mut b.ws, secrets(SecretsAct::MakeRandom));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-saved"));
    let value = b.fake.value_of(&local("GENERATED_KEY")).expect("a value");
    assert!(is_rotated_value(&value), "{} characters", value.len());
    assert!(b.ws.workspace.runners.secrets.iter().any(|s| s.name == "GENERATED_KEY"));
}

#[test]
fn a_store_that_only_reads_refuses_a_save_with_its_words() {
    let mut b = looked();
    fill_connect(&mut b.ws, "reader", "libsql://reader-example.turso.io", &database_token(Access::ReadOnly));
    press(&mut b.ws, secrets(SecretsAct::Connect));
    press(&mut b.ws, secrets(SecretsAct::Switch("reader".to_string())));
    open_new(&mut b.ws, "SOME_KEY", "v");
    press(&mut b.ws, secrets(SecretsAct::Save));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-read-only"));
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::New));
    assert!(b.ws.workspace.runners.secrets.iter().all(|s| s.name != "SOME_KEY"), "the name is not linked for a secret that was not kept");
}

// ---- a value on the screen ----

#[test]
fn a_value_is_shown_only_after_the_check_and_leaves_the_screen_with_its_sheet() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::Show(local("NPM_TOKEN"))));
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::Shown));
    let shown = b.ws.secrets_ui.shown.as_ref().expect("a value");
    assert_eq!(shown.value.as_str(), "sample-value-of-NPM_TOKEN");
    assert_eq!(shown.version, 1);
    assert_eq!(b.check.asked(), vec!["azworkspace-kept-check-show".to_string()]);
    assert!(!format!("{:?}", b.ws.secrets_ui).contains("sample-value-of-NPM_TOKEN"), "the value does not print");
    press(&mut b.ws, secrets(SecretsAct::Hide));
    assert_eq!(b.ws.sheet, Sheet::None);
    assert!(b.ws.secrets_ui.shown.is_none());
}

#[test]
fn a_person_who_says_no_sees_no_value_and_the_library_is_not_asked() {
    for (answer, words) in [(CheckError::Denied, "azworkspace-kept-check-denied"), (CheckError::Cancelled, "azworkspace-kept-check-cancelled"), (CheckError::Unavailable, "azworkspace-kept-check-unavailable"), (CheckError::NotNow, "azworkspace-kept-check-not-now")] {
        let mut b = looked();
        b.check.answer(Err(answer));
        press(&mut b.ws, secrets(SecretsAct::Show(local("NPM_TOKEN"))));
        assert_eq!(notice(&b.ws), Some(words));
        assert!(b.ws.secrets_ui.shown.is_none());
        assert_eq!(b.ws.sheet, Sheet::None);
        assert_eq!(b.fake.count("get"), 0, "the value was not read");
    }
}

#[test]
fn a_secret_that_is_gone_since_the_list_was_read_says_so() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::Show(local("NOT_THERE"))));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-not-found"));
    assert!(b.ws.secrets_ui.shown.is_none());
}

// ---- edit ----

#[test]
fn an_edit_is_saved_as_the_next_version_when_nobody_changed_the_secret() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::EditOpen(local("NPM_TOKEN"))));
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::Edit));
    assert_eq!(b.check.asked(), vec!["azworkspace-kept-check-edit".to_string()]);
    type_in(&mut b.ws, SecretField::NewValue, "edited-value");
    press(&mut b.ws, secrets(SecretsAct::EditSave));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-edited"));
    assert_eq!(arg(&b.ws, "version"), "2");
    assert_eq!(b.ws.sheet, Sheet::None);
    assert_eq!(b.fake.value_of(&local("NPM_TOKEN")).as_deref(), Some("edited-value"));
    assert!(b.ws.secrets_ui.shown.is_none());
    assert!(b.ws.drafts.secrets.get(SecretField::NewValue).is_empty());
}

#[test]
fn an_edit_against_a_secret_that_changed_in_between_writes_nothing_and_is_reloaded() {
    let mut b = looked();
    let npm = local("NPM_TOKEN");
    press(&mut b.ws, secrets(SecretsAct::EditOpen(npm.clone())));
    type_in(&mut b.ws, SecretField::NewValue, "my-edit");
    assert_eq!(b.fake.write_elsewhere(&npm, "their-edit"), Some(2));
    press(&mut b.ws, secrets(SecretsAct::EditSave));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-err-conflict"));
    assert_eq!(arg(&b.ws, "version"), "2");
    assert_eq!(b.ws.secrets_ui.conflict, Some(2));
    assert_eq!(b.fake.value_of(&npm).as_deref(), Some("their-edit"), "nothing of mine was written");
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::Edit));
    // reload: the value of version 2 is on the screen, what I typed stays
    press(&mut b.ws, secrets(SecretsAct::EditReload));
    let shown = b.ws.secrets_ui.shown.as_ref().expect("the new value");
    assert_eq!((shown.version, shown.value.as_str()), (2, "their-edit"));
    assert_eq!(b.ws.secrets_ui.conflict, None);
    assert_eq!(b.ws.drafts.secrets.get(SecretField::NewValue), "my-edit");
    press(&mut b.ws, secrets(SecretsAct::EditSave));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-edited"));
    assert_eq!(arg(&b.ws, "version"), "3");
    assert_eq!(b.fake.value_of(&npm).as_deref(), Some("my-edit"));
}

#[test]
fn an_empty_or_too_long_new_value_is_refused_and_the_edit_stays_open() {
    let mut b = looked();
    let caps = b.ws.secret_caps();
    press(&mut b.ws, secrets(SecretsAct::EditOpen(local("NPM_TOKEN"))));
    press(&mut b.ws, secrets(SecretsAct::EditSave));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-value-empty"));
    type_in(&mut b.ws, SecretField::NewValue, &"x".repeat(caps.value_bytes + 1));
    press(&mut b.ws, secrets(SecretsAct::EditSave));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-limit-value"));
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::Edit));
    assert_eq!(b.fake.value_of(&local("NPM_TOKEN")).as_deref(), Some("sample-value-of-NPM_TOKEN"));
}

#[test]
fn where_the_check_cannot_be_asked_an_edit_replaces_without_showing_and_still_checks_the_version() {
    let mut b = looked();
    b.ws.services.secrets.check = Arc::new(NoCheck);
    let npm = local("NPM_TOKEN");
    let mut out = Vec::new();
    reduce(&mut b.ws, SecretsAct::EditOpen(npm.clone()), &mut out);
    assert!(out.is_empty(), "no job: nothing is read");
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::Edit));
    let shown = b.ws.secrets_ui.shown.as_ref().expect("the version of the list");
    assert_eq!((shown.version, shown.value.as_str()), (1, ""));
    // nothing changed: "reload" says that it is the same
    press(&mut b.ws, secrets(SecretsAct::EditReload));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-edit-blind-same"));
    // somebody else writes: the save is a conflict and nothing of mine is written
    b.fake.write_elsewhere(&npm, "their-edit");
    type_in(&mut b.ws, SecretField::NewValue, "my-edit");
    press(&mut b.ws, secrets(SecretsAct::EditSave));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-err-conflict"));
    assert_eq!(b.fake.value_of(&npm).as_deref(), Some("their-edit"));
    // "reload" takes the version that is there now, and the next save replaces it
    press(&mut b.ws, secrets(SecretsAct::EditReload));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-edit-blind-reload"));
    assert_eq!(arg(&b.ws, "version"), "2");
    assert_eq!(b.ws.secrets_ui.conflict, None);
    press(&mut b.ws, secrets(SecretsAct::EditSave));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-edited"));
    assert_eq!(b.fake.value_of(&npm).as_deref(), Some("my-edit"));
}

#[test]
fn where_the_check_cannot_be_asked_show_says_so_and_a_blind_edit_of_an_unknown_secret_is_refused() {
    let mut b = looked();
    b.ws.services.secrets.check = Arc::new(NoCheck);
    assert!(!b.ws.services.secrets.check.can_ask());
    press(&mut b.ws, secrets(SecretsAct::Show(local("NPM_TOKEN"))));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-check-unavailable"));
    assert!(b.ws.secrets_ui.shown.is_none());
    b.ws.notice = None;
    press(&mut b.ws, secrets(SecretsAct::EditOpen(local("NOT_LISTED"))));
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-not-found"));
    assert_eq!(b.ws.sheet, Sheet::None);
}

/// A bench whose question is the one of the system.
fn with_system() -> (Bench, Arc<SystemCheck>) {
    let mut b = looked();
    let system = Arc::new(SystemCheck::default());
    b.ws.services.secrets.check = system.clone();
    b.ws.services.secrets.system = Some(system.clone());
    (b, system)
}

/// Presses, answers the dialog of the system as the window does, and runs the work that waited for it.
fn press_and_answer(b: &mut Bench, system: &SystemCheck, act: SecretsAct, answer: BiometricResult) {
    let mut out = Vec::new();
    reduce(&mut b.ws, act, &mut out);
    assert!(matches!(out.first(), Some(Effect::AskPerson(why)) if why.get("name") == Some("NPM_TOKEN")), "the dialog comes first: {out:?}");
    system.answered(answer);
    for effect in out {
        if let Effect::Job(job) = effect {
            let answer = crate::ws_jobs::run(*job, &b.ws.limits);
            b.ws.running = b.ws.running.saturating_sub(1);
            crate::ws_jobs::apply(&mut b.ws, answer);
        }
    }
}

#[test]
fn show_opens_the_dialog_of_the_system_and_only_a_yes_brings_the_value() {
    let (mut b, system) = with_system();
    press_and_answer(&mut b, &system, SecretsAct::Show(local("NPM_TOKEN")), BiometricResult::Cancelled);
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-check-cancelled"));
    assert!(b.ws.secrets_ui.shown.is_none());
    press_and_answer(&mut b, &system, SecretsAct::Show(local("NPM_TOKEN")), BiometricResult::Authenticated);
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::Shown));
    assert_eq!(b.ws.secrets_ui.shown.as_ref().map(|s| s.value.as_str()), Some("sample-value-of-NPM_TOKEN"));
}

#[test]
fn a_value_that_comes_after_a_sign_out_is_not_shown_to_whoever_is_here_now() {
    let (mut b, system) = with_system();
    let mut out = Vec::new();
    reduce(&mut b.ws, SecretsAct::Show(local("NPM_TOKEN")), &mut out);
    system.answered(BiometricResult::Authenticated);
    let job = out.into_iter().find_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).expect("the work");
    let answer = crate::ws_jobs::run(job, &b.ws.limits);
    // the store took its time, and the screen was locked meanwhile
    b.ws.lock();
    crate::ws_jobs::apply(&mut b.ws, answer);
    assert!(b.ws.secrets_ui.shown.is_none(), "the value is gone");
    assert_eq!((b.ws.sheet.clone(), notice(&b.ws)), (Sheet::None, None));
}

#[test]
fn a_second_show_waits_until_the_dialog_of_the_first_one_is_answered() {
    let (mut b, _system) = with_system();
    let mut out = Vec::new();
    reduce(&mut b.ws, SecretsAct::Show(local("NPM_TOKEN")), &mut out);
    out.clear();
    reduce(&mut b.ws, SecretsAct::Show(local("NPM_TOKEN")), &mut out);
    assert!(out.is_empty(), "no second dialog and no second work: {out:?}");
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-check-open"));
}

#[test]
fn an_edit_on_a_computer_that_turns_out_to_have_no_question_goes_on_without_the_old_value() {
    let (mut b, system) = with_system();
    press_and_answer(&mut b, &system, SecretsAct::EditOpen(local("NPM_TOKEN")), BiometricResult::Unavailable);
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::Edit));
    assert_eq!(b.ws.secrets_ui.shown.as_ref().map(|s| (s.version, s.value.as_str())), Some((1, "")));
    let mut out = Vec::new();
    reduce(&mut b.ws, SecretsAct::EditOpen(local("NPM_TOKEN")), &mut out);
    assert!(out.is_empty(), "the next edit does not ask again");
}

// ---- new value ----

#[test]
fn a_new_random_value_is_the_next_version_and_is_not_shown() {
    let mut b = looked();
    let npm = local("NPM_TOKEN");
    press(&mut b.ws, secrets(SecretsAct::Sheet(SecretSheet::Rotate(npm.clone()))));
    assert_eq!(b.ws.sheet, Sheet::Secrets(SecretSheet::Rotate(npm.clone())));
    press(&mut b.ws, secrets(SecretsAct::Rotate(npm.clone())));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-rotated"));
    assert_eq!(arg(&b.ws, "name"), "NPM_TOKEN");
    assert_eq!(arg(&b.ws, "version"), "2");
    assert_eq!(b.ws.sheet, Sheet::None);
    assert!(is_rotated_value(&b.fake.value_of(&npm).expect("a value")));
    assert!(b.ws.secrets_ui.shown.is_none());
    assert!(b.check.asked().is_empty(), "a new value needs no look at the old one");
}

#[test]
fn a_new_value_for_a_secret_that_is_not_there_makes_it_as_the_library_does() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::Rotate(local("NOT_THERE"))));
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-rotated"));
    assert_eq!(arg(&b.ws, "version"), "1");
    assert!(is_rotated_value(&b.fake.value_of(&local("NOT_THERE")).expect("a value")));
}

// ---- delete ----

/// A secret saved through the form, its name in the list.
fn listed_secret(b: &mut Bench, name: &str) {
    open_new(&mut b.ws, name, "shared-value");
    go(&mut b.ws, SecretsAct::Save).expect("a job");
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-saved"));
    assert!(b.ws.workspace.lists_secret(name));
}

#[test]
fn a_secret_is_deleted_with_its_versions_and_its_name_leaves_the_lists_of_the_runners() {
    let mut b = looked();
    listed_secret(&mut b, "OLD_KEY");
    press(&mut b.ws, secrets(SecretsAct::Rotate(local("OLD_KEY"))));
    press(&mut b.ws, secrets(SecretsAct::AskDelete(local("OLD_KEY"))));
    let Sheet::Secrets(SecretSheet::DeleteSecret(plan)) = b.ws.sheet.clone() else { panic!("the question: {:?}", b.ws.sheet) };
    assert!(plan.last_of_name);
    assert_eq!(b.fake.count("delete_secret"), 0, "the question deletes nothing");
    let next = go(&mut b.ws, SecretsAct::DeleteSecret).expect("a job");
    assert!(next.save);
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-deleted"));
    assert_eq!(arg(&b.ws, "versions"), "2");
    assert_eq!(b.ws.sheet, Sheet::None);
    assert!(b.ws.secrets_ui.ticket.is_none());
    assert!(!names(&b.ws).contains(&"OLD_KEY".to_string()));
    assert!(b.ws.workspace.runners.secrets.iter().all(|s| s.name != "OLD_KEY"));
    assert_eq!(b.fake.value_of(&local("OLD_KEY")), None);
}

#[test]
fn when_the_library_does_not_delete_the_lists_of_the_runners_come_back() {
    let mut b = looked();
    listed_secret(&mut b, "KEPT_KEY");
    press(&mut b.ws, secrets(SecretsAct::AskDelete(local("KEPT_KEY"))));
    b.fake.fail_once("delete_secret", StoreError::Unreachable);
    let next = go(&mut b.ws, SecretsAct::DeleteSecret).expect("a job");
    assert!(!next.save);
    assert_eq!(notice(&b.ws), Some("azworkspace-store-err-unreachable"));
    assert!(b.ws.workspace.lists_secret("KEPT_KEY"), "the name is back");
    assert!(b.ws.secrets_ui.ticket.is_none());
    assert!(matches!(b.ws.sheet, Sheet::Secrets(SecretSheet::DeleteSecret(_))), "the question stays");
    assert!(b.fake.value_of(&local("KEPT_KEY")).is_some());
    // pressing again deletes
    go(&mut b.ws, SecretsAct::DeleteSecret).expect("a job");
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-deleted"));
    assert_eq!(b.fake.value_of(&local("KEPT_KEY")), None);
}

#[test]
fn a_secret_of_the_same_name_in_another_scope_keeps_the_name_in_the_lists_of_the_runners() {
    let mut b = looked();
    // SIGNING_KEY is in the scope "env production"; this one is in the whole organization
    open_new(&mut b.ws, "SIGNING_KEY", "org-wide");
    go(&mut b.ws, SecretsAct::Save).expect("a job");
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-saved"));
    assert!(b.ws.workspace.runners.secrets.iter().any(|s| s.name == "SIGNING_KEY"));
    let production = key("local", Scope::of(ScopeKind::Env, "production"), "SIGNING_KEY");
    press(&mut b.ws, secrets(SecretsAct::AskDelete(production.clone())));
    let Sheet::Secrets(SecretSheet::DeleteSecret(plan)) = b.ws.sheet.clone() else { panic!("the question") };
    assert!(!plan.last_of_name);
    go(&mut b.ws, SecretsAct::DeleteSecret).expect("a job");
    assert_eq!(notice(&b.ws), Some("azworkspace-kept-deleted"));
    assert!(b.ws.workspace.runners.secrets.iter().any(|s| s.name == "SIGNING_KEY"), "the other one still serves the runners");
    assert_eq!(b.fake.value_of(&production), None);
    assert_eq!(b.fake.value_of(&local("SIGNING_KEY")).as_deref(), Some("org-wide"));
}

#[test]
fn a_delete_that_was_already_started_is_not_started_twice() {
    let mut b = looked();
    press(&mut b.ws, secrets(SecretsAct::AskDelete(local("NPM_TOKEN"))));
    let mut first = Vec::new();
    reduce(&mut b.ws, SecretsAct::DeleteSecret, &mut first);
    assert_eq!(first.len(), 1);
    let mut second = Vec::new();
    reduce(&mut b.ws, SecretsAct::DeleteSecret, &mut second);
    assert!(second.is_empty());
}

// ---- what the typed texts do ----

#[test]
fn every_text_is_wiped_when_a_sheet_closes_or_another_opens() {
    let mut b = looked();
    open_new(&mut b.ws, "SOME_KEY", "do-not-keep-this-value");
    type_in(&mut b.ws, SecretField::StoreToken, "do-not-keep-this-token");
    assert!(!format!("{:?}", b.ws.drafts.secrets).contains("do-not-keep"), "the debug text hides tokens and values");
    b.ws.close_sheet();
    for field in [SecretField::Name, SecretField::Value, SecretField::StoreToken, SecretField::NewValue, SecretField::Target, SecretField::StoreName, SecretField::StoreAddress] {
        assert!(b.ws.drafts.secrets.get(field).is_empty(), "{field:?}");
    }
    open_new(&mut b.ws, "SOME_KEY", "another-value");
    press(&mut b.ws, secrets(SecretsAct::Sheet(SecretSheet::Connect)));
    assert!(b.ws.drafts.secrets.get(SecretField::Value).is_empty());
    assert!(b.ws.drafts.secrets.get(SecretField::Name).is_empty());
}

#[test]
fn a_field_keeps_one_more_than_the_cap_so_that_a_long_text_is_refused_and_not_cut() {
    let b = bench();
    let caps = b.ws.secret_caps();
    assert_eq!(draft_cap(&b.ws, SecretField::Value), caps.value_bytes + 1);
    assert_eq!(draft_cap(&b.ws, SecretField::NewValue), caps.value_bytes + 1);
    assert_eq!(draft_cap(&b.ws, SecretField::Name), caps.name_chars + 1);
    assert_eq!(draft_cap(&b.ws, SecretField::StoreName), caps.target_chars + 1);
    assert_eq!(draft_cap(&b.ws, SecretField::Target), caps.target_chars + 1);
    assert_eq!(draft_cap(&b.ws, SecretField::StoreToken), b.ws.limits.store_token_chars + 1);
    assert_eq!(draft_cap(&b.ws, SecretField::StoreAddress), b.ws.limits.store_address_chars + 1);
}

#[test]
fn enter_in_a_field_presses_the_button_of_its_form() {
    for field in [SecretField::StoreName, SecretField::StoreAddress, SecretField::StoreToken] {
        assert_eq!(enter(field), Some(Act::Secrets(SecretsAct::Connect)), "{field:?}");
    }
    for field in [SecretField::Name, SecretField::Target] {
        assert_eq!(enter(field), Some(Act::Secrets(SecretsAct::Save)), "{field:?}");
    }
    for field in [SecretField::Value, SecretField::NewValue] {
        assert_eq!(enter(field), None, "{field:?}: a value may have lines");
    }
}

// ---- what the work and the state say ----

#[test]
fn the_job_runs_on_a_worker_and_its_answer_comes_back_as_the_answer_of_the_secrets() {
    let mut b = bench();
    let mut out = Vec::new();
    reduce(&mut b.ws, SecretsAct::Reload, &mut out);
    assert_eq!(b.ws.running, 1);
    assert!(b.ws.busy.is_some());
    let [Effect::Job(job)] = out.as_slice() else { panic!("one job") };
    assert_eq!(job.name(), "secrets");
    let result = crate::ws_jobs::run((**job).clone(), &b.ws.limits);
    assert!(matches!(result, WsResult::Secrets(_)));
    let next = crate::ws_jobs::apply(&mut b.ws, result);
    assert!(!next.save);
    assert!(b.ws.secrets_ui.loaded);
}

#[test]
fn the_state_op_shows_the_stores_the_kept_secrets_and_what_is_open() {
    let mut b = looked();
    let state = |ws: &Ws| serde_json::from_str::<serde_json::Value>(&crate::ws_e2e::state_json(ws)).expect("the state is JSON");
    let first = state(&b.ws);
    assert_eq!(first["stores"]["loaded"], true);
    assert_eq!(first["stores"]["active"], "local");
    assert_eq!(first["stores"]["names"], serde_json::json!(["local", "team-turso"]));
    assert_eq!(first["stores"]["shown"], false);
    let kept = first["stores"]["kept"].as_array().expect("a list");
    assert_eq!(kept.len(), 3);
    assert!(kept[0].as_str().is_some_and(|text| text.starts_with("NPM_TOKEN ")), "{kept:?}");
    assert!(!first.to_string().contains("sample-value-of"), "no value is in the state");
    press(&mut b.ws, secrets(SecretsAct::Show(local("NPM_TOKEN"))));
    let second = state(&b.ws);
    assert_eq!(second["stores"]["shown"], true);
    assert_eq!(second["sheet"], "kept-shown");
    assert!(!second.to_string().contains("sample-value-of"), "no value is in the state");
}

#[test]
fn every_sheet_has_a_name_for_the_state_op() {
    let plan = azworkspace_core::secrets_flow::DeletePlan { key: local("X"), last_of_name: true };
    let sheets = [
        (SecretSheet::Connect, "store-connect"),
        (SecretSheet::New, "kept-new"),
        (SecretSheet::Shown, "kept-shown"),
        (SecretSheet::Edit, "kept-edit"),
        (SecretSheet::Rotate(local("X")), "kept-rotate"),
        (SecretSheet::DeleteSecret(plan), "kept-delete"),
        (SecretSheet::DeleteStore("x".to_string()), "store-delete"),
    ];
    for (sheet, expected) in sheets {
        assert_eq!(name(&sheet), expected);
    }
}

/// What azci says of a machine in a test.
type Said = Result<Standing, Refusal>;

fn member(secrets: Option<&[&str]>) -> Said {
    let secrets = secrets.map(|names| names.iter().map(ToString::to_string).collect());
    Ok(Standing::Member(azci::rights::Applied { rule: azci::rights::Rule { secrets, ..azci::rights::Rule::default() }, version: 3, me: "a".to_string(), keeper: String::new(), agent: false }))
}

fn refused(said: &Said, dir: &std::path::Path, runner: &str, name: &str) -> Option<String> {
    refusal(&|_| said.clone(), dir, runner, name)
}

#[test]
fn a_machine_of_the_network_gets_what_its_settings_name() {
    let dir = azul_storage::testing::TempDir::new("secrets-member");
    let asked = |said: &Said, name: &str| refused(said, dir.path(), "build-server", name);
    assert_eq!(asked(&member(None), "GH_TOKEN"), None, "azci.json and the approval on the machine decide");
    assert_eq!(asked(&member(Some(&["GH_TOKEN"])), "GH_TOKEN"), None);
    for (said, name) in [(member(Some(&["GH_TOKEN"])), "gh_token"), (member(Some(&["GH_TOKEN"])), "OTHER"), (member(Some(&[])), "GH_TOKEN"), (Err(Refusal::Unreadable(azci::refusal::Fault::Unknown)), "GH_TOKEN")] {
        assert!(asked(&said, name).is_some(), "{name}");
    }
    assert_eq!(refused(&member(Some(&[])), dir.path(), "local", "GH_TOKEN"), None, "azci asks for this computer itself");
}

#[test]
fn a_machine_outside_the_network_gets_no_secret_of_a_computer_with_a_workspace() {
    use azworkspace_core::admin_model;
    let dir = azul_storage::testing::TempDir::new("secrets-refusal");
    let (dir, limits) = (dir.path(), Limits::default());
    let alone: Said = Ok(Standing::NoNetwork);
    assert_eq!(refused(&alone, dir, "box", "PAGES_DEPLOY_KEY"), None, "no workspace yet");
    assert!(refused(&Ok(Standing::Stranger), dir, "box", "PAGES_DEPLOY_KEY").is_some_and(|why| why.contains("not in the network")));

    // the file of the workspace is gone, and the one of the list that it is shared by is there
    let shared = dir.join(azworkspace_core::team_file::FILE);
    std::fs::write(&shared, "{}").expect("a file");
    assert!(refused(&alone, dir, "box", "PAGES_DEPLOY_KEY").is_some());
    std::fs::remove_file(&shared).expect("gone");

    let mut workspace = sample_with_runners();
    for names in [workspace.runners.secrets.clone(), Vec::new()] {
        workspace.runners.secrets = names;
        admin_model::save(dir, &workspace, &limits).expect("saved");
        for name in ["PAGES_DEPLOY_KEY", "NOT_LISTED"] {
            assert!(refused(&alone, dir, "box", name).is_some_and(|why| why.contains("in no network")), "a name that is taken out of the list opens nothing");
        }
    }

    // a damaged file: refused each time, and the window still finds it
    let file = admin_model::path_in(dir);
    std::fs::write(&file, "{ damaged").expect("a damaged file");
    for call in 0..3 {
        assert!(refused(&alone, dir, "box", "NOT_LISTED").is_some_and(|why| why.contains("cannot be read")), "call {call}");
        assert_eq!(std::fs::read_to_string(&file).expect("still there"), "{ damaged");
    }
    // the window put it aside and nothing was saved since: still nobody knows the names
    assert!(admin_model::load(dir, &limits).expect("an empty one").notice.is_some());
    assert!(refused(&alone, dir, "box", "NOT_LISTED").is_some_and(|why| why.contains("cannot be read")));
}
