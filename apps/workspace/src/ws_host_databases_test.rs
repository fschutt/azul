use std::{path::PathBuf, sync::Arc};

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    admin_model::{sample, Workspace},
    databases::{DbAccess, Engine},
    databases_backend::{AuditEntry, AuditFormat, AuditSummary, AuditVerify, DatabasesError, SiteKinds, SiteNeed},
    databases_backend_fake::FakeDatabases,
    groups::day_of,
    limits::Limits,
    networks_sample::SAMPLE_SECONDS,
};

use super::*;
use crate::{
    has_id,
    ws::{Field, Services},
    ws_actions::{self, Act},
    ws_databases::{Advanced, DatabaseField, LogOf, LogSince, Start},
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
            // counted as the window counts it ([`crate::ws_jobs::on_result`])
            let answer = crate::ws_jobs::run(job, &ws.limits);
            ws.running = ws.running.saturating_sub(1);
            let next = crate::ws_jobs::apply(ws, answer);
            ws.running += next.jobs.len();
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

fn type_in(ws: &mut Ws, name: &str, address: &str) {
    ws.keep_draft(&Field::Databases(DatabaseField::Name), name);
    ws.keep_draft(&Field::Databases(DatabaseField::Server), address);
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
    assert!(said.contains("Add database"), "{said}");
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
    let names = ["workspace-database-name", "workspace-database-secret-name"];
    assert_ids(
        &dom,
        &[
            "workspace-database-kind",
            "workspace-database-server",
            "workspace-database-port",
            "workspace-database-database",
            "workspace-database-user",
            "workspace-database-secret-value",
            "workspace-database-site-none",
            "workspace-database-advanced",
            "workspace-database-add-go",
            "workspace-sheet-cancel",
        ],
        &["workspace-sheet-notice", "workspace-database-access", names[0], names[1]],
    );
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Advanced(Advanced::Shown), &mut out);
    assert_ids(&sheet(&m.ws, &app(), &DatabaseSheet::Add).1, &names, &[]);
    // Turso has neither a user nor a name of a database
    reduce(&mut m.ws, DatabasesAct::Kind(Engine::LibSql), &mut out);
    assert_ids(&sheet(&m.ws, &app(), &DatabaseSheet::Add).1, &["workspace-database-server", "workspace-database-secret-value"], &["workspace-database-database", "workspace-database-user"]);
}

#[test]
fn a_database_typed_into_the_form_is_a_row_of_the_page_and_can_be_removed() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "Blog", "mysql://blog@db.example.net:3306/blog");
    assert_eq!(m.ws.draft(&Field::Databases(DatabaseField::Name)), "Blog");
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    assert!(matches!(m.ws.sheet, Sheet::None));
    assert!(out.iter().any(|effect| matches!(effect, Effect::Save)));
    let dom = page(&m, &app());
    assert_ids(
        &dom,
        &[
            "workspace-databases",
            "workspace-database-row-0",
            "workspace-database-bind-0",
            "workspace-database-rotate-0",
            "workspace-database-remove-0",
            "workspace-database-add",
        ],
        &["workspace-databases-empty", "workspace-database-row-1"],
    );
    let said = said_on(&dom);
    assert!(said.contains("Blog") && said.contains("MySQL / MariaDB, db.example.net:3306"), "{said}");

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
fn secret_value_is_passed_to_backend_and_wiped_and_never_saved_in_workspace_json() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "WordPress", "mysql://wp@db.example.net:3306/wp");
    m.ws.keep_draft(&Field::Databases(DatabaseField::SecretName), "WP_DB_PASS");
    m.ws.keep_draft(&Field::Databases(DatabaseField::SecretValue), "super-secret-99");
    reduce(&mut m.ws, DatabasesAct::PickHost("wp.azlin.io".to_string()), &mut out);
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    assert!(m.ws.draft(&Field::Databases(DatabaseField::SecretValue)).is_empty(), "wiped immediately");
    let json = serde_json::to_string(&m.ws.workspace).unwrap();
    assert!(!json.contains("super-secret-99"), "secret never enters workspace JSON");
    assert!(json.contains("WP_DB_PASS"), "secret name is stored");
    assert!(out.iter().any(|e| matches!(e, Effect::Job(_))), "set_secret job queued");
    run_jobs(&mut m.ws, &mut out);
    assert_eq!(m.ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-databases-done-bind"));
    assert_eq!(m.ws.workspace.databases.list[0].bindings.iter().map(|b| b.host.as_str()).collect::<Vec<_>>(), ["wp.azlin.io"], "the typed page uses it");
}

