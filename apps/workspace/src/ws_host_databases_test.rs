use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    admin_model::{sample, ServerRole, Workspace},
    databases::DbAccess,
    databases_backend::AuditFormat,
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
    assert_ids(
        &dom,
        &[
            "workspace-database-name",
            "workspace-database-address",
            "workspace-database-secret-name",
            "workspace-database-secret-value",
            "workspace-database-add-go",
            "workspace-sheet-cancel",
        ],
        &["workspace-sheet-notice"],
    );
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
fn secret_value_is_passed_to_backend_and_wiped_and_never_saved_in_workspace_json() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "WordPress", "postgres://db.example.net:5432/wp");
    m.ws.keep_draft(&Field::Databases(DatabaseField::SecretName), "WP_DB_PASS");
    m.ws.keep_draft(&Field::Databases(DatabaseField::SecretValue), "super-secret-99");
    m.ws.keep_draft(&Field::Databases(DatabaseField::BindHost), "wp.azlin.io");
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    assert!(m.ws.draft(&Field::Databases(DatabaseField::SecretValue)).is_empty(), "wiped immediately");
    let json = serde_json::to_string(&m.ws.workspace).unwrap();
    assert!(!json.contains("super-secret-99"), "secret never enters workspace JSON");
    assert!(json.contains("WP_DB_PASS"), "secret name is stored");
    assert!(out.iter().any(|e| matches!(e, Effect::Job(_))), "set_secret job queued");
    run_jobs(&mut m.ws, &mut out);
    assert_eq!(m.ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-databases-done-secret"));
}

#[test]
fn binding_check_statements_and_audit_flow_through_fake_backend() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample());
    m.ws.open_section(Section::Databases);
    let mut out = Vec::new();
    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Add), &mut out);
    type_in(&mut m.ws, "WordPress", "postgres://db.example.net:5432/wp");
    m.ws.keep_draft(&Field::Databases(DatabaseField::SecretName), "WP_DB_PASS");
    reduce(&mut m.ws, DatabasesAct::Add, &mut out);
    let id = m.ws.workspace.databases.list[0].id.clone();

    reduce(&mut m.ws, DatabasesAct::Sheet(DatabaseSheet::Bind { id: id.clone() }), &mut out);
    m.ws.keep_draft(&Field::Databases(DatabaseField::BindHost), "wp.azlin.io");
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
            "workspace-database-unbind-0-0",
        ],
        &[],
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
