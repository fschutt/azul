use std::{path::PathBuf, sync::Arc};

use azul_appkit::l10n::set_locale;
use azworkspace_core::{
    limits::Limits,
    runners_sample::sample_with_runners,
    secret_stores::{Scope, ScopeKind, SecretKey, StoreKind, Zeroizing},
    secret_stores_fake::{FakeCheck, FakeStores},
    secrets_flow::Shown,
    words::Words,
};

use super::*;
use crate::{has_id, ws::Services, ws_e2e::press, ws_secrets::SecretServices};

fn app() -> RefAny {
    RefAny::new(())
}

fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.services.secrets = SecretServices { stores: Arc::new(FakeStores::sample()), check: Arc::new(FakeCheck::allow()), system: None, keeper: None };
    press(&mut ws, Act::Secrets(SecretsAct::Reload));
    ws
}

fn key(name: &str) -> SecretKey {
    SecretKey { store: "local".to_string(), scope: Scope::org(), name: name.to_string() }
}

fn plan(last_of_name: bool, runners: &[&str]) -> DeletePlan {
    DeletePlan { key: key("NPM_TOKEN"), last_of_name, runners: runners.iter().map(|r| (*r).to_string()).collect() }
}

fn shown(version: u64, value: &str) -> Shown {
    Shown { key: key("NPM_TOKEN"), version, value: Zeroizing::new(value.to_string()) }
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    for child in dom.children.as_slice() {
        texts(child, out);
    }
}

fn said_on(dom: &Dom) -> String {
    let mut all = Vec::new();
    texts(dom, &mut all);
    all.join("\n")
}

fn assert_ids(dom: &Dom, present: &[&str], absent: &[&str]) {
    for id in present {
        assert!(has_id(dom, id), "{id} is on the sheet");
    }
    for id in absent {
        assert!(!has_id(dom, id), "{id} is not on the sheet");
    }
}

/// Every sheet there is, on a window that has a value on the screen.
fn every_sheet(ws: &mut Ws) -> Vec<SecretSheet> {
    ws.secrets_ui.shown = Some(shown(1, "sample-value-of-NPM_TOKEN"));
    vec![
        SecretSheet::Connect,
        SecretSheet::New,
        SecretSheet::Shown,
        SecretSheet::Edit,
        SecretSheet::Rotate(key("NPM_TOKEN")),
        SecretSheet::DeleteSecret(plan(true, &["Build runner 1", "Build runner 2"])),
        SecretSheet::DeleteSecret(plan(false, &[])),
        SecretSheet::DeleteStore("team-turso".to_string()),
    ]
}

// ---- the titles and the words ----

#[test]
fn every_sheet_builds_with_a_title_that_has_words_in_both_languages() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let sheets = every_sheet(&mut ws);
    for one in &sheets {
        let (title, _dom) = sheet(&ws, &app(), one);
        assert!(title.starts_with("azworkspace-store-sheet-") || title.starts_with("azworkspace-kept-sheet-"), "{one:?}");
        let english = azul_appkit::l10n::t(title);
        assert_ne!(english, title, "{one:?}: the title has no English words");
        let _language = set_locale("de-DE");
        let german = azul_appkit::l10n::t(title);
        assert_ne!(german, title, "{one:?}: the title has no German words");
        assert_ne!(german, english, "{one:?}: the German title is the English one");
        let _back = set_locale("en-US");
    }
}

#[test]
fn no_sheet_shows_a_key_instead_of_words_in_english_or_german() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.notice = Some(Words::new("azworkspace-store-err-missing-key").arg("item", "azlin-store-team-turso"));
    let sheets = every_sheet(&mut ws);
    for locale in ["en-US", "de-DE"] {
        let _language = set_locale(locale);
        for one in &sheets {
            let (_title, dom) = sheet(&ws, &app(), one);
            let said = said_on(&dom);
            assert!(!said.contains("azworkspace-"), "{locale} {one:?}: {said}");
            assert!(!said.is_empty(), "{locale} {one:?}");
        }
    }
    let _back = set_locale("en-US");
}

#[test]
fn a_refusal_of_the_library_is_shown_inside_the_sheet_that_is_open() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let sheets = every_sheet(&mut ws);
    for one in &sheets {
        let (_title, quiet) = sheet(&ws, &app(), one);
        assert!(!has_id(&quiet, "workspace-sheet-notice"), "{one:?}");
    }
    ws.notice = Some(Words::new("azworkspace-store-err-read-only"));
    for one in &sheets {
        let (_title, dom) = sheet(&ws, &app(), one);
        assert!(has_id(&dom, "workspace-sheet-notice"), "{one:?}");
        assert!(said_on(&dom).contains("only read"), "{one:?}: {}", said_on(&dom));
    }
}

// ---- connect a store ----