/// A window whose databases are on the stand-in that comes with it, with one database that `hosts` use.
fn bound_to(hosts: &[&str]) -> (Manager, Arc<FakeDatabases>, String) {
    let mut m = manager(sample());
    let fake = Arc::new(FakeDatabases::new(SAMPLE_SECONDS));
    m.ws.services.backends.databases = fake.clone();
    m.ws.open_section(Section::Databases);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "WordPress", "mysql://blog@db.example.net:3306/wp");
    m.ws.keep_draft(&Field::Databases(DatabaseField::SecretName), "WP_DB_PASS");
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    let id = m.ws.workspace.databases.list[0].id.clone();
    for host in hosts {
        bind_page(&mut m.ws, &id, host);
    }
    (m, fake, id)
}

fn bind_page(ws: &mut Ws, id: &str, host: &str) {
    let mut out = Vec::new();
    reduce(ws, DatabasesAct::Sheet(DatabaseSheet::Bind { id: id.to_string() }), &mut out);
    reduce(ws, DatabasesAct::PickHost(host.to_string()), &mut out);
    reduce(ws, DatabasesAct::Access(DbAccess::ReadOnly), &mut out);
    reduce(ws, DatabasesAct::Bind, &mut out);
    run_jobs(ws, &mut out);
}

/// A sheet that binds a page, and the page that was picked in it.
fn pick(ws: &mut Ws, sheet: DatabaseSheet, host: &str) -> Vec<Effect> {
    let mut out = Vec::new();
    reduce(ws, DatabasesAct::Sheet(sheet), &mut out);
    reduce(ws, DatabasesAct::PickHost(host.to_string()), &mut out);
    out
}

/// The words of the open form.
fn form(ws: &Ws) -> String {
    let Sheet::Databases(open) = &ws.sheet else { panic!("no form is open") };
    said_on(&sheet(ws, &app(), open).1)
}

