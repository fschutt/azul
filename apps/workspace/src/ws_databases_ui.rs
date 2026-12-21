//! The Databases page and its sheets.
//!
//! A row for each database: its kind and host, and below it the websites that use it, each with what every server said when it signed
//! in last. The form is one for a new and for a saved database; the password field of a saved one stays empty and an empty one changes
//! nothing on the servers.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    databases::{Database, DbAccess, DbTls, Engine, SiteBinding},
    databases_backend::{AuditFormat, AuditSummary, AuditVerify, DbHealth, StatementRow, StatementState},
    pages::Page,
    words::Words,
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::{Act, PathKind},
    ws_databases::{DatabaseField, DatabaseSheet, DatabasesAct, DatabasesUi, TlsPick},
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton, tag, GREEN, GREY, YELLOW},
    ws_guide::Step,
    ws_look::{self, button, controls, danger, dot, field, frame_page, grey_dot, heading, idle_button, muted, path_field, plain, primary, secret_field},
    ws_overview::{cards, CARD},
};

/// Why a button is off for a person who may not change the databases.
const NOT_ALLOWED: &str = "azworkspace-databases-not-allowed";

const LINE: &str = "gap: 6px; align-items: center; min-width: 0px;";
const CHIPS: &str = "gap: 8px; flex-wrap: wrap;";
const PART: &str = "gap: 8px; align-items: center; flex-wrap: wrap; padding: 6px 8px; border: 1px solid rgba(127, 127, 127, 0.25); border-radius: 6px; min-width: 0px;";

fn key(field: DatabaseField) -> Field {
    Field::Databases(field)
}

/// A button of the databases as an `Act`.
pub(crate) fn act(a: DatabasesAct) -> Act {
    Act::Databases(a)
}

// ---- the page ----

/// What one server said when it signed in last.
fn health_line(server: &str, health: &Result<DbHealth, Words>) -> Dom {
    let (level, words) = match health {
        Ok(DbHealth { ok: true, latency_ms: Some(ms), .. }) => (Level::Ok, t_args("azworkspace-databases-health-ok-ms", &[("ms", Arg::from(*ms))])),
        Ok(DbHealth { ok: true, .. }) => (Level::Ok, t("azworkspace-databases-health-ok")),
        Ok(DbHealth { message: Some(message), .. }) => (Level::Fail, t_args("azworkspace-databases-health-fail-msg", &[("msg", Arg::from(message.as_str()))])),
        Ok(_) => (Level::Fail, t("azworkspace-databases-health-fail")),
        Err(words) => (Level::Fail, ws_look::say(words)),
    };
    pieces::flex_row(LINE, vec![dot(level), muted(&format!("{server}: {words}"))])
}

fn binding_row(app: &RefAny, st: &DatabasesUi, database: &Database, db_index: usize, binding: &SiteBinding, bind_index: usize, may: bool) -> Dom {
    let host = &binding.host;
    let access_tint = if binding.access == DbAccess::ReadWrite { YELLOW } else { GREY };
    let mut left = vec![pieces::flex_row(
        "gap: 6px; align-items: center; flex-wrap: wrap;",
        vec![pieces::block("font-size: 13px; font-weight: bold;", pieces::text(host.as_str())), tag(&t(binding.access.label_key()), access_tint)],
    )];
    left.extend(st.health.get(host).into_iter().flatten().filter(|(server, _)| !binding.missed.contains(server)).map(|(server, health)| health_line(server, health)));
    if !binding.missed.is_empty() {
        let words = t_args("azworkspace-databases-binding-missed", &[("servers", Arg::from(binding.missed.join(", ")))]);
        left.push(pieces::flex_row(LINE, vec![dot(Level::Warn), muted(&words)]).with_id(format!("workspace-database-missed-{db_index}-{bind_index}").as_str()));
    }
    let id = |what: &str| format!("workspace-database-{what}-{db_index}-{bind_index}");
    let disconnect = Act::Ask(Box::new(act(DatabasesAct::Disconnect { id: database.id.clone(), host: host.clone() })));
    let mut buttons = Vec::new();
    if !binding.missed.is_empty() {
        buttons.push(gbutton(app, "azworkspace-databases-again", &id("again"), act(DatabasesAct::Sheet(DatabaseSheet::Change { id: database.id.clone() })), may, NOT_ALLOWED));
    }
    buttons.extend([
        button(app, "azworkspace-databases-check", &id("check"), act(DatabasesAct::Check { host: host.clone() })),
        button(app, "azworkspace-databases-statements", &id("statements"), act(DatabasesAct::Sheet(DatabaseSheet::Statements { host: host.clone() }))),
        button(app, "azworkspace-databases-audit", &id("audit"), act(DatabasesAct::Sheet(DatabaseSheet::Audit { host: host.clone() }))),
        gbutton(app, "azworkspace-databases-unbind", &id("unbind"), disconnect, may, NOT_ALLOWED),
    ]);
    pieces::flex_row(PART, vec![pieces::column("gap: 2px; flex-grow: 1; min-width: 140px;", left), controls(buttons)]).with_id(id("binding").as_str())
}

