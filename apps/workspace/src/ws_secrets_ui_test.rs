use std::{path::PathBuf, sync::Arc};

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    limits::Limits,
    runners::RunnersCtx,
    runners_sample::sample_with_runners,
    secret_stores::StoreKind,
    secret_stores_fake::{FakeCheck, FakeStores, NoCheck},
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
    ws.services.secrets = SecretServices { stores: fake.clone(), check: Arc::new(FakeCheck::allow()), keeper: None };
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
fn before_the_first_look_the_page_has_the_two_buttons_and_says_that_nothing_is_read() {
    let _words = crate::l10n::in_english();
    let (m, _fake) = manager(false);
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-page-stores", "workspace-store-add", "workspace-store-reload", "workspace-stores-not-loaded"], &["workspace-store-row-0", "workspace-kept-add", "workspace-kept-row-0"]);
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
    assert!(said.contains("Secrets in team-turso"), "{said}");
    assert!(said.contains("REGISTRY_TOKEN") && said.contains("CHAT_WEBHOOK"), "{said}");
}

#[test]
fn the_kept_secrets_are_rows_with_four_buttons_and_never_a_value() {
    let _words = crate::l10n::in_english();
    let (m, _fake) = manager(true);
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-kept-add"], &["workspace-kept-empty", "workspace-kept-problem", "workspace-stores-keyring"]);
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
fn a_secret_says_which_runners_may_see_its_name_and_the_others_say_that_none_does() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(true);
    let (actor, today) = (m.ws.actor(), m.ws.today());
    let runner = m.ws.workspace.runner_servers().first().map(|s| s.id.clone()).expect("a runner");
    let c = RunnersCtx { actor: &actor, today, limits: &m.ws.limits };
    let added = m.ws.workspace.add_secret(&c, "PAGES_DEPLOY_KEY").expect("a name");
    m.ws.workspace.set_secret_access(&c, &runner, &added.id, true).expect("access");
    let said = said_on(&page(&m, &app()));
    assert_eq!(said.matches("Seen by: Build runner 1").count(), 1, "{said}");
    assert_eq!(said.matches("No runner sees it.").count(), 2, "{said}");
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
    assert_ids(&dom, &["workspace-kept-empty", "workspace-kept-add"], &["workspace-kept-row-0"]);
}

#[test]
fn a_list_that_could_not_be_read_shows_the_words_of_the_library_and_no_empty_line() {
    let _words = crate::l10n::in_english();
    let (mut m, fake) = manager(true);
    press(&mut m.ws, Act::Secrets(SecretsAct::Switch("team-turso".to_string())));
    fake.lose_key("team-turso");
    press(&mut m.ws, Act::Secrets(SecretsAct::Reload));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-kept-problem", "workspace-kept-add"], &["workspace-kept-empty", "workspace-kept-row-0"]);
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
    assert_ids(&dom, &["workspace-stores-keyring"], &["workspace-kept-add", "workspace-kept-row-0", "workspace-kept-empty"]);
    let said = said_on(&dom);
    for system in ["macOS", "Windows", "Linux"] {
        assert!(said.contains(system), "{system}: {said}");
    }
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
    let ben = m.ws.workspace.people.iter().find(|p| p.local_part == "ben").map(azworkspace_core::admin_model::Person::address).expect("a member");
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
fn where_the_check_cannot_be_asked_the_row_still_has_its_show_and_edit_buttons() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake) = manager(true);
    m.ws.services.secrets.check = Arc::new(NoCheck);
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-kept-show-0", "workspace-kept-edit-0"], &[]);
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