#[test]
fn a_page_is_bound_with_the_access_that_it_needs() {
    let _words = crate::l10n::in_english();
    let (mut m, fake, id) = bound_to(&[]);
    fake.seed_need("wp.example.org", SiteNeed::Writes);
    fake.seed_need("news.example.org", SiteNeed::Reads);
    let bind = DatabaseSheet::Bind { id };
    let mut out = pick(&mut m.ws, bind.clone(), "wp.example.org");
    assert!(form(&m.ws).contains("Checking whether wp.example.org writes"));
    // the answer is not here yet: nothing is bound with an access that nobody chose
    reduce(&mut m.ws, DatabasesAct::Bind, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert!(!fake.calls().iter().any(|call| call.starts_with("bind wp.example.org")));
    for (host, access, says) in [("wp.example.org", "rw", "wp.example.org writes to its database."), ("news.example.org", "ro", "news.example.org only reads its database.")] {
        let mut out = pick(&mut m.ws, bind.clone(), host);
        run_jobs(&mut m.ws, &mut out);
        assert!(form(&m.ws).contains(says), "{}", form(&m.ws));
        reduce(&mut m.ws, DatabasesAct::Bind, &mut out);
        run_jobs(&mut m.ws, &mut out);
        assert!(fake.calls().contains(&format!("bind {host} main mysql {access}")), "{:?}", fake.calls());
    }
    assert_eq!(m.ws.running, 0);
}

#[test]
fn a_page_that_does_not_say_it_waits_for_a_choice_and_a_choice_is_for_its_page() {
    let _words = crate::l10n::in_english();
    let (mut m, fake, id) = bound_to(&[]);
    let bind = DatabaseSheet::Bind { id };
    fake.seed_need("a.example.org", SiteNeed::NotSaid);
    let mut out = pick(&mut m.ws, bind.clone(), "a.example.org");
    run_jobs(&mut m.ws, &mut out);
    assert!(form(&m.ws).contains("does not say whether it writes"));
    reduce(&mut m.ws, DatabasesAct::Enter, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert_eq!((key_of(&m.ws), m.ws.workspace.databases.list[0].bindings.len()), (Some("azworkspace-databases-access-choose"), 0));
    reduce(&mut m.ws, DatabasesAct::Access(DbAccess::ReadWrite), &mut out);
    assert_eq!((m.ws.databases_ui.start("a.example.org"), m.ws.databases_ui.start("b.example.org")), (Start::With(DbAccess::ReadWrite), Start::Waits));
    // no server tells: the words of the reason, and the choice is the person's
    m.ws.databases_ui = crate::ws_databases::DatabasesUi::default();
    fake.fail_next_look(DatabasesError::Unreachable);
    let mut out = pick(&mut m.ws, bind.clone(), "b.example.org");
    run_jobs(&mut m.ws, &mut out);
    assert!(form(&m.ws).contains("Could not reach the server"));
    // a choice does not wait for the question, and its answer changes nothing any more
    fake.seed_need("c.example.org", SiteNeed::Reads);
    let mut late = pick(&mut m.ws, bind, "c.example.org");
    reduce(&mut m.ws, DatabasesAct::Access(DbAccess::ReadWrite), &mut out);
    reduce(&mut m.ws, DatabasesAct::Bind, &mut out);
    assert_ne!(key_of(&m.ws), Some("azworkspace-busy"));
    run_jobs(&mut m.ws, &mut late);
    run_jobs(&mut m.ws, &mut out);
    assert!(fake.calls().contains(&"bind c.example.org main mysql rw".to_string()), "{:?}", fake.calls());
    assert_eq!(m.ws.running, 0);
}

#[test]
fn a_database_is_added_with_a_page_only_when_its_access_is_known_and_takes_its_password_along() {
    let _words = crate::l10n::in_english();
    let (mut m, fake, _) = bound_to(&[]);
    fake.seed_use("wp.example.org", SiteNeed::Writes, SiteKinds::Only(vec![Engine::MySql]));
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "", "mysql://shop:hunter2@db.example.net:3306/other");
    reduce(&mut m.ws, DatabasesAct::PickHost("wp.example.org".to_string()), &mut out);
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    assert_eq!(m.ws.workspace.databases.list.len(), 1, "it waits");
    run_jobs(&mut m.ws, &mut out);
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    run_jobs(&mut m.ws, &mut out);
    let added = &m.ws.workspace.databases.list[1];
    assert_eq!((added.name.as_str(), added.address.as_str(), added.secret_name.as_deref()), ("other", "mysql://shop@db.example.net:3306/other", Some("DB_PASSWORD")));
    assert!(fake.has_secret("wp.example.org", "DB_PASSWORD") && fake.calls().contains(&"bind wp.example.org main mysql rw".to_string()), "{:?}", fake.calls());
}

#[test]
fn the_first_page_of_a_database_brings_its_password() {
    let _words = crate::l10n::in_english();
    let (mut m, fake, id) = bound_to(&[]);
    m.ws.workspace.databases.list[0].secret_name = None;
    fake.seed_need("wp.example.org", SiteNeed::Writes);
    let bind = DatabaseSheet::Bind { id };
    let mut out = pick(&mut m.ws, bind.clone(), "wp.example.org");
    run_jobs(&mut m.ws, &mut out);
    assert_ids(&sheet(&m.ws, &app(), &bind).1, &["workspace-database-secret-value", "workspace-database-access"], &["workspace-database-bind-alias"]);
    m.ws.keep_draft(&Field::Databases(DatabaseField::SecretValue), "hunter2");
    reduce(&mut m.ws, DatabasesAct::Bind, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert_eq!(m.ws.workspace.databases.list[0].secret_name.as_deref(), Some("DB_PASSWORD"));
    assert!(fake.has_secret("wp.example.org", "DB_PASSWORD") && !serde_json::to_string(&m.ws.workspace).unwrap().contains("hunter2"));
    assert_ids(&sheet(&m.ws, &app(), &bind).1, &[], &["workspace-database-secret-value"]);
}

fn key_of(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|w| w.key.as_str())
}

#[test]
fn a_page_is_bound_in_the_list_only_when_a_server_took_it() {
    let _words = crate::l10n::in_english();
    let (mut m, fake, id) = bound_to(&[]);
    fake.fail_next(DatabasesError::Unreachable);
    bind_page(&mut m.ws, &id, "wp.example.org");
    assert!(m.ws.workspace.databases.list[0].bindings.is_empty() && key_of(&m.ws) != Some("azworkspace-databases-done-bind"));
    bind_page(&mut m.ws, &id, "wp.example.org");
    assert_eq!((m.ws.workspace.databases.list[0].bindings.len(), key_of(&m.ws)), (1, Some("azworkspace-databases-done-bind")));
}

#[test]
fn a_changed_password_reaches_every_page_of_the_database_and_a_new_name_too() {
    let _words = crate::l10n::in_english();
    let (mut m, fake, id) = bound_to(&["a.example.org", "b.example.org"]);
    let change = |ws: &mut Ws, name: &str| {
        let mut out = Vec::new();
        reduce(ws, DatabasesAct::Sheet(DatabaseSheet::RotateSecret { id: id.clone() }), &mut out);
        ws.keep_draft(&Field::Databases(DatabaseField::SecretName), name);
        ws.keep_draft(&Field::Databases(DatabaseField::SecretValue), "a-new-one");
        reduce(ws, DatabasesAct::RotateSecret, &mut out);
        let before = fake.calls().len();
        run_jobs(ws, &mut out);
        fake.calls()[before..].to_vec()
    };
    assert_eq!(change(&mut m.ws, "WP_DB_PASS"), ["set_secret a.example.org WP_DB_PASS", "bind a.example.org main mysql ro", "set_secret b.example.org WP_DB_PASS", "bind b.example.org main mysql ro"]);
    assert_eq!(key_of(&m.ws), Some("azworkspace-databases-done-secret"));
    assert_eq!(change(&mut m.ws, "WP_NEW").len(), 4, "the secret and the binding of both");
    assert!(fake.has_secret("b.example.org", "WP_NEW"));
    assert_eq!(m.ws.workspace.databases.list[0].secret_name.as_deref(), Some("WP_NEW"));
    fake.fail_next(DatabasesError::Unreachable);
    change(&mut m.ws, "WP_THIRD");
    let notice = m.ws.notice.clone().expect("words");
    assert_eq!((notice.key.as_str(), notice.get("missed"), notice.get("host")), ("azworkspace-databases-secret-partial", Some("a.example.org"), Some("b.example.org")));
    // the next try binds the page that missed it to the new name as well
    let calls = change(&mut m.ws, "WP_THIRD");
    assert!(calls.contains(&"set_secret a.example.org WP_THIRD".to_string()) && calls.iter().any(|call| call.starts_with("bind a.example.org ")), "{calls:?}");
    assert_eq!(key_of(&m.ws), Some("azworkspace-databases-done-secret"));
}

#[test]
fn a_page_of_another_database_is_not_taken_from_it_and_a_gone_database_is_not_called_bound() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake, id) = bound_to(&["a.example.org"]);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "Another", "mysql://blog@db.example.net:3306/other");
    reduce(&mut m.ws, DatabasesAct::PickHost("A.example.org".to_string()), &mut out);
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    assert_eq!((key_of(&m.ws), m.ws.workspace.databases.list.len()), (Some("azworkspace-databases-page-has-one"), 1));
    // the database goes out of the list while the servers are told
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Bind { id: id.clone() }), &mut out);
    reduce(&mut m.ws, DatabasesAct::PickHost("b.example.org".to_string()), &mut out);
    m.ws.keep_draft(&Field::Databases(DatabaseField::BindAlias), "main");
    reduce(&mut m.ws, DatabasesAct::Access(DbAccess::ReadOnly), &mut out);
    reduce(&mut m.ws, DatabasesAct::Bind, &mut out);
    m.ws.workspace.databases.list.clear();
    run_jobs(&mut m.ws, &mut out);
    assert_eq!(key_of(&m.ws), Some("azworkspace-databases-gone-meanwhile"));
}

