use std::{path::PathBuf, sync::Arc};

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    limits::Limits,
    runners_sample::sample_with_runners,
    secret_stores::StoreKind,
    secret_stores_fake::{FakeCheck, FakeStores},
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_e2e::press,
    ws_secrets::{SecretField, SecretServices},
};

fn app() -> RefAny {
    RefAny::new(())
}

/// A window with the sample stores, whose first look was made when `looked` is set.
fn manager(looked: bool) -> (Manager, Arc<FakeStores>) {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let fake = Arc::new(FakeStores::sample());
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.services.secrets = SecretServices { stores: fake.clone(), check: Arc::new(FakeCheck::allow()), system: None, keeper: None };
    if looked {
        press(&mut ws, Act::Secrets(SecretsAct::Reload));
    }
    m.ws = ws;
    (m, fake)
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
        assert!(has_id(dom, id), "{id} is on the page");
    }
    for id in absent {
        assert!(!has_id(dom, id), "{id} is not on the page");
    }
}

#[test]
fn before_the_first_look_the_page_has_the_names_and_says_that_nothing_is_read() {
    let _words = crate::l10n::in_english();
    let (m, _fake) = manager(false);
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-page-secrets", "workspace-secret-row-0", "workspace-store-add", "workspace-store-reload", "workspace-stores-not-loaded"], &["workspace-secrets-open", "workspace-secret-fill-0", "workspace-store-row-0", "workspace-kept-add", "workspace-kept-row-0"]);
}

#[test]
fn the_stores_are_rows_with_the_buttons_that_fit_them() {
    let _words = crate::l10n::in_english();
    let (m, _fake) = manager(true);
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-store-row-0", "workspace-store-row-1", "workspace-store-forget-0", "workspace-store-forget-1", "workspace-store-use-1", "workspace-store-test-1"], &["workspace-store-row-2", "workspace-store-use-0", "workspace-store-test-0"]);
    let said = said_on(&dom);
    assert!(said.contains("team-turso") && said.contains("https://team-ci-example.turso.io"), "{said}");
    assert_eq!(said.matches("In use").count(), 1, "one store is in use: {said}");
}

#[test]
fn the_store_in_use_changes_with_the_switch_and_its_secrets_follow() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(true);
    press(&mut m.ws, Act::Secrets(SecretsAct::Switch("team-turso".to_string())));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-store-use-0", "workspace-kept-row-0", "workspace-kept-row-1"], &["workspace-store-use-1", "workspace-kept-row-2"]);
    let said = said_on(&dom);
    assert!(said.contains("REGISTRY_TOKEN") && said.contains("CHAT_WEBHOOK"), "{said}");
}

#[test]
fn the_kept_secrets_are_rows_with_four_buttons_and_never_a_value() {
    let _words = crate::l10n::in_english();
    let (m, _fake) = manager(true);
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-kept-add"], &["workspace-secrets-empty", "workspace-kept-problem", "workspace-stores-keyring"]);
    for i in 0..3 {
        for part in ["row", "show", "edit", "rotate", "delete"] {
            let id = format!("workspace-kept-{part}-{i}");
            assert!(has_id(&dom, &id), "{id}");
        }
    }
    let said = said_on(&dom);
    for name in ["NPM_TOKEN", "PAGES_DEPLOY_KEY", "SIGNING_KEY"] {
        assert!(said.contains(name), "{name}: {said}");
    }
    assert!(!said.contains("sample-value-of"), "no value is on the page: {said}");
    assert!(said.contains("Version 1"), "{said}");
}

#[test]
fn a_secret_says_which_runners_have_it_in_their_settings() {
    use azworkspace_core::mesh::MeshBackend;
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(true);
    assert_eq!(said_on(&page(&m, &app())).matches("Seen by").count(), 0);
    m.ws.mesh_ui.rules = azworkspace_core::mesh_fake::FakeMesh::sample(1_800_000_000).rules().expect("asked");
    let said = said_on(&page(&m, &app()));
    assert_eq!(said.matches("Seen by: build-server").count(), 1, "{said}");
}

#[test]
fn an_empty_store_says_so_and_still_has_the_button_for_a_new_secret() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(true);
    // a second local file with nothing in it
    press(&mut m.ws, Act::Secrets(SecretsAct::Sheet(SecretSheet::Connect)));
    press(&mut m.ws, Act::Secrets(SecretsAct::PickKind(StoreKind::Azlin)));
    m.ws.drafts.secrets.set(SecretField::StoreName, "empty-file");
    m.ws.drafts.secrets.set(SecretField::StoreAddress, "/azworkspace-test-empty.db");
    press(&mut m.ws, Act::Secrets(SecretsAct::Connect));
    press(&mut m.ws, Act::Secrets(SecretsAct::Switch("empty-file".to_string())));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-secrets-open", "workspace-kept-add"], &["workspace-kept-row-0", "workspace-secrets-empty"]);
}

#[test]
fn a_list_that_could_not_be_read_shows_the_words_of_the_library_and_no_empty_line() {
    let _words = crate::l10n::in_english();
    let (mut m, fake) = manager(true);
    press(&mut m.ws, Act::Secrets(SecretsAct::Switch("team-turso".to_string())));
    fake.lose_key("team-turso");
    press(&mut m.ws, Act::Secrets(SecretsAct::Reload));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-kept-problem", "workspace-kept-add"], &["workspace-secrets-empty", "workspace-secret-fill-0", "workspace-kept-row-0"]);
    let said = said_on(&dom);
    assert!(said.contains("azlin-store-team-turso"), "the item that is missing is named: {said}");
}