/// One database: its name, kind and host, what can be done with it, and its websites.
fn row(app: &RefAny, st: &DatabasesUi, database: &Database, index: usize, may: bool) -> Dom {
    let sheet = |sheet: DatabaseSheet| act(DatabasesAct::Sheet(sheet));
    let id = database.id.clone();
    let mut meta = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(database.name.as_str())), muted(&format!("{}, {}", database.engine.label(), database.host()))];
    if database.tls == DbTls::Plain {
        meta.push(pieces::flex_row("", vec![tag(&t("azworkspace-databases-tls-plain-tag"), YELLOW)]));
    }
    let mut buttons = vec![gbutton(app, "azworkspace-databases-change", &format!("workspace-database-change-{index}"), sheet(DatabaseSheet::Change { id: id.clone() }), may, NOT_ALLOWED)];
    if database.engine.served() {
        buttons.push(gbutton(app, "azworkspace-databases-bind", &format!("workspace-database-bind-{index}"), sheet(DatabaseSheet::Site { id: id.clone() }), may, NOT_ALLOWED));
    }
    buttons.push(gbutton(app, "azworkspace-databases-remove", &format!("workspace-database-remove-{index}"), sheet(DatabaseSheet::Remove { id }), may, NOT_ALLOWED));
    let head = pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap; min-width: 0px;", vec![pieces::column("gap: 1px; flex-grow: 1; min-width: 120px;", meta), controls(buttons)]);
    let mut body = vec![head];
    body.extend(database.bindings.iter().enumerate().map(|(at, binding)| binding_row(app, st, database, index, binding, at, may)));
    pieces::column("gap: 8px; padding: 8px 12px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;", body).with_id(format!("workspace-database-row-{index}").as_str())
}

/// The Databases page: the list, or the guide's row while the list is empty.
pub(crate) fn page(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let may = f.may_manage_servers(model);
    let add = act(DatabasesAct::Sheet(DatabaseSheet::Add));
    let list = &model.databases.list;
    if list.is_empty() {
        let start = if may {
            primary(app, "azworkspace-guide-start", "workspace-databases-start", add)
        } else {
            idle_button(app, "azworkspace-guide-start", "workspace-databases-start", add, NOT_ALLOWED)
        };
        let guide = pieces::column(CARD, vec![pieces::block("font-weight: bold;", pieces::text(t(Step::Database.title()))), start]).with_id("workspace-databases-empty");
        return frame_page("workspace-page-databases", vec![cards("workspace-databases-guide", vec![guide])]);
    }
    let rows: Vec<Dom> = list.iter().enumerate().map(|(index, database)| row(app, st, database, index, may)).collect();
    let mut children = vec![controls(vec![gbutton(app, "azworkspace-databases-add", "workspace-database-add", add, may, NOT_ALLOWED)])];
    children.extend(said_words(f.notice));
    children.push(pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-databases"));
    if f.backends.databases.is_sample() {
        children.push(muted(&t("azworkspace-backend-sample")).with_id("workspace-databases-sample"));
    }
    frame_page("workspace-page-databases", children)
}

/// The database of a page on its card: which one it uses, or the way to the form when its app asks for one.
pub(crate) fn page_part(model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &Page) -> Vec<Dom> {
    let used = model.databases.list.iter().find(|db| db.bindings.iter().any(|b| b.host.eq_ignore_ascii_case(&page.address)));
    let row = |level: Option<Level>, words: &str| pieces::flex_row(LINE, vec![level.map_or_else(grey_dot, dot), plain(words)]).with_id("workspace-page-database");
    match used {
        Some(db) => vec![heading(&t("azworkspace-databases-database")), row(Some(Level::Ok), &format!("{} ({})", db.name, db.host()))],
        None if page.source.as_ref().is_some_and(|source| source.needs_database) => vec![
            heading(&t("azworkspace-databases-database")),
            row(None, &t("azworkspace-databases-page-none")),
            controls(vec![gbutton(app, "azworkspace-databases-add", "workspace-page-database-add", Act::PageDatabase(page.address.clone()), f.may_manage_servers(model), NOT_ALLOWED)]),
        ],
        None => Vec::new(),
    }
}

// ---- the sheets ----

/// "Cancel" and the buttons after it.
fn foot(app: &RefAny, go: Dom) -> Dom {
    controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DatabasesAct::Back)), go])
}