#[test]
fn the_light_of_the_audit_log_is_of_the_newest_answer() {
    let _words = crate::l10n::in_english();
    let (mut m, fake, id) = bound_to(&["a.example.org"]);
    let audit = DatabaseSheet::Audit { id, host: "a.example.org".to_string() };
    let light = |ws: &Ws| said_on(&sheet(ws, &app(), &audit).1);
    assert!(light(&m.ws).contains("has not been read"));
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(audit.clone()), &mut out);
    run_jobs(&mut m.ws, &mut out);
    reduce(&mut m.ws, DatabasesAct::VerifyAudit { host: "a.example.org".to_string() }, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert!(m.ws.databases_ui.audit_verify["a.example.org"].broken_at.is_none());
    fake.tamper_audit("a.example.org", 1);
    reduce(&mut m.ws, DatabasesAct::LoadAudit { host: "a.example.org".to_string() }, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert!(m.ws.databases_ui.audit_verify.is_empty() && m.ws.databases_ui.audit["a.example.org"].broken_at == Some(1));
    // a check of all servers that found a broken log is not made good by a look at one of them
    m.ws.databases_ui.audit_verify.insert("a.example.org".to_string(), AuditVerify { ok: false, chain_intact_up_to: Some(3), broken_at: Some(4), checked: 9, message: None });
    reduce(&mut m.ws, DatabasesAct::LoadAudit { host: "a.example.org".to_string() }, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert_eq!(m.ws.databases_ui.audit_verify["a.example.org"].broken_at, Some(4));
}

#[test]
fn binding_check_statements_and_audit_flow_through_fake_backend() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "WordPress", "mysql://wp@db.example.net:3306/wp");
    m.ws.keep_draft(&Field::Databases(DatabaseField::SecretName), "WP_DB_PASS");
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    let id = m.ws.workspace.databases.list[0].id.clone();

    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Bind { id: id.clone() }), &mut out);
    reduce(&mut m.ws, DatabasesAct::PickHost("wp.azlin.io".to_string()), &mut out);
    m.ws.keep_draft(&Field::Databases(DatabaseField::BindAlias), "main");
    reduce(&mut m.ws, DatabasesAct::Access(DbAccess::ReadWrite), &mut out);
    reduce(&mut m.ws, DatabasesAct::Bind, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert_eq!(m.ws.workspace.databases.list[0].bindings.len(), 1);
    let dom = page(&m, &app());
    assert_ids(
        &dom,
        &[
            "workspace-database-binding-0-0",
            "workspace-database-check-0-0",
            "workspace-database-statements-0-0",
            "workspace-database-audit-0-0",
        ],
        &["workspace-database-remove-0"],
    );

    reduce(&mut m.ws, DatabasesAct::Check { id: id.clone(), host: "wp.azlin.io".to_string(), alias: "main".to_string() }, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert!(m.ws.databases_ui.health.get(&("wp.azlin.io".to_string(), "main".to_string())).is_some_and(|h| h.ok));

    let stmt_sheet = DatabaseSheet::Statements { id: id.clone(), host: "wp.azlin.io".to_string() };
    reduce(&mut m.ws, DatabasesAct::Sheet(stmt_sheet.clone()), &mut out);
    run_jobs(&mut m.ws, &mut out);
    let (_, sdom) = sheet(&m.ws, &app(), &stmt_sheet);
    assert_ids(&sdom, &["workspace-database-statements-refresh"], &[]);

    let audit_sheet = DatabaseSheet::Audit { id, host: "wp.azlin.io".to_string() };
    reduce(&mut m.ws, DatabasesAct::Sheet(audit_sheet.clone()), &mut out);
    run_jobs(&mut m.ws, &mut out);
    reduce(&mut m.ws, DatabasesAct::VerifyAudit { host: "wp.azlin.io".to_string() }, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert_eq!(m.ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-databases-audit-intact"));
    reduce(&mut m.ws, DatabasesAct::ExportAudit { host: "wp.azlin.io".to_string(), format: AuditFormat::Csv }, &mut out);
    run_jobs(&mut m.ws, &mut out);
    assert!(m.ws.databases_ui.exported.as_ref().is_some_and(|(fmt, data)| *fmt == AuditFormat::Csv && data.starts_with("seq,at,")));
    let (_, adom) = sheet(&m.ws, &app(), &audit_sheet);
    assert_ids(&adom, &["workspace-database-audit-status", "workspace-database-audit-verify", "workspace-database-audit-export-json", "workspace-database-audit-export-csv", "workspace-database-audit-exported"], &[]);
}

#[test]
fn a_pasted_password_stays_in_its_field_and_never_goes_into_the_address() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "Blog", "mysql://blog:hunter2@db.example.net/blog");
    assert_eq!([DatabaseField::Server, DatabaseField::Database, DatabaseField::User, DatabaseField::SecretValue].map(|field| m.ws.draft(&Field::Databases(field)).to_string()), ["db.example.net", "blog", "blog", "hunter2"]);
    reduce(&mut m.ws, DatabasesAct::Enter, &mut out);
    assert!(matches!(m.ws.sheet, Sheet::None));
    assert_eq!(m.ws.workspace.databases.list[0].address, "mysql://blog@db.example.net:3306/blog");
    assert!(!serde_json::to_string(&m.ws.workspace).unwrap().contains("hunter2"));
    assert_eq!(m.ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-databases-secret-needs-bind"));
}

#[test]
fn the_server_of_the_guide_opens_the_way_to_a_server() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    let _effects = ws_actions::reduce(&mut m.ws, Act::Start(Step::Server));
    assert_eq!((m.ws.section, m.ws.flows.shown()), (Section::Servers, Some(crate::ws_flow::Flow::Server)));
    assert_eq!(m.ws.vm.asks_role, crate::ws_vm_picker::AsksRole::Yes);
}

/// An approval reads the list again. That second job was counted twice, and the window never believed that it was over.
#[test]
fn nothing_runs_any_more_when_a_statement_is_approved() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    crate::ws_e2e::press(&mut m.ws, Act::Databases(DatabasesAct::ApproveStatement { host: "wp.azlin.io".to_string(), statement: "stmt-1".to_string() }));
    assert!(m.ws.databases_ui.statements.contains_key("wp.azlin.io"), "read again");
    assert_eq!(m.ws.running, 0);
}

