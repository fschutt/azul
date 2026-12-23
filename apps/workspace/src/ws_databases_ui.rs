//! The Databases page and the sheets that go with it.
//!
//! Shows each provider-hosted database, its engine and host, optional secret name, bound page sites
//! with health status and Check / Statements / Audit actions, plus Bind site, Rotate secret,
//! and Remove buttons. While there is no database the page shows the guide's row.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    databases::{valid_site_host, Database, DbAccess, SiteBinding},
    databases_backend::{AuditFormat, AuditSummary, AuditVerify, DbHealth, SiteNeed, StatementRow, StatementState},
    pages::PageMode,
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_databases::{AccessDraft, DatabaseField, DatabaseSheet, DatabasesAct, DatabasesUi, LogOf, LogSince, Start, CHOOSE_ACCESS},
    ws_graphs::when,
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton, tag, GREEN, GREY, YELLOW},
    ws_guide::Step,
    ws_look::{button, code_block, controls, danger, dot, field, frame_page, heading, idle_button, muted, plain, primary, say, secret_field},
    ws_overview::{cards, CARD},
};

/// Why a button is off for a person who may not change the databases.
const NOT_ALLOWED: &str = "azworkspace-databases-not-allowed";

/// The key the look layer gives a field of the form.
fn key(field: DatabaseField) -> Field {
    Field::Databases(field)
}

/// A button of the databases as an `Act`.
pub(crate) fn act(a: DatabasesAct) -> Act {
    Act::Databases(a)
}

// ---- the page ----

fn health_line(health: &DbHealth) -> Dom {
    let level = if health.ok { Level::Ok } else { Level::Fail };
    let text = if health.ok {
        match health.latency_ms {
            Some(ms) => t_args("azworkspace-databases-health-ok-ms", &[("ms", Arg::from(ms))]),
            None => t("azworkspace-databases-health-ok"),
        }
    } else {
        match &health.message {
            Some(msg) if !msg.is_empty() => t_args("azworkspace-databases-health-fail-msg", &[("msg", Arg::from(msg.as_str()))]),
            _ => t("azworkspace-databases-health-fail"),
        }
    };
    let line = pieces::flex_row("gap: 6px; align-items: center;", vec![dot(level), muted(&text)]);
    match health.note.as_deref().filter(|note| !note.is_empty()) {
        Some(note) => pieces::column("gap: 2px; min-width: 0px;", vec![line, muted(note).with_id("workspace-database-note")]),
        None => line,
    }
}

fn binding_row(
    app: &RefAny,
    st: &DatabasesUi,
    database: &Database,
    db_index: usize,
    binding: &SiteBinding,
    bind_index: usize,
    may: bool,
) -> Dom {
    let health = st.health.get(&(binding.host.clone(), binding.alias.clone()));
    let mut info = vec![pieces::block(
        "font-size: 12px; font-weight: bold;",
        pieces::text(format!("{} \u{00b7} {}", binding.host, binding.alias)),
    )];
    let access_tint = if binding.access == DbAccess::ReadWrite { YELLOW } else { GREY };
    info.push(tag(&t(binding.access.label_key()), access_tint));
    let mut left = vec![pieces::flex_row("gap: 6px; align-items: center; flex-wrap: wrap;", info)];
    if let Some(h) = health {
        left.push(health_line(h));
    }
    let buttons = vec![
        button(
            app,
            "azworkspace-databases-check",
            &format!("workspace-database-check-{db_index}-{bind_index}"),
            act(DatabasesAct::Check { id: database.id.clone(), host: binding.host.clone(), alias: binding.alias.clone() }),
        ),
        button(
            app,
            "azworkspace-databases-statements",
            &format!("workspace-database-statements-{db_index}-{bind_index}"),
            act(DatabasesAct::Sheet(DatabaseSheet::Statements { id: database.id.clone(), host: binding.host.clone() })),
        ),
        button(
            app,
            "azworkspace-databases-audit",
            &format!("workspace-database-audit-{db_index}-{bind_index}"),
            act(DatabasesAct::Sheet(DatabaseSheet::Audit { id: database.id.clone(), host: binding.host.clone() })),
        ),
        gbutton(
            app,
            "azworkspace-databases-unbind",
            &format!("workspace-database-unbind-{db_index}-{bind_index}"),
            act(DatabasesAct::Sheet(DatabaseSheet::Unbind { id: database.id.clone(), host: binding.host.clone(), alias: binding.alias.clone() })),
            may,
            NOT_ALLOWED,
        ),
    ];
    pieces::flex_row(
        "gap: 8px; align-items: center; flex-wrap: wrap; padding: 6px 8px; border: 1px solid rgba(127, 127, 127, 0.25); border-radius: 6px; min-width: 0px;",
        vec![pieces::column("gap: 2px; flex-grow: 1; min-width: 140px;", left), controls(buttons)],
    )
    .with_id(format!("workspace-database-binding-{db_index}-{bind_index}").as_str())
}