#[test]
fn the_connect_form_has_the_kinds_and_the_fields_and_the_howto_of_the_chosen_kind() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let caps = ws.secret_caps();
    let (_title, turso) = sheet(&ws, &app(), &SecretSheet::Connect);
    assert_ids(&turso, &["workspace-store-kind-libsql", "workspace-store-kind-vault", "workspace-store-kind-azlin", "workspace-store-name", "workspace-store-address", "workspace-store-token", "workspace-store-connect", "workspace-sheet-cancel"], &[]);
    let said = said_on(&turso);
    assert!(said.contains("Turso dashboard"), "{said}");
    assert!(said.contains("An account token is not accepted."), "{said}");
    assert!(said.contains(&format!("at most {} characters", caps.target_chars)), "the rule for the name has the number of the library: {said}");
    ws.secrets_ui.kind = StoreKind::Vault;
    let (_title, vault) = sheet(&ws, &app(), &SecretSheet::Connect);
    assert!(has_id(&vault, "workspace-store-token"));
    assert!(said_on(&vault).contains("KV store"), "{}", said_on(&vault));
    ws.secrets_ui.kind = StoreKind::Azlin;
    let (_title, file) = sheet(&ws, &app(), &SecretSheet::Connect);
    assert_ids(&file, &["workspace-store-name", "workspace-store-address", "workspace-store-connect"], &["workspace-store-token"]);
    assert!(said_on(&file).contains("usual file"), "{}", said_on(&file));
}

// ---- a new secret ----

#[test]
fn the_new_secret_form_names_the_store_the_rule_of_the_name_and_the_four_scopes() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let caps = ws.secret_caps();
    let (_title, dom) = sheet(&ws, &app(), &SecretSheet::New);
    assert_ids(
        &dom,
        &["workspace-kept-name", "workspace-kept-scope-org", "workspace-kept-scope-repo", "workspace-kept-scope-env", "workspace-kept-scope-runner", "workspace-kept-value-field", "workspace-kept-random", "workspace-kept-save", "workspace-sheet-cancel"],
        &["workspace-kept-target", "workspace-kept-runner-0"],
    );
    let said = said_on(&dom);
    assert!(said.contains("Kept in local"), "the active store is named: {said}");
    assert!(said.contains(&format!("at most {} characters", caps.name_chars)), "{said}");
    assert!(said.contains("At most") && said.contains("bytes"), "{said}");
}

#[test]
fn a_scope_that_names_something_has_a_field_for_it_and_a_runner_scope_lists_the_runners() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let caps = ws.secret_caps();
    for (scope, hint) in [(ScopeKind::Repo, "owner/name"), (ScopeKind::Env, "production")] {
        ws.secrets_ui.scope = scope;
        let (_title, dom) = sheet(&ws, &app(), &SecretSheet::New);
        assert_ids(&dom, &["workspace-kept-target"], &["workspace-kept-runner-0"]);
        let said = said_on(&dom);
        assert!(said.contains(hint), "{scope:?}: {said}");
        assert!(said.contains(&format!("at most {} characters", caps.target_chars)), "{scope:?}: {said}");
    }
    ws.secrets_ui.scope = ScopeKind::Runner;
    // the name AzCI goes by on the server, not the name of the server: a job on it is matched with this one
    assert_eq!(ws.workspace.runner_targets()[1], ("Build runner 2".to_string(), "build-runner-2".to_string()));
    ws.drafts.secrets.set(SecretField::Target, "build-runner-2");
    let (_title, dom) = sheet(&ws, &app(), &SecretSheet::New);
    assert_ids(&dom, &["workspace-kept-target", "workspace-kept-runner-local", "workspace-kept-runner-0", "workspace-kept-runner-1", "workspace-kept-runner-2"], &["workspace-kept-runner-3"]);
    let said = said_on(&dom);
    for runner in ["Build runner 1", "Build runner 2", "Test runner"] {
        assert!(said.contains(runner), "{runner}: {said}");
    }
    ws.secrets_ui.scope = ScopeKind::Org;
    let (_title, org) = sheet(&ws, &app(), &SecretSheet::New);
    assert!(!has_id(&org, "workspace-kept-target"), "the whole organization needs no name");
}

// ---- a value on the screen ----

#[test]
fn a_shown_value_is_on_the_sheet_with_its_secret_its_version_and_a_button_that_hides_it() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.secrets_ui.shown = Some(shown(3, "line one\nline two"));
    let (_title, dom) = sheet(&ws, &app(), &SecretSheet::Shown);
    assert_ids(&dom, &["workspace-kept-value-shown", "workspace-kept-hide"], &["workspace-kept-new-value-field"]);
    let said = said_on(&dom);
    for part in ["NPM_TOKEN", "Version 3", "line one", "line two"] {
        assert!(said.contains(part), "{part}: {said}");
    }
}