#[test]
fn unbind_asks_tells_the_servers_and_only_then_the_page_leaves_the_list() {
    let _words = crate::l10n::in_english();
    let (mut m, fake, id) = bound_to(&["a.example.org", "b.example.org"]);
    assert_ids(&page(&m, &app()), &["workspace-database-unbind-0-0", "workspace-database-unbind-0-1"], &["workspace-database-remove-0"]);
    let ask = DatabaseSheet::Unbind { id: id.clone(), host: "a.example.org".to_string(), alias: "main".to_string() };
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(ask.clone()), &mut out);
    let (_, dom) = sheet(&m.ws, &app(), &ask);
    assert_ids(&dom, &["workspace-database-unbind-go"], &[]);
    assert!(said_on(&dom).contains("goes back to its own SQLite file"));
    reduce(&mut m.ws, DatabasesAct::Unbind { id: id.clone(), host: "a.example.org".to_string(), alias: "main".to_string() }, &mut out);
    assert_eq!(m.ws.workspace.databases.list[0].bindings.len(), 2, "the servers were not told yet");
    run_jobs(&mut m.ws, &mut out);
    let left: Vec<_> = m.ws.workspace.databases.list[0].bindings.iter().map(|b| b.host.as_str()).collect();
    assert_eq!((left, key_of(&m.ws)), (vec!["b.example.org"], Some("azworkspace-databases-done-unbind")));
    assert!(fake.calls().iter().any(|call| call == "unbind a.example.org") && !fake.calls().iter().any(|call| call == "unbind b.example.org"));
}