/// The title (a key) and the content of a sheet of the databases.
pub(crate) fn sheet(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DatabaseSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        DatabaseSheet::Add => ("azworkspace-databases-add", form(st, model, f, app, None)),
        DatabaseSheet::Change { id } => ("azworkspace-databases-change-title", form(st, model, f, app, model.database(id))),
        DatabaseSheet::Site { id } => ("azworkspace-databases-bind", site_form(st, model, f, app, id)),
        DatabaseSheet::Remove { id } => ("azworkspace-databases-remove", remove_ask(model, f, app, id)),
        DatabaseSheet::Statements { host } => ("azworkspace-databases-statements", statements_view(st, model, f, app, host)),
        DatabaseSheet::Audit { host } => ("azworkspace-databases-audit", audit_view(st, f, app, host)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// The password (or the token) that goes to the servers.
fn password_field(st: &DatabasesUi, app: &RefAny, engine: Engine, saved: bool) -> Dom {
    let label = if engine == Engine::LibSql { "azworkspace-databases-token" } else { "azworkspace-databases-password" };
    let hint = if saved { "azworkspace-databases-password-keep-ph" } else { "azworkspace-databases-password-ph" };
    secret_field(app, key(DatabaseField::Password), st.drafts.password.expose(), label, hint, "workspace-database-password", "gap: 3px;")
}

/// The websites that can take a database, and what they may do with it.
fn site_chips(st: &DatabasesUi, model: &Workspace, app: &RefAny, taken: &[SiteBinding]) -> Vec<Dom> {
    let mut rows = vec![heading(&t("azworkspace-databases-site"))];
    let hosts: Vec<String> = model.sites_for_databases().into_iter().filter(|host| !taken.iter().any(|b| b.host == *host)).collect();
    if hosts.is_empty() {
        rows.push(muted(&t("azworkspace-databases-site-none")).with_id("workspace-database-no-site"));
        return rows;
    }
    let chips = hosts.iter().enumerate().map(|(i, host)| chip(app, host, &format!("workspace-database-site-{i}"), act(DatabasesAct::Site(host.clone())), st.site.as_deref() == Some(host.as_str()))).collect();
    rows.push(pieces::flex_row(CHIPS, chips));
    if st.site.is_some() {
        let access = |access: DbAccess, id: &str| chip(app, &t(access.label_key()), id, act(DatabasesAct::Access(access)), st.access == access);
        rows.push(pieces::flex_row(CHIPS, vec![access(DbAccess::ReadOnly, "workspace-database-access-ro"), access(DbAccess::ReadWrite, "workspace-database-access-rw")]));
    }
    rows
}

/// The form of a new database, or of the saved one.
fn form(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, saved: Option<&Database>) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    let text = |which: DatabaseField, value: &str, label: &str, hint: &str, id: &str| field(app, key(which), value, label, hint, id, "gap: 3px;");
    rows.push(text(DatabaseField::Name, &st.drafts.name, "azworkspace-databases-name", "azworkspace-databases-name-ph", "workspace-database-name"));
    let engine = |engine: Engine, id: &str| chip(app, engine.label(), id, act(DatabasesAct::Engine(engine)), st.engine == engine);
    rows.push(pieces::flex_row(CHIPS, vec![engine(Engine::MySql, "workspace-database-engine-mysql"), engine(Engine::LibSql, "workspace-database-engine-libsql")]));
    let mysql = st.engine == Engine::MySql;
    let hint = if mysql { "azworkspace-databases-address-ph" } else { "azworkspace-databases-address-libsql-ph" };
    rows.push(text(DatabaseField::Address, &st.drafts.address, "azworkspace-databases-address", hint, "workspace-database-address"));
    if mysql {
        rows.push(text(DatabaseField::Database, &st.drafts.database, "azworkspace-databases-database", "azworkspace-databases-database-ph", "workspace-database-database"));
        rows.push(text(DatabaseField::User, &st.drafts.user, "azworkspace-databases-user", "azworkspace-databases-user-ph", "workspace-database-user"));
    }
    rows.push(password_field(st, app, st.engine, saved.is_some_and(|db| !db.bindings.is_empty())));
    rows.push(heading(&t("azworkspace-databases-tls")));
    let tls = |pick: TlsPick, label: &str, id: &str| chip(app, &t(label), id, act(DatabasesAct::Tls(pick)), st.tls == pick);
    rows.push(pieces::flex_row(
        CHIPS,
        vec![
            tls(TlsPick::System, "azworkspace-databases-tls-system", "workspace-database-tls-system"),
            tls(TlsPick::Ca, "azworkspace-databases-tls-ca", "workspace-database-tls-ca"),
            tls(TlsPick::Plain, "azworkspace-databases-tls-plain", "workspace-database-tls-plain"),
        ],
    ));
    match st.tls {
        TlsPick::System => {}
        TlsPick::Ca => {
            let kept = saved.is_some_and(|db| matches!(db.tls, DbTls::Ca(_)));
            let hint = if kept { "azworkspace-databases-ca-keep-ph" } else { "azworkspace-databases-ca-ph" };
            rows.push(path_field(app, key(DatabaseField::CaFile), &st.drafts.ca_file, "azworkspace-databases-ca", hint, "workspace-database-ca", PathKind::File));
        }
        TlsPick::Plain => rows.push(plain(&t("azworkspace-databases-tls-plain-warning")).with_id("workspace-database-tls-warning")),
    }
    let bindings = saved.map(|db| db.bindings.as_slice()).unwrap_or_default();
    // a saved database gets its next website with its own button
    if bindings.is_empty() {
        rows.extend(site_chips(st, model, app, bindings));
    } else {
        rows.push(heading(&t("azworkspace-databases-site")));
        rows.push(muted(&bindings.iter().map(|b| b.host.as_str()).collect::<Vec<_>>().join(", ")));
    }
    let tests = st.site.is_some() || !bindings.is_empty();
    let label = if tests { "azworkspace-databases-save-test" } else { "azworkspace-databases-save" };
    rows.push(foot(app, primary(app, label, "workspace-database-save", act(DatabasesAct::Submit))));
    rows
}

/// Another website for a saved database.
fn site_form(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let Some(db) = model.database(id) else { return Vec::new() };
    let mut rows = vec![muted(&db.name)];
    rows.extend(said_words(f.notice));
    rows.extend(site_chips(st, model, app, &db.bindings));
    rows.push(password_field(st, app, db.engine, false));
    rows.push(foot(app, primary(app, "azworkspace-databases-save-test", "workspace-database-save", act(DatabasesAct::Submit))));
    rows
}

/// The question before a database leaves the list: which websites lose it. Its provider keeps it.
fn remove_ask(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let Some(db) = model.database(id) else { return Vec::new() };
    let mut rows = vec![plain(&t_args("azworkspace-databases-remove-ask", &[("name", Arg::from(db.name.as_str()))]))];
    if !db.bindings.is_empty() {
        let sites = db.bindings.iter().map(|b| b.host.as_str()).collect::<Vec<_>>().join(", ");
        rows.push(plain(&t_args("azworkspace-databases-remove-sites", &[("sites", Arg::from(sites))])).with_id("workspace-database-remove-sites"));
    }
    rows.extend(said_words(f.notice));
    rows.push(foot(app, danger(app, "azworkspace-databases-remove", "workspace-database-remove-go", act(DatabasesAct::Remove(id.to_string())))));
    rows
}

fn statement_row(app: &RefAny, host: &str, row: &StatementRow, index: usize, may: bool) -> Dom {
    let on = row.state == StatementState::Approved;
    let meta = pieces::column(
        "gap: 2px; flex-grow: 1; min-width: 120px;",
        vec![
            pieces::flex_row(
                "gap: 6px; align-items: center; flex-wrap: wrap;",
                vec![pieces::block("font-weight: bold; font-size: 13px; word-break: break-all;", pieces::text(row.name.as_str())), tag(&t(row.state.label_key()), if on { GREEN } else { GREY })],
            ),
            muted(&row.kind),
        ],
    );
    let (label, id) = if on { ("azworkspace-databases-stmt-disable", "disable") } else { ("azworkspace-databases-stmt-approve", "approve") };
    let press = act(DatabasesAct::Statement { host: host.to_string(), id: row.id.clone(), on: !on });
    pieces::flex_row(PART, vec![meta, controls(vec![gbutton(app, label, &format!("workspace-database-stmt-{id}-{index}"), press, may, NOT_ALLOWED)])]).with_id(format!("workspace-database-stmt-{index}").as_str())
}

/// The statements that visitors of a website may send.
fn statements_view(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, host: &str) -> Vec<Dom> {
    let may = f.may_manage_servers(model);
    let mut rows = vec![muted(host), controls(vec![button(app, "azworkspace-databases-refresh", "workspace-database-statements-refresh", act(DatabasesAct::LoadStatements { host: host.to_string() }))])];
    rows.extend(said_words(f.notice));
    match st.statements.get(host) {
        Some(list) if !list.is_empty() => rows.extend(list.iter().enumerate().map(|(i, stmt)| statement_row(app, host, stmt, i, may))),
        Some(_) => rows.push(muted(&t("azworkspace-databases-statements-empty"))),
        // nothing was read: while it loads, or after an error that stands above
        None if f.notice.is_none() => rows.push(muted(&t("azworkspace-databases-statements-loading"))),
        None => {}
    }
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-cancel", act(DatabasesAct::Back))]));
    rows
}

/// The light of the log of one server: green only for a chain that was checked and holds.
fn chain(summary: &Result<AuditSummary, Words>, verify: Option<&Result<AuditVerify, Words>>) -> (Option<Level>, String) {
    let (broken, intact) = match (verify, summary) {
        (Some(Err(words)), _) | (None, Err(words)) => return (Some(Level::Fail), ws_look::say(words)),
        (Some(Ok(verify)), _) => (verify.broken_at.or((!verify.ok).then_some(0)), verify.chain_intact_up_to),
        (None, Ok(summary)) => (summary.broken_at, summary.chain_intact_up_to),
    };
    match (broken, intact) {
        (Some(seq), _) => (Some(Level::Fail), t_args("azworkspace-databases-audit-tampered", &[("seq", Arg::from(seq))])),
        (None, Some(seq)) => (Some(Level::Ok), t_args("azworkspace-databases-audit-intact", &[("seq", Arg::from(seq))])),
        (None, None) => (None, t("azworkspace-databases-audit-empty")),
    }
}

/// The log of each server of a website: how far its chain holds, its newest entries, and the whole of it for the clipboard.
fn audit_view(st: &DatabasesUi, f: &Facts<'_>, app: &RefAny, host: &str) -> Vec<Dom> {
    let mut rows = vec![
        muted(host),
        controls(vec![
            primary(app, "azworkspace-databases-audit-verify", "workspace-database-audit-verify", act(DatabasesAct::VerifyAudit { host: host.to_string() })),
            button(app, "azworkspace-databases-refresh", "workspace-database-audit-refresh", act(DatabasesAct::LoadAudit { host: host.to_string() })),
        ]),
    ];
    rows.extend(said_words(f.notice));
    let verified = st.audit_verify.get(host);
    match st.audit.get(host) {
        Some(logs) => {
            for (at, (server, log)) in logs.iter().enumerate() {
                let verify = verified.and_then(|all| all.iter().find(|(name, _)| name == server)).map(|(_, verify)| verify);
                let (level, words) = chain(log, verify);
                let light = level.map_or_else(grey_dot, dot);
                rows.push(pieces::flex_row(LINE, vec![light, plain(&format!("{server}: {words}"))]).with_id(format!("workspace-database-audit-status-{at}").as_str()));
                let Ok(log) = log else { continue };
                let export = |format: AuditFormat| act(DatabasesAct::ExportAudit { server: server.clone(), host: host.to_string(), format });
                rows.push(controls(vec![
                    button(app, "azworkspace-databases-audit-export-json", &format!("workspace-database-audit-json-{at}"), export(AuditFormat::Json)),
                    button(app, "azworkspace-databases-audit-export-csv", &format!("workspace-database-audit-csv-{at}"), export(AuditFormat::Csv)),
                ]));
                rows.extend(log.entries.iter().rev().enumerate().map(|(i, entry)| {
                    let args = [("seq", Arg::from(entry.seq)), ("action", Arg::from(entry.action.as_str())), ("outcome", Arg::from(entry.outcome.as_str()))];
                    muted(&t_args("azworkspace-databases-audit-entry", &args)).with_id(format!("workspace-database-audit-entry-{at}-{i}").as_str())
                }));
            }
        }
        None if f.notice.is_none() => rows.push(muted(&t("azworkspace-databases-audit-loading"))),
        None => {}
    }
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-cancel", act(DatabasesAct::Back))]));
    rows
}

#[cfg(test)]
#[path = "ws_databases_ui_test.rs"]
mod ws_databases_ui_test;