#[test]
fn a_value_that_is_off_the_screen_says_so_and_the_sheet_only_closes() {
    let _words = crate::l10n::in_english();
    let ws = window();
    assert!(ws.secrets_ui.shown.is_none());
    for one in [SecretSheet::Shown, SecretSheet::Edit] {
        let (_title, dom) = sheet(&ws, &app(), &one);
        assert_ids(&dom, &["workspace-sheet-close"], &["workspace-kept-value-shown", "workspace-kept-edit-save", "workspace-kept-new-value-field", "workspace-kept-hide"]);
        assert!(said_on(&dom).contains("not on the screen any more"), "{one:?}");
    }
}

#[test]
fn an_edit_shows_the_current_value_and_a_field_for_the_new_one() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.secrets_ui.shown = Some(shown(2, "old-value-text"));
    let (_title, dom) = sheet(&ws, &app(), &SecretSheet::Edit);
    assert_ids(&dom, &["workspace-kept-value-shown", "workspace-kept-new-value-field", "workspace-kept-edit-save"], &["workspace-kept-reload"]);
    let said = said_on(&dom);
    assert!(said.contains("old-value-text") && said.contains("Version 2"), "{said}");
    assert!(!said.contains("not shown on this computer"), "{said}");
    // somebody changed the secret: a button to reload appears
    ws.secrets_ui.conflict = Some(3);
    let (_title, conflict) = sheet(&ws, &app(), &SecretSheet::Edit);
    assert_ids(&conflict, &["workspace-kept-reload", "workspace-kept-edit-save"], &[]);
}

#[test]
fn an_edit_without_the_old_value_says_that_it_is_not_shown_and_still_saves_against_the_version() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.secrets_ui.shown = Some(shown(4, ""));
    let (_title, dom) = sheet(&ws, &app(), &SecretSheet::Edit);
    assert_ids(&dom, &["workspace-kept-new-value-field", "workspace-kept-edit-save"], &["workspace-kept-value-shown"]);
    let said = said_on(&dom);
    assert!(said.contains("not shown on this computer") && said.contains("Version 4"), "{said}");
}

// ---- a new value, a delete ----

#[test]
fn the_question_before_a_new_value_names_the_secret_and_has_one_button_that_does_it() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let (_title, dom) = sheet(&ws, &app(), &SecretSheet::Rotate(key("NPM_TOKEN")));
    assert_ids(&dom, &["workspace-kept-rotate-go", "workspace-sheet-cancel"], &["workspace-kept-value-field"]);
    let said = said_on(&dom);
    assert!(said.contains("Create new value for NPM_TOKEN?") && said.contains("a random value"), "{said}");
}

#[test]
fn the_question_before_a_delete_names_the_runners_that_lose_the_name_or_the_scope_that_keeps_it() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let (_title, last) = sheet(&ws, &app(), &SecretSheet::DeleteSecret(plan(true, &["Build runner 1", "Build runner 2"])));
    assert_ids(&last, &["workspace-kept-delete-go", "workspace-sheet-cancel"], &[]);
    let said = said_on(&last);
    assert!(said.contains("Delete NPM_TOKEN from local?") && said.contains("can't be undone"), "{said}");
    assert!(said.contains("Build runner 1, Build runner 2"), "{said}");
    assert!(!said.contains("another scope"), "{said}");
    let (_title, other) = sheet(&ws, &app(), &SecretSheet::DeleteSecret(plan(false, &[])));
    let said = said_on(&other);
    assert!(said.contains("another scope stays") && !said.contains("may see it now"), "{said}");
    let (_title, alone) = sheet(&ws, &app(), &SecretSheet::DeleteSecret(plan(true, &[])));
    let said = said_on(&alone);
    assert!(!said.contains("may see it now") && !said.contains("another scope"), "{said}");
}

#[test]
fn the_question_before_a_store_is_forgotten_says_that_nothing_is_deleted_at_the_service() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let (_title, dom) = sheet(&ws, &app(), &SecretSheet::DeleteStore("team-turso".to_string()));
    assert_ids(&dom, &["workspace-store-delete-go", "workspace-sheet-cancel"], &[]);
    let said = said_on(&dom);
    assert!(said.contains("Forget team-turso?") && said.contains("The secrets stay at the service."), "{said}");
}

// ---- what the sheets never hold ----

#[test]
fn a_value_of_the_screen_is_in_no_sheet_but_the_two_that_show_it() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let sheets = every_sheet(&mut ws);
    for one in &sheets {
        let (_title, dom) = sheet(&ws, &app(), one);
        let holds = said_on(&dom).contains("sample-value-of-NPM_TOKEN");
        assert_eq!(holds, matches!(one, SecretSheet::Shown | SecretSheet::Edit), "{one:?}");
    }
}
