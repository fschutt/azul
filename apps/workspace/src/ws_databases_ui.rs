//! The Databases page and the sheets that go with it.
//!
//! Shows each provider-hosted database, its engine and host, optional secret name, bound page sites
//! with health status and Check / Statements / Audit / Unbind actions, plus Bind site, Rotate secret,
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
    databases_backend::{AuditFormat, AuditSummary, AuditVerify, DbHealth, StatementRow, StatementState},
    pages::PageMode,
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_databases::{DatabaseField, DatabaseSheet, DatabasesAct, DatabasesUi},
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton, tag, GREEN, GREY, YELLOW},
    ws_guide::Step,
    ws_look::{button, code_block, controls, danger, dot, field, frame_page, heading, idle_button, muted, plain, primary, secret_field},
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
            act(DatabasesAct::Unbind { id: database.id.clone(), host: binding.host.clone(), alias: binding.alias.clone() }),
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
    let head = pieces::flex_row(
        "gap: 12px; align-items: center; flex-wrap: wrap; min-width: 0px;",
        vec![
            pieces::column("gap: 1px; flex-grow: 1; min-width: 120px;", meta),
            controls(vec![
                gbutton(app, "azworkspace-databases-bind", &format!("workspace-database-bind-{index}"), bind, may, NOT_ALLOWED),
                gbutton(app, "azworkspace-databases-rotate", &format!("workspace-database-rotate-{index}"), rotate, may, NOT_ALLOWED),
                gbutton(app, "azworkspace-databases-remove", &format!("workspace-database-remove-{index}"), remove, may, NOT_ALLOWED),
            ]),
        ],
    );
    let mut body = vec![head];
    for (bi, binding) in database.bindings.iter().enumerate() {
        body.push(binding_row(app, st, database, index, binding, bi, may));
    }
    pieces::column("gap: 8px; padding: 8px 12px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;", body)
        .with_id(format!("workspace-database-row-{index}").as_str())
}

