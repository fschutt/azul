use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    admin_model::{sample, ServerRole, Workspace},
    groups::day_of,
    limits::Limits,
    networks_sample::SAMPLE_SECONDS,
};

use super::*;
use crate::{
    has_id,
    ws::{Field, Services},
    ws_actions::{self, Act},
    ws_databases::DatabaseField,
    ws_guide::Step,
    ws_nav::Section,
};

fn app() -> RefAny {
    RefAny::new(())
}

/// A window on `workspace`; nothing is written.
fn manager(workspace: Workspace) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    m.ws = ws;
    m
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

fn type_in(ws: &mut Ws, name: &str, address: &str) {
    ws.keep_draft(&Field::Databases(DatabaseField::Name), name);
    ws.keep_draft(&Field::Databases(DatabaseField::Address), address);
}

#[test]
fn the_page_without_a_database_is_the_guides_row() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    assert_eq!(m.ws.view(), View::Databases);
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-page-databases", "workspace-databases-empty", "workspace-databases-start"], &["workspace-databases", "workspace-database-add"]);
    let said = said_on(&dom);
    assert!(said.contains("Set up your first database"), "{said}");
}

#[test]
fn the_guides_step_opens_the_page_and_the_form() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    let _effects = ws_actions::reduce(&mut m.ws, Act::Start(Step::Database));
    assert_eq!(m.ws.section, Section::Databases);
    assert!(matches!(m.ws.sheet, Sheet::Databases(DatabaseSheet::Add)));
    let (title, dom) = sheet(&m.ws, &app(), &DatabaseSheet::Add);
    assert_eq!(title, "azworkspace-databases-add");
    assert_ids(&dom, &["workspace-database-name", "workspace-database-address", "workspace-database-add-go", "workspace-sheet-cancel"], &["workspace-sheet-notice"]);
}

#[test]
fn a_database_typed_into_the_form_is_a_row_of_the_page_and_can_be_removed() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "Blog", "mysql://db.example.net:3306/blog");
    assert_eq!(m.ws.draft(&Field::Databases(DatabaseField::Name)), "Blog");
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    assert!(matches!(m.ws.sheet, Sheet::None));
    assert!(out.iter().any(|effect| matches!(effect, Effect::Save)));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-databases", "workspace-database-row-0", "workspace-database-remove-0", "workspace-database-add"], &["workspace-databases-empty", "workspace-database-row-1"]);
    let said = said_on(&dom);
    assert!(said.contains("Blog") && said.contains("MySQL, db.example.net:3306"), "{said}");

    let id = m.ws.workspace.databases.list[0].id.clone();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Remove { id: id.clone() }), &mut out);
    assert!(matches!(&m.ws.sheet, Sheet::Databases(DatabaseSheet::Remove { id: open }) if *open == id));
    let (title, ask) = sheet(&m.ws, &app(), &DatabaseSheet::Remove { id: id.clone() });
    assert_eq!(title, "azworkspace-databases-remove");
    assert_ids(&ask, &["workspace-database-remove-go", "workspace-sheet-cancel"], &[]);
    assert!(said_on(&ask).contains("Blog"));
    reduce(&mut m.ws, DatabasesAct::Remove(id), &mut out);
    assert!(m.ws.workspace.databases.list.is_empty());
    assert!(matches!(m.ws.sheet, Sheet::None));
    assert_ids(&page(&m, &app()), &["workspace-databases-empty"], &["workspace-database-row-0"]);
}

#[test]
fn an_address_with_a_password_is_refused_in_the_form_and_nothing_is_kept() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "Blog", "mysql://blog:hunter2@db.example.net/blog");
    reduce(&mut m.ws, DatabasesAct::Enter, &mut out);
    assert!(matches!(m.ws.sheet, Sheet::Databases(DatabaseSheet::Add)), "the form stays open");
    assert!(m.ws.workspace.databases.list.is_empty());
    assert!(!out.iter().any(|effect| matches!(effect, Effect::Save)));
    let (_title, dom) = sheet(&m.ws, &app(), &DatabaseSheet::Add);
    assert_ids(&dom, &["workspace-sheet-notice"], &[]);
    assert_eq!(m.ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-databases-address-secret"));
}

#[test]
fn the_guides_runner_step_opens_the_runners_and_the_form_of_a_server_that_is_a_runner() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    let _effects = ws_actions::reduce(&mut m.ws, Act::Start(Step::Runner));
    assert_eq!(m.ws.section, Section::Runners);
    assert!(matches!(m.ws.sheet, Sheet::AddServer));
    assert_eq!(m.ws.drafts.server_role, Some(ServerRole::Runner));
}