#[test]
fn the_audit_log_is_filtered_by_word_result_and_time_the_newest_first() {
    let _words = crate::l10n::in_english();
    let (mut m, _fake, id) = bound_to(&["a.example.org"]);
    let now = crate::ws_actions::now();
    let entry = |seq: u64, ago: u64, statement: &str, outcome: &str, reason: Option<&str>| AuditEntry { seq, at: now - ago, action: "read".to_string(), alias: None, statement_id: Some(statement.to_string()), actor: None, outcome: outcome.to_string(), reason: reason.map(str::to_string), prev_hash: String::new(), hash: format!("{seq:064}") };
    let entries = vec![entry(1, 900_000, "posts", "allow", None), entry(2, 7_200, "users", "deny", Some("not approved")), entry(3, 60, "posts", "allow", None)];
    let host = "a.example.org";
    m.ws.databases_ui.audit.insert(host.to_string(), AuditSummary { chain_intact_up_to: Some(3), broken_at: None, entries });
    let seen = |ws: &Ws| ws.databases_ui.audit_shown(host, now).iter().map(|entry| entry.seq).collect::<Vec<_>>();
    let mut out = Vec::new();
    assert_eq!(seen(&m.ws), [3, 2, 1]);
    reduce(&mut m.ws, DatabasesAct::AuditSince(LogSince::Day), &mut out);
    assert_eq!(seen(&m.ws), [3, 2]);
    reduce(&mut m.ws, DatabasesAct::AuditResult(LogOf::Stopped), &mut out);
    assert_eq!(seen(&m.ws), [2]);
    reduce(&mut m.ws, DatabasesAct::AuditResult(LogOf::All), &mut out);
    m.ws.keep_draft(&Field::Databases(DatabaseField::AuditFilter), "APPROVED");
    assert_eq!(seen(&m.ws), [2]);
    let audit = DatabaseSheet::Audit { id, host: host.to_string() };
    let dom = sheet(&m.ws, &app(), &audit).1;
    assert_ids(&dom, &["workspace-database-audit-filter", "workspace-database-audit-result-stopped", "workspace-database-audit-since-week", "workspace-database-audit-entry-0"], &["workspace-database-audit-entry-1"]);
    assert!(said_on(&dom).contains("1 of the newest 3 entries") && said_on(&dom).contains("users") && said_on(&dom).contains("not approved"), "{}", said_on(&dom));
    // another log begins without a filter
    reduce(&mut m.ws, DatabasesAct::Sheet(audit), &mut out);
    assert_eq!(seen(&m.ws).len(), 3);
}