/// The Databases page: the list, or the guide's row while there is no database at all. `own`: the ones on servers of the workspace, and whether
/// there is one.
pub(crate) fn page(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, own: Option<(Dom, bool)>, advanced: Option<Dom>) -> Dom {
    let may = f.may_manage_servers(model);
    let add = act(DatabasesAct::Sheet(DatabaseSheet::Add));
    let list = &model.databases.list;
    let (own, has_own) = own.map_or((None, false), |(part, has_one)| (Some(part), has_one));
    if list.is_empty() && !has_own {
        let start = if may {
            primary(app, "azworkspace-guide-start", "workspace-databases-start", add)
        } else {
            idle_button(app, "azworkspace-guide-start", "workspace-databases-start", add, NOT_ALLOWED)
        };
        let guide = pieces::column(CARD, vec![pieces::block("font-weight: bold;", pieces::text(t(Step::Database.title()))), start]).with_id("workspace-databases-empty");
        return frame_page("workspace-page-databases", std::iter::once(cards("workspace-databases-guide", vec![guide])).chain(own).collect());
    }
    let rows: Vec<Dom> = list.iter().enumerate().map(|(index, database)| row(app, st, database, index, may)).collect();
    let mut children = vec![controls(vec![gbutton(app, "azworkspace-databases-add", "workspace-database-add", add, may, NOT_ALLOWED)])];
    children.extend(said_words(f.notice));
    children.push(pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-databases"));
    if f.backends.databases.is_sample() {
        children.push(muted(&t("azworkspace-backend-sample")).with_id("workspace-databases-sample"));
    }
    children.extend(own);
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
    rows.push(muted(&t("azworkspace-databases-secret-note")));
    rows.push(field(
        app,
        key(DatabaseField::BindHost),
        &st.drafts.bind_host,
        "azworkspace-databases-bind-host-opt",
        "azworkspace-databases-bind-host-ph",
        "workspace-database-bind-host",
        "gap: 3px;",
    ));
    rows.push(foot(app, vec![primary(app, "azworkspace-databases-add", "workspace-database-add-go", act(DatabasesAct::Add))]));
    rows
}

/// The question before a database leaves the list. Its provider keeps it.
fn remove_ask(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let name = model.database(id).map(|d| d.name.clone()).unwrap_or_default();
    let mut rows = vec![plain(&t_args("azworkspace-databases-remove-ask", &[("name", Arg::from(name.as_str()))]))];
    rows.extend(said_words(f.notice));
    rows.push(foot(app, vec![danger(app, "azworkspace-databases-remove", "workspace-database-remove-go", act(DatabasesAct::Remove(id.to_string())))]));
    rows
}

/// Form to bind a database to a Page site host, alias, and access mode.
fn bind_form(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let db_name = model.database(id).map(|d| d.name.clone()).unwrap_or_default();
    // A WordPress on a database with foreign tables, or one that waits for its old posts, is the first thing that goes wrong.
    let mut rows = vec![muted(&t_args("azworkspace-databases-bind-for", &[("name", Arg::from(db_name.as_str()))])), plain(&t("azworkspace-databases-bind-empty")).with_id("workspace-database-bind-empty")];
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
    rows.push(heading(&t("azworkspace-databases-access")));
    rows.push(pieces::flex_row(
        "gap: 8px; flex-wrap: wrap;",
        vec![
            chip(app, &t(DbAccess::ReadOnly.label_key()), "workspace-database-access-ro", act(DatabasesAct::Access(DbAccess::ReadOnly)), st.access == DbAccess::ReadOnly),
            chip(app, &t(DbAccess::ReadWrite.label_key()), "workspace-database-access-rw", act(DatabasesAct::Access(DbAccess::ReadWrite)), st.access == DbAccess::ReadWrite),
        ],
    ));
    rows.push(foot(app, vec![primary(app, "azworkspace-databases-bind-go", "workspace-database-bind-go", act(DatabasesAct::Bind))]));
    rows
}

/// Form to set or rotate a secret value on a site host (strictly via stdin, wiped immediately).
fn rotate_form(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows = vec![muted(&t("azworkspace-databases-secret-note"))];
    rows.extend(said_words(f.notice));
    if let Some(db) = model.database(id) {
        if !db.bindings.is_empty() {
            let chips: Vec<Dom> = db
                .bindings
                .iter()
                .enumerate()
                .map(|(i, b)| chip(app, &b.host, &format!("workspace-database-rotate-host-{i}"), act(DatabasesAct::PickHost(b.host.clone())), st.drafts.bind_host.eq_ignore_ascii_case(&b.host)))
                .collect();
            rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", chips));
        }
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
        StatementState::Disabled => GREY,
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
    if row.state != StatementState::Approved {
        actions.push(gbutton(
            app,
            "azworkspace-databases-stmt-approve",
            &format!("workspace-database-stmt-approve-{index}"),
            act(DatabasesAct::ApproveStatement { host: host.to_string(), statement: row.id.clone() }),
            may,
            NOT_ALLOWED,
        ));
    }
    if row.state != StatementState::Disabled {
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
    let (broken_at, intact) = match verify {
        Some(v) => (v.broken_at, v.chain_intact_up_to),
        None => match summary {
            Some(s) => (s.broken_at, s.chain_intact_up_to),
            None => (None, None),
        },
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
            for (i, entry) in summary.entries.iter().enumerate() {
                let short_hash: String = entry.hash.chars().take(12).collect();
                let line = t_args(
                    "azworkspace-databases-audit-entry",
                    &[
                        ("seq", Arg::from(entry.seq)),
                        ("action", Arg::from(entry.action.as_str())),
                        ("outcome", Arg::from(entry.outcome.as_str())),
                        ("hash", Arg::from(short_hash.as_str())),
                    ],
                );
                rows.push(plain(&line).with_id(format!("workspace-database-audit-entry-{i}").as_str()));
            }
        }
    } else {
        rows.push(muted(&t("azworkspace-databases-audit-loading")));
    }
    if let Some((_, exported)) = &st.exported {
        rows.push(code_block("workspace-database-audit-exported", exported));
    }
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-cancel", act(DatabasesAct::Back))]));
    rows
}