/// One database: its name, engine, host, optional secret name, bindings, and action buttons.
fn row(app: &RefAny, st: &DatabasesUi, database: &Database, index: usize, may: bool) -> Dom {
    let bind = act(DatabasesAct::Sheet(DatabaseSheet::Bind { id: database.id.clone() }));
    let rotate = act(DatabasesAct::Sheet(DatabaseSheet::RotateSecret { id: database.id.clone() }));
    let remove = act(DatabasesAct::Sheet(DatabaseSheet::Remove { id: database.id.clone() }));
    let mut meta = vec![
        pieces::block("font-weight: bold; font-size: 14px;", pieces::text(database.name.as_str())),
        muted(&format!("{}, {}", database.engine.label(), database.host())),
    ];
    if let Some(secret_name) = &database.secret_name {
        meta.push(muted(&t_args("azworkspace-databases-secret-ref", &[("name", Arg::from(secret_name.as_str()))])));
    }
    let mut buttons = vec![
        gbutton(app, "azworkspace-databases-bind", &format!("workspace-database-bind-{index}"), bind, may, NOT_ALLOWED),
        gbutton(app, "azworkspace-databases-rotate", &format!("workspace-database-rotate-{index}"), rotate, may, NOT_ALLOWED),
    ];
    // A page that uses it would stay on it: "Disconnect" of each page comes first.
    if database.bindings.is_empty() {
        buttons.push(gbutton(app, "azworkspace-databases-remove", &format!("workspace-database-remove-{index}"), remove, may, NOT_ALLOWED));
    }
    let head = pieces::flex_row(
        "gap: 12px; align-items: center; flex-wrap: wrap; min-width: 0px;",
        vec![
            pieces::column("gap: 1px; flex-grow: 1; min-width: 120px;", meta),
            controls(buttons),
        ],
    );
    let mut body = vec![head];
    for (bi, binding) in database.bindings.iter().enumerate() {
        body.push(binding_row(app, st, database, index, binding, bi, may));
    }
    pieces::column("gap: 8px; padding: 8px 12px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;", body)
        .with_id(format!("workspace-database-row-{index}").as_str())
}

/// The Databases page: the list, or the guide's row while the list is empty.
pub(crate) fn page(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, advanced: Option<Dom>) -> Dom {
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
    children.push(pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-databases"));
    if f.backends.databases.is_sample() {
        children.push(muted(&t("azworkspace-backend-sample")).with_id("workspace-databases-sample"));
    }
    children.extend(advanced);
    frame_page("workspace-page-databases", children)
}

// ---- the sheets ----

/// "Cancel" and the buttons after it.
fn foot(app: &RefAny, buttons: Vec<Dom>) -> Dom {
    let mut row = vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DatabasesAct::Back))];
    row.extend(buttons);
    controls(row)
}