#[test]
fn a_computer_without_a_keyring_shows_the_words_and_no_list_of_secrets() {
    let _words = crate::l10n::in_english();
    let (mut m, fake) = manager(false);
    fake.set_keyring(false);
    press(&mut m.ws, Act::Secrets(SecretsAct::Reload));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-stores-keyring"], &["workspace-kept-add", "workspace-kept-row-0", "workspace-secret-fill-0"]);
    let said = said_on(&dom);
    assert!(said.contains("The keychain of this computer is not available"), "{said}");
}

#[test]
fn a_build_without_the_library_says_so_on_the_page() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(false);
    m.ws.services.secrets = SecretServices::real();
    press(&mut m.ws, Act::Secrets(SecretsAct::Reload));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-stores-keyring", "workspace-store-add"], &["workspace-kept-add"]);
}

#[test]
fn a_member_sees_the_stores_and_the_names_but_no_button_that_changes_or_shows_anything() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(true);
    let ben = m.ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "ben")).map(|p| p.id.clone()).expect("a member");
    m.ws.groups_ui.actor = Some(ben);
    let dom = page(&m, &app());
    assert_ids(
        &dom,
        &["workspace-stores-not-allowed", "workspace-store-row-0", "workspace-store-row-1", "workspace-kept-row-0"],
        &["workspace-kept-add", "workspace-store-use-1", "workspace-store-test-1", "workspace-store-forget-1", "workspace-kept-show-0", "workspace-kept-edit-0", "workspace-kept-rotate-0", "workspace-kept-delete-0"],
    );
    // the add button is there, but cannot be pressed: its press says why
    assert!(has_id(&dom, "workspace-store-add"));
}

#[test]
fn what_a_token_may_do_is_said_once_it_was_tested() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(true);
    assert_eq!(said_on(&page(&m, &app())).matches("Read and write").count(), 0);
    press(&mut m.ws, Act::Secrets(SecretsAct::CheckStore("team-turso".to_string())));
    let after = said_on(&page(&m, &app()));
    assert_eq!(after.matches("Read and write").count(), 1, "{after}");
}

#[test]
fn the_ids_of_a_row_are_its_position_in_its_list() {
    assert_eq!(row_id("store", "use", 3), "workspace-store-use-3");
    assert_eq!(row_id("kept", "row", 0), "workspace-kept-row-0");
}

#[test]
fn a_secret_row_says_the_line_that_hands_it_to_a_job() {
    let _words = crate::l10n::in_english();
    let (m, _fake) = manager(true);
    let said = said_on(&page(&m, &app()));
    assert!(said.contains("azci run --secret NPM_TOKEN"), "{said}");
}

/// Each name stands once: without a value on top, with one among the secrets.
#[test]
fn a_name_without_a_value_stands_on_top_until_it_has_one() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(true);
    let open: Vec<String> = without_value(&m.ws).iter().map(|name| name.name.clone()).collect();
    assert!(open.contains(&"REGISTRY_TOKEN".to_string()) && !open.contains(&"PAGES_DEPLOY_KEY".to_string()), "{open:?}");
    let last = format!("workspace-secret-row-{}", open.len());
    assert_ids(&page(&m, &app()), &["workspace-secrets-open", "workspace-secret-fill-0", "workspace-secret-rename-0", "workspace-secret-remove-0"], &[&last]);
    press(&mut m.ws, Act::Secrets(SecretsAct::Fill("REGISTRY_TOKEN".to_string())));
    assert_eq!((m.ws.sheet.clone(), m.ws.drafts.secrets.name.as_str()), (crate::ws::Sheet::Secrets(SecretSheet::New), "REGISTRY_TOKEN"));
    m.ws.drafts.secrets.set(SecretField::Value, "sample-value-of-the-test");
    press(&mut m.ws, Act::Secrets(SecretsAct::Save));
    assert_eq!(without_value(&m.ws).len(), open.len() - 1);
    assert_eq!(m.ws.workspace.runners.secrets.iter().filter(|name| name.name == "REGISTRY_TOKEN").count(), 1);
    assert_eq!(said_on(&page(&m, &app())).matches("REGISTRY_TOKEN").count(), 2, "the name, and the line for a job");
}

#[test]
fn whoever_may_not_change_secrets_sees_the_names_and_no_button_for_them() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(true);
    m.ws.groups_ui.actor = m.ws.workspace.people.iter().find(|person| person.name.starts_with("Clara")).map(|person| person.id.clone());
    assert_ids(&page(&m, &app()), &["workspace-secret-row-0", "workspace-stores-not-allowed"], &["workspace-secret-fill-0", "workspace-secret-rename-0", "workspace-secret-remove-0", "workspace-kept-show-0"]);
    press(&mut m.ws, Act::Secrets(SecretsAct::Fill("REGISTRY_TOKEN".to_string())));
    assert_eq!(m.ws.sheet, crate::ws::Sheet::None);
}
