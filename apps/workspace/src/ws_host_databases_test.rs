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

fn run_jobs(ws: &mut Ws, out: &mut Vec<Effect>) {
    let mut jobs: Vec<WsJob> = out
        .drain(..)
        .filter_map(|effect| match effect {
            Effect::Job(job) => Some(*job),
            _ => None,
        })
        .collect();
    while !jobs.is_empty() {
        let batch = std::mem::take(&mut jobs);
        for job in batch {
            let answer = crate::ws_jobs::run(job, &ws.limits);
            let next = crate::ws_jobs::apply(ws, answer);
            jobs.extend(next.jobs);
        }
    }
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
    assert_ids(
        &dom,
        &[
            "workspace-database-name",
            "workspace-database-address",
            "workspace-database-user",
            "workspace-database-password",
            "workspace-database-save",
            "workspace-sheet-cancel",
        ],
        &["workspace-sheet-notice"],
    );
}

/// The form of the first database is sent with typed texts: the password reaches the servers, a row stands on the page, and neither the
/// file of the workspace nor the window holds the password. Then it is disconnected through its question, and removed.
#[test]
fn a_typed_database_is_a_row_and_goes_again_through_its_questions() {
    let _words = crate::l10n::in_english();
    let mut m = manager(azworkspace_core::networks_sample::sample_with_networks());
    m.ws.open_section(Section::Databases);
    let press = |ws: &mut Ws, act: Act| {
        let mut out = ws_actions::reduce(ws, act);
        run_jobs(ws, &mut out);
    };
    press(&mut m.ws, Act::Databases(DatabasesAct::Sheet(DatabaseSheet::Add)));
    for (field, text) in [(DatabaseField::Name, "Blog"), (DatabaseField::Address, "db.example.net:3306"), (DatabaseField::Database, "blog"), (DatabaseField::User, "blog"), (DatabaseField::Password, "super-secret-99")] {
        m.ws.keep_draft(&Field::Databases(field), text);
    }
    press(&mut m.ws, Act::Databases(DatabasesAct::Site("www.example.org".to_string())));
    press(&mut m.ws, Act::Databases(DatabasesAct::Submit));
    assert!(matches!(m.ws.sheet, Sheet::None), "{:?} {:?}", m.ws.sheet, m.ws.notice);
    assert!(m.ws.draft(&Field::Databases(DatabaseField::Password)).is_empty());
    assert!(!serde_json::to_string(&m.ws.workspace).unwrap().contains("super-secret-99"));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-databases", "workspace-database-row-0", "workspace-database-binding-0-0", "workspace-database-add"], &["workspace-databases-empty", "workspace-database-row-1"]);
    let said = said_on(&dom);
    assert!(said.contains("Blog") && said.contains("MySQL, db.example.net:3306") && said.contains("pages-vm-2"), "{said}");

    let id = m.ws.workspace.databases.list[0].id.clone();
    let disconnect = Act::Databases(DatabasesAct::Disconnect { id: id.clone(), host: "www.example.org".to_string() });
    press(&mut m.ws, Act::Ask(Box::new(disconnect.clone())));
    assert!(matches!(m.ws.sheet, Sheet::Question(_)) && m.ws.workspace.databases.list[0].bindings.len() == 1, "the question comes first");
    let (_, words, _) = crate::ws_question::words(&m.ws, &disconnect);
    assert_eq!((words.key.as_str(), words.get("name")), ("azworkspace-ask-database", Some("Blog")));
    press(&mut m.ws, Act::Sure(Box::new(disconnect)));
    assert!(m.ws.workspace.databases.list[0].bindings.is_empty());

    press(&mut m.ws, Act::Databases(DatabasesAct::Sheet(DatabaseSheet::Remove { id: id.clone() })));
    let (title, ask) = sheet(&m.ws, &app(), &DatabaseSheet::Remove { id: id.clone() });
    assert_eq!(title, "azworkspace-databases-remove");
    assert_ids(&ask, &["workspace-database-remove-go", "workspace-sheet-cancel"], &["workspace-database-remove-sites"]);
    press(&mut m.ws, Act::Databases(DatabasesAct::Remove(id)));
    assert!(m.ws.workspace.databases.list.is_empty() && matches!(m.ws.sheet, Sheet::None));
    assert_ids(&page(&m, &app()), &["workspace-databases-empty"], &["workspace-database-row-0"]);
}

/// Row 16 of the review: what an answer puts on the clipboard gets there.
#[test]
fn the_copied_log_reaches_the_clipboard_of_the_window() {
    let mut m = manager(azworkspace_core::networks_sample::sample_with_networks());
    let next = apply(&mut m.ws, Answer::Exported { result: Ok("seq,at".to_string()) });
    assert_eq!(next.copy, ["seq,at"]);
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