/// The title (a key) and the content of a sheet of the databases.
pub(crate) fn sheet(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DatabaseSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        DatabaseSheet::Add => ("azworkspace-databases-add", add_form(st, f, app)),
        DatabaseSheet::Remove { id } => ("azworkspace-databases-remove", remove_ask(model, f, app, id)),
        DatabaseSheet::Bind { id } => ("azworkspace-databases-bind", bind_form(st, model, f, app, id)),
        DatabaseSheet::Unbind { id, host, alias } => ("azworkspace-databases-unbind", unbind_ask(model, f, app, id, host, alias)),
        DatabaseSheet::RotateSecret { id } => ("azworkspace-databases-rotate", rotate_form(st, model, f, app, id)),
        DatabaseSheet::Statements { host, .. } => ("azworkspace-databases-statements", statements_view(st, model, f, app, host)),
        DatabaseSheet::Audit { host, .. } => ("azworkspace-databases-audit", audit_view(st, f, app, host)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// The form that adds a database: name, address (never a password), optional secret name, optional
/// secret value (sent via stdin and wiped immediately), and optional initial site host.
fn add_form(st: &DatabasesUi, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.push(field(app, key(DatabaseField::Name), &st.drafts.name, "azworkspace-databases-name", "azworkspace-databases-name-ph", "workspace-database-name", "gap: 3px;"));
    rows.push(field(
        app,
        key(DatabaseField::Address),
        &st.drafts.address,
        "azworkspace-databases-address",
        "azworkspace-databases-address-ph",
        "workspace-database-address",
        "gap: 3px;",
    ));
    rows.push(field(
        app,
        key(DatabaseField::SecretName),
        &st.drafts.secret_name,
        "azworkspace-databases-secret-name",
        "azworkspace-databases-secret-name-ph",
        "workspace-database-secret-name",
        "gap: 3px;",
    ));
    rows.push(secret_field(
        app,
        key(DatabaseField::SecretValue),
        st.drafts.secret_value.expose(),
        "azworkspace-databases-secret-value",
        "azworkspace-databases-secret-value-ph",
        "workspace-database-secret-value",
        "gap: 3px;",
    ));
    rows.push(field(
        app,
        key(DatabaseField::BindHost),
        &st.drafts.bind_host,
        "azworkspace-databases-bind-host-opt",
        "azworkspace-databases-bind-host-ph",
        "workspace-database-bind-host",
        "gap: 3px;",
    ));
    rows.extend(access_choice(st, app));
    rows.push(foot(app, vec![go_button(st, app, "azworkspace-databases-add", "workspace-database-add-go", DatabasesAct::Add)]));
    rows
}

/// What the page may do with the database: read, or read and write. It starts on what the page says that it does, so there is nothing to choose
/// before a page is named.
fn access_choice(st: &DatabasesUi, app: &RefAny) -> Vec<Dom> {
    if st.host().is_empty() {
        return Vec::new();
    }
    let start = st.access.start(&st.host());
    let one = |access: DbAccess, id: &str| chip(app, &t(access.label_key()), id, act(DatabasesAct::Access(access)), start == Start::With(access));
    let mut rows = vec![
        heading(&t("azworkspace-databases-access")),
        pieces::flex_row("gap: 8px; flex-wrap: wrap;", vec![one(DbAccess::ReadOnly, "workspace-database-access-ro"), one(DbAccess::ReadWrite, "workspace-database-access-rw")]),
    ];
    let of = |key: &str, host: &str| t_args(key, &[("host", Arg::from(host))]);
    let line = match &st.access {
        AccessDraft::Open | AccessDraft::Chosen { .. } => None,
        AccessDraft::Asked { host } => Some(of("azworkspace-databases-access-asking", host)),
        AccessDraft::Said { host, need: SiteNeed::Reads } => Some(of("azworkspace-databases-access-reads", host)),
        AccessDraft::Said { host, need: SiteNeed::Writes } => Some(of("azworkspace-databases-access-writes", host)),
        AccessDraft::Said { host, need: SiteNeed::NotSaid } => Some(of("azworkspace-databases-access-not-said", host)),
        AccessDraft::NoAnswer { host: _, why } => Some(say(why)),
    };
    rows.extend(line.map(|line| muted(&line).with_id("workspace-database-access-says")));
    rows
}

/// The button of a form that binds a page. It waits while a page is named and nobody knows what it may do.
fn go_button(st: &DatabasesUi, app: &RefAny, label: &str, id: &str, go: DatabasesAct) -> Dom {
    match st.access.start(&st.host()) {
        Start::Waits if !st.host().is_empty() => idle_button(app, label, id, act(go), CHOOSE_ACCESS),
        Start::With(_) | Start::Waits => primary(app, label, id, act(go)),
    }
}

/// The question before a database leaves the list. Its provider keeps it.
fn remove_ask(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let name = model.database(id).map(|d| d.name.clone()).unwrap_or_default();
    let mut rows = vec![plain(&t_args("azworkspace-databases-remove-ask", &[("name", Arg::from(name.as_str()))]))];
    rows.extend(said_words(f.notice));
    rows.push(foot(app, vec![danger(app, "azworkspace-databases-remove", "workspace-database-remove-go", act(DatabasesAct::Remove(id.to_string())))]));
    rows
}

/// The question before a page loses its database.
fn unbind_ask(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str, host: &str, alias: &str) -> Vec<Dom> {
    let name = model.database(id).map(|d| d.name.clone()).unwrap_or_default();
    let mut rows = vec![plain(&t_args("azworkspace-databases-unbind-ask", &[("name", Arg::from(name.as_str())), ("host", Arg::from(host))]))];
    rows.extend(said_words(f.notice));
    let go = DatabasesAct::Unbind { id: id.to_string(), host: host.to_string(), alias: alias.to_string() };
    rows.push(foot(app, vec![danger(app, "azworkspace-databases-unbind", "workspace-database-unbind-go", act(go))]));
    rows
}

/// Form to bind a database to a Page site host, alias, and access mode.
fn bind_form(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let db_name = model.database(id).map(|d| d.name.clone()).unwrap_or_default();
    let mut rows = vec![muted(&t_args("azworkspace-databases-bind-for", &[("name", Arg::from(db_name.as_str()))]))];
    rows.extend(said_words(f.notice));
    let hosts: Vec<String> = model
        .pages
        .list
        .iter()
        .filter(|p| p.mode == PageMode::Proxy && valid_site_host(&p.address))
        .map(|p| p.address.clone())
        .collect();
    if !hosts.is_empty() {
        let chips: Vec<Dom> = hosts
            .iter()
            .enumerate()
            .map(|(i, host)| chip(app, host, &format!("workspace-database-pick-host-{i}"), act(DatabasesAct::PickHost(host.clone())), st.drafts.bind_host.eq_ignore_ascii_case(host)))
            .collect();
        rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", chips));
    }
    rows.push(field(
        app,
        key(DatabaseField::BindHost),
        &st.drafts.bind_host,
        "azworkspace-databases-bind-host",
        "azworkspace-databases-bind-host-ph",
        "workspace-database-bind-host",
        "gap: 3px;",
    ));
    rows.push(field(
        app,
        key(DatabaseField::BindAlias),
        &st.drafts.bind_alias,
        "azworkspace-databases-bind-alias",
        "azworkspace-databases-bind-alias-ph",
        "workspace-database-bind-alias",
        "gap: 3px;",
    ));
    rows.extend(access_choice(st, app));
    rows.push(foot(app, vec![go_button(st, app, "azworkspace-databases-bind-go", "workspace-database-bind-go", DatabasesAct::Bind)]));
    rows
}

/// Form to set or rotate a secret value on the sites of a database (strictly via stdin, wiped immediately).
fn rotate_form(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    let hosts: Vec<&str> = model.database(id).map(|db| db.bindings.iter().map(|b| b.host.as_str()).collect()).unwrap_or_default();
    if hosts.is_empty() {
        rows.push(field(
            app,
            key(DatabaseField::BindHost),
            &st.drafts.bind_host,
            "azworkspace-databases-bind-host",
            "azworkspace-databases-bind-host-ph",
            "workspace-database-bind-host",
            "gap: 3px;",
        ));
    } else {
        rows.push(plain(&t_args("azworkspace-databases-rotate-sites", &[("hosts", Arg::from(hosts.join(", ").as_str()))])).with_id("workspace-database-rotate-sites"));
    }
    rows.push(field(
        app,
        key(DatabaseField::SecretName),
        &st.drafts.secret_name,
        "azworkspace-databases-secret-name",
        "azworkspace-databases-secret-name-ph",
        "workspace-database-secret-name",
        "gap: 3px;",
    ));
    rows.push(secret_field(
        app,
        key(DatabaseField::SecretValue),
        st.drafts.secret_value.expose(),
        "azworkspace-databases-secret-value",
        "azworkspace-databases-secret-value-ph",
        "workspace-database-secret-value",
        "gap: 3px;",
    ));
    rows.push(foot(app, vec![primary(app, "azworkspace-databases-rotate-go", "workspace-database-rotate-go", act(DatabasesAct::RotateSecret))]));
    rows
}

fn statement_row(app: &RefAny, host: &str, row: &StatementRow, index: usize, may: bool) -> Dom {
    let tint = match row.state {
        StatementState::Approved => GREEN,
        StatementState::Pending => YELLOW,
        StatementState::Disabled | StatementState::Refused => GREY,
    };
    let meta = pieces::column(
        "gap: 2px; flex-grow: 1; min-width: 120px;",
        vec![
            pieces::flex_row(
                "gap: 6px; align-items: center; flex-wrap: wrap;",
                vec![
                    pieces::block("font-weight: bold; font-size: 13px;", pieces::text(row.handle.as_str())),
                    tag(&t(row.state.label_key()), tint),
                ],
            ),
            muted(&t_args(
                "azworkspace-databases-stmt-meta",
                &[("alias", Arg::from(row.alias.as_str())), ("kind", Arg::from(row.kind.as_str())), ("hits", Arg::from(row.hits))],
            )),
        ],
    );
    let mut actions = Vec::new();
    let (approve, disable) = match row.state {
        StatementState::Pending => (true, true),
        StatementState::Approved => (false, true),
        StatementState::Disabled => (true, false),
        // The server refuses both.
        StatementState::Refused => (false, false),
    };
    if approve {
        actions.push(gbutton(
            app,
            "azworkspace-databases-stmt-approve",
            &format!("workspace-database-stmt-approve-{index}"),
            act(DatabasesAct::ApproveStatement { host: host.to_string(), statement: row.id.clone() }),
            may,
            NOT_ALLOWED,
        ));
    }
    if disable {
        actions.push(gbutton(
            app,
            "azworkspace-databases-stmt-disable",
            &format!("workspace-database-stmt-disable-{index}"),
            act(DatabasesAct::DisableStatement { host: host.to_string(), statement: row.id.clone() }),
            may,
            NOT_ALLOWED,
        ));
    }
    pieces::flex_row(
        "gap: 8px; align-items: center; flex-wrap: wrap; padding: 6px 8px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px; min-width: 0px;",
        vec![meta, controls(actions)],
    )
    .with_id(format!("workspace-database-stmt-{index}").as_str())
}

/// Statements sheet: lists relay statements with Approve and Disable buttons.
fn statements_view(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, host: &str) -> Vec<Dom> {
    let may = f.may_manage_servers(model);
    let mut rows = vec![
        muted(host),
        controls(vec![button(app, "azworkspace-databases-refresh", "workspace-database-statements-refresh", act(DatabasesAct::LoadStatements { host: host.to_string() }))]),
    ];
    rows.extend(said_words(f.notice));
    match st.statements.get(host) {
        Some(list) if !list.is_empty() => {
            for (i, stmt) in list.iter().enumerate() {
                rows.push(statement_row(app, host, stmt, i, may));
            }
        }
        Some(_) => rows.push(muted(&t("azworkspace-databases-statements-empty"))),
        None => rows.push(muted(&t("azworkspace-databases-statements-loading"))),
    }
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-cancel", act(DatabasesAct::Back))]));
    rows
}

fn chain_banner(summary: Option<&AuditSummary>, verify: Option<&AuditVerify>) -> Dom {
    let (broken_at, intact) = match (verify, summary) {
        (Some(v), _) => (v.broken_at, v.chain_intact_up_to),
        (None, Some(s)) => (s.broken_at, s.chain_intact_up_to),
        // no answer is no green light
        (None, None) => return muted(&t("azworkspace-databases-audit-unread")).with_id("workspace-database-audit-status"),
    };
    let (level, text) = if let Some(seq) = broken_at {
        (Level::Fail, t_args("azworkspace-databases-audit-tampered", &[("seq", Arg::from(seq))]))
    } else if let Some(seq) = intact {
        (Level::Ok, t_args("azworkspace-databases-audit-intact", &[("seq", Arg::from(seq))]))
    } else {
        (Level::Ok, t("azworkspace-databases-audit-empty"))
    };
    pieces::flex_row("gap: 8px; align-items: center;", vec![dot(level), plain(&text).with_id("workspace-database-audit-status")])
}

/// The most lines of the log that are drawn at once.
const AUDIT_LINES: usize = 200;

/// The filter of the log: a word, the result, the time.
fn audit_filter(st: &DatabasesUi, app: &RefAny) -> Vec<Dom> {
    let result = |wanted: LogOf, label: &str, id: &str| chip(app, &t(label), id, act(DatabasesAct::AuditResult(wanted)), st.audit_result == wanted);
    let since = |from: LogSince, label: &str, id: &str| chip(app, &t(label), id, act(DatabasesAct::AuditSince(from)), st.audit_since == from);
    vec![
        field(app, key(DatabaseField::AuditFilter), &st.drafts.audit_filter, "azworkspace-databases-audit-filter", "azworkspace-databases-audit-filter-ph", "workspace-database-audit-filter", "gap: 3px;"),
        pieces::flex_row(
            "gap: 6px; flex-wrap: wrap;",
            vec![
                result(LogOf::All, "azworkspace-databases-audit-all", "workspace-database-audit-result-all"),
                result(LogOf::Ran, "azworkspace-databases-audit-ran", "workspace-database-audit-result-ran"),
                result(LogOf::Stopped, "azworkspace-databases-audit-stopped", "workspace-database-audit-result-stopped"),
            ],
        ),
        pieces::flex_row(
            "gap: 6px; flex-wrap: wrap;",
            vec![
                since(LogSince::Ever, "azworkspace-databases-audit-any-time", "workspace-database-audit-since-all"),
                since(LogSince::Hour, "azworkspace-databases-audit-hour", "workspace-database-audit-since-hour"),
                since(LogSince::Day, "azworkspace-databases-audit-day", "workspace-database-audit-since-day"),
                since(LogSince::Week, "azworkspace-databases-audit-week", "workspace-database-audit-since-week"),
            ],
        ),
    ]
}

/// Audit sheet: displays hash chain status, Verify, Export JSON / CSV, and entries.
fn audit_view(st: &DatabasesUi, f: &Facts<'_>, app: &RefAny, host: &str) -> Vec<Dom> {
    let summary = st.audit.get(host);
    let verify = st.audit_verify.get(host);
    let mut rows = vec![
        muted(host),
        chain_banner(summary, verify),
        controls(vec![
            primary(app, "azworkspace-databases-audit-verify", "workspace-database-audit-verify", act(DatabasesAct::VerifyAudit { host: host.to_string() })),
            button(app, "azworkspace-databases-audit-export-json", "workspace-database-audit-export-json", act(DatabasesAct::ExportAudit { host: host.to_string(), format: AuditFormat::Json })),
            button(app, "azworkspace-databases-audit-export-csv", "workspace-database-audit-export-csv", act(DatabasesAct::ExportAudit { host: host.to_string(), format: AuditFormat::Csv })),
            button(app, "azworkspace-databases-refresh", "workspace-database-audit-refresh", act(DatabasesAct::LoadAudit { host: host.to_string() })),
        ]),
    ];
    rows.extend(said_words(f.notice));
    if let Some(summary) = summary {
        if summary.entries.is_empty() {
            rows.push(muted(&t("azworkspace-databases-audit-empty")));
        } else {
            rows.extend(audit_filter(st, app));
            let shown = st.audit_shown(host, f.now);
            rows.push(muted(&t_args("azworkspace-databases-audit-shown", &[("shown", Arg::from(shown.len())), ("all", Arg::from(summary.entries.len()))])).with_id("workspace-database-audit-shown"));
            for (i, entry) in shown.into_iter().take(AUDIT_LINES).enumerate() {
                let short_hash: String = entry.hash.chars().take(12).collect();
                let action = [Some(&entry.action), entry.statement_id.as_ref()].into_iter().flatten().map(String::as_str).collect::<Vec<_>>().join(" ");
                let outcome = [Some(&entry.outcome), entry.reason.as_ref()].into_iter().flatten().filter(|word| !word.is_empty()).map(String::as_str).collect::<Vec<_>>().join(", ");
                let line = t_args(
                    "azworkspace-databases-audit-entry",
                    &[
                        ("seq", Arg::from(entry.seq)),
                        ("time", Arg::from(when(entry.at).as_str())),
                        ("action", Arg::from(action.as_str())),
                        ("outcome", Arg::from(outcome.as_str())),
                        ("hash", Arg::from(short_hash.as_str())),
                    ],
                );
                rows.push(plain(&line).with_id(format!("workspace-database-audit-entry-{i}").as_str()));
            }
        }
    } else if f.running > 0 {
        rows.push(muted(&t("azworkspace-databases-audit-loading")));
    }
    if let Some((_, exported)) = &st.exported {
        rows.push(code_block("workspace-database-audit-exported", exported));
    }
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-cancel", act(DatabasesAct::Back))]));
    rows
}
