//! The Databases page and the sheets that go with it.
//!
//! Shows each provider-hosted database, its engine and host, optional secret name, bound page sites
//! with health status and Check / Statements / Audit actions, plus Bind site, Rotate secret,
//! and Remove buttons. While there is no database the page is the button that adds one.

use azul::prelude::*;
use azul_appkit::{
    commands::Choice,
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    databases::{Database, DbAccess, Engine, SiteBinding, PASSWORD_NAME},
    databases_backend::{AuditFormat, AuditSummary, AuditVerify, DbHealth, SiteNeed, StatementRow, StatementState},
    words::Words,
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_commands,
    ws_databases::{AccessDraft, Advanced, DatabaseField, DatabaseSheet, DatabasesAct, DatabasesUi, LogOf, LogSince, Sites, Start, CHOOSE_ACCESS},
    ws_graphs::when,
    ws_group_sheets::said_words,
    ws_groups_ui::{advanced_toggle, chip, gbutton, icon, tag, GREEN, GREY, YELLOW},
    ws_look::{button, code_block, controls, danger, dot, field, frame_page, heading, idle_button, muted, plain, pressable, primary, say, secret_field},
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

/// The Databases page: the list, or the button that adds the first one.
pub(crate) fn page(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, advanced: Option<Dom>) -> Dom {
    let may = f.may_manage_servers(model);
    let add = act(DatabasesAct::Sheet(DatabaseSheet::Add));
    let list = &model.databases.list;
    if list.is_empty() {
        let add = if may { primary(app, "azworkspace-databases-add", "workspace-databases-start", add) } else { idle_button(app, "azworkspace-databases-add", "workspace-databases-start", add, NOT_ALLOWED) };
        return frame_page("workspace-page-databases", vec![controls(vec![add]).with_id("workspace-databases-empty")]);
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

/// "Cancel" and the buttons after it, at the right end: the main one is the last.
fn foot(app: &RefAny, buttons: Vec<Dom>) -> Dom {
    let mut row = vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DatabasesAct::Back))];
    row.extend(buttons);
    at_the_end(row)
}

fn at_the_end(buttons: Vec<Dom>) -> Dom {
    pieces::flex_row("gap: 8px; flex-wrap: wrap; justify-content: flex-end; padding-top: 4px;", buttons)
}

/// The title (a key) and the content of a sheet of the databases.
pub(crate) fn sheet(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DatabaseSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        DatabaseSheet::Add => ("azworkspace-databases-add", add_form(st, model, f, app)),
        DatabaseSheet::Remove { id } => ("azworkspace-databases-remove", remove_ask(model, f, app, id)),
        DatabaseSheet::Bind { id } => ("azworkspace-databases-bind", bind_form(st, model, f, app, id)),
        DatabaseSheet::Unbind { id, host, alias } => ("azworkspace-databases-unbind", unbind_ask(model, f, app, id, host, alias)),
        DatabaseSheet::RotateSecret { id } => ("azworkspace-databases-rotate", rotate_form(st, model, f, app, id)),
        DatabaseSheet::Statements { host, .. } => ("azworkspace-databases-statements", statements_view(st, model, f, app, host)),
        DatabaseSheet::Audit { host, .. } => ("azworkspace-databases-audit", audit_view(st, f, app, host)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// A field of a form, as wide as `css` says.
fn typed(app: &RefAny, which: DatabaseField, value: &str, label: &str, placeholder: &str, id: &str, css: &str) -> Dom {
    field(app, key(which), value, label, placeholder, id, &format!("gap: 3px; min-width: 0px; {css}"))
}

/// The form that adds a database: its kind first, then where it is and who signs in, then the website that uses it. The two names stand under
/// "Advanced", since the program has one for each.
fn add_form(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let connection = &st.drafts.connection;
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    let kinds: Vec<Choice<Act>> = Engine::OFFERED.iter().map(|kind| Choice::new(format!("workspace-database-kind-{}", kind.cli_name()), kind.label(), act(DatabasesAct::Kind(*kind)))).collect();
    let chosen = Engine::OFFERED.iter().position(|kind| *kind == connection.engine);
    rows.push(heading(&t("azworkspace-databases-kind")));
    rows.push(ws_commands::choice(app, "workspace-database-kind", "azworkspace-databases-kind", &kinds, chosen));
    let port = connection.engine.usual_port().to_string();
    let port = if connection.port.is_empty() { &port } else { &connection.port };
    let half = "flex: 1 1 140px;";
    let side_by_side = |fields: Vec<Dom>| pieces::flex_row("gap: 8px; align-items: flex-end; flex-wrap: wrap; min-width: 0px;", fields);
    rows.push(side_by_side(vec![
        typed(app, DatabaseField::Server, &connection.server, "azworkspace-databases-server", "azworkspace-databases-server-ph", "workspace-database-server", "flex: 1 1 200px;"),
        typed(app, DatabaseField::Port, port, "azworkspace-databases-port", "azworkspace-databases-port", "workspace-database-port", "flex: 0 0 90px;"),
    ]));
    match connection.engine {
        Engine::Postgres | Engine::MySql => rows.push(side_by_side(vec![
            typed(app, DatabaseField::Database, &connection.database, "azworkspace-databases-database", "azworkspace-databases-database-ph", "workspace-database-database", half),
            typed(app, DatabaseField::User, &connection.user, "azworkspace-databases-user", "azworkspace-databases-user-ph", "workspace-database-user", half),
        ])),
        Engine::LibSql => {}
    }
    rows.push(password(st, app, connection.engine));
    rows.extend(site_list(st, model, app, connection.engine, None));
    rows.extend(access_choice(st, app));
    let name = if st.drafts.name.is_empty() { model.free_database_name(&connection.name()) } else { st.drafts.name.clone() };
    rows.extend(advanced(
        st,
        app,
        || vec![typed(app, DatabaseField::Name, &name, "azworkspace-databases-name", "azworkspace-databases-name-ph", "workspace-database-name", ""), password_name(st, app)],
    ));
    rows.push(foot(app, vec![go_button(st, app, None, "azworkspace-databases-add", "workspace-database-add-go", DatabasesAct::Add)]));
    rows
}

/// The password of the database user; Turso calls it a token.
fn password(st: &DatabasesUi, app: &RefAny, engine: Engine) -> Dom {
    let label = match engine {
        Engine::Postgres | Engine::MySql => "azworkspace-databases-password",
        Engine::LibSql => "azworkspace-databases-token",
    };
    secret_field(app, key(DatabaseField::SecretValue), st.drafts.secret_value.expose(), label, "azworkspace-databases-secret-value-ph", "workspace-database-secret-value", "gap: 3px;")
}

/// The name that the password has on the servers.
fn password_name(st: &DatabasesUi, app: &RefAny) -> Dom {
    let name: &str = if st.drafts.secret_name.is_empty() { PASSWORD_NAME } else { &st.drafts.secret_name };
    typed(app, DatabaseField::SecretName, name, "azworkspace-databases-secret-name", "azworkspace-databases-secret-name-ph", "workspace-database-secret-name", "")
}

/// What the program fills in by itself, behind its button.
fn advanced(st: &DatabasesUi, app: &RefAny, fields: impl FnOnce() -> Vec<Dom>) -> Vec<Dom> {
    let toggle = |is_open: bool, next: Advanced| advanced_toggle(app, "workspace-database-advanced", is_open, 0, act(DatabasesAct::Advanced(next)));
    match st.advanced {
        Advanced::Hidden => vec![toggle(false, Advanced::Shown)],
        Advanced::Shown => {
            let mut rows = vec![toggle(true, Advanced::Hidden)];
            rows.extend(fields());
            rows
        }
    }
}

/// A line of the list of websites: the round mark of one out of many, or grey with the reason.
fn site_row(app: &RefAny, text: &str, id: &str, is_chosen: bool, held: Option<&Words>, go: Act) -> Dom {
    const LINE: &str = "gap: 8px; padding: 6px 10px; min-height: 36px; min-width: 0px; box-sizing: border-box; flex-shrink: 0;";
    let mark = icon(if is_chosen { "radio_button_checked" } else { "radio_button_unchecked" });
    let name = pieces::block("font-size: 13px; flex: 1 1 0px; min-width: 0px;", pieces::text(text));
    match held {
        Some(why) => pieces::flex_row(&format!("{LINE} opacity: 0.6;"), vec![mark, name, muted(&say(why))]),
        None => pressable(app, pieces::flex_row(&format!("{LINE} cursor: pointer;"), vec![mark, name]), text, go),
    }
    .with_id(id)
}

/// The websites that can use a database of the kind `engine`. `own` is the database when it is in the list already; a new one can also be added
/// without a website.
fn site_list(st: &DatabasesUi, model: &Workspace, app: &RefAny, engine: Engine, own: Option<&str>) -> Vec<Dom> {
    let chosen = st.host();
    let pick = |host: &str| act(DatabasesAct::PickHost(host.to_string()));
    let lines = st.lines(model, engine, own);
    let mut sites = Vec::new();
    if own.is_none() {
        sites.push(site_row(app, &t("azworkspace-databases-site-none"), "workspace-database-site-none", chosen.is_empty(), None, pick("")));
    }
    sites.extend(lines.iter().enumerate().map(|(i, line)| site_row(app, &line.host, &format!("workspace-database-site-{i}"), chosen == line.host, line.held.as_ref(), pick(&line.host))));
    let mut rows = vec![heading(&t("azworkspace-databases-site"))];
    if !sites.is_empty() {
        rows.push(pieces::column("max-height: 200px; overflow-y: auto; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;", sites).with_id("workspace-database-sites"));
    }
    let says = match &st.sites {
        Sites::Asked => Some(t("azworkspace-databases-sites-asking")),
        Sites::NoAnswer(why) => Some(say(why)),
        Sites::Said(_) if lines.is_empty() => Some(t("azworkspace-databases-no-sites")),
        Sites::NotAsked | Sites::Said(_) => None,
    };
    rows.extend(says.map(|says| muted(&says).with_id("workspace-database-sites-say")));
    rows
}

/// What the website may do with the database: read, or read and write. It starts on what the website says that it does, so there is nothing to
/// choose before one is picked.
fn access_choice(st: &DatabasesUi, app: &RefAny) -> Vec<Dom> {
    const BOTH: [(DbAccess, &str); 2] = [(DbAccess::ReadOnly, "workspace-database-access-ro"), (DbAccess::ReadWrite, "workspace-database-access-rw")];
    let host = st.host();
    if host.is_empty() {
        return Vec::new();
    }
    let options: Vec<Choice<Act>> = BOTH.iter().map(|(access, id)| Choice::new(*id, access.label_key(), act(DatabasesAct::Access(*access)))).collect();
    let chosen = match st.start(&host) {
        Start::With(access) => BOTH.iter().position(|(one, _)| *one == access),
        Start::Waits => None,
    };
    let mut rows = vec![heading(&t("azworkspace-databases-access")), ws_commands::choice(app, "workspace-database-access", "azworkspace-databases-access", &options, chosen)];
    let says = match (&st.access, &st.sites) {
        (AccessDraft::Chosen { host: of, access: _ }, _) if *of == host => None,
        (_, Sites::Asked) => Some("azworkspace-databases-access-asking"),
        (_, Sites::NotAsked | Sites::Said(_) | Sites::NoAnswer(_)) => Some(match st.said_of(&host).map(|site| site.need) {
            Some(SiteNeed::Reads) => "azworkspace-databases-access-reads",
            Some(SiteNeed::Writes) => "azworkspace-databases-access-writes",
            Some(SiteNeed::NotSaid) | None => "azworkspace-databases-access-not-said",
        }),
    };
    rows.extend(says.map(|key| muted(&t_args(key, &[("host", Arg::from(host.as_str()))])).with_id("workspace-database-access-says")));
    rows
}

/// The button of a form that binds a website. It waits while nobody knows what the website may do, and while a database that is in the list
/// already (`own`) has none chosen.
fn go_button(st: &DatabasesUi, app: &RefAny, own: Option<&str>, label: &str, id: &str, go: DatabasesAct) -> Dom {
    let host = st.host();
    match (st.start(&host), own) {
        (_, Some(_)) if host.is_empty() => idle_button(app, label, id, act(go), "azworkspace-databases-choose-site"),
        (Start::Waits, _) if !host.is_empty() => idle_button(app, label, id, act(go), CHOOSE_ACCESS),
        (Start::With(_) | Start::Waits, _) => primary(app, label, id, act(go)),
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

/// The form that gives a website this database. The first website brings the password to its servers.
fn bind_form(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let Some(database) = model.database(id) else { return vec![foot(app, Vec::new())] };
    let mut rows = vec![muted(&t_args("azworkspace-databases-bind-for", &[("name", Arg::from(database.name.as_str()))]))];
    rows.extend(said_words(f.notice));
    rows.extend(site_list(st, model, app, database.engine, Some(id)));
    rows.extend(access_choice(st, app));
    if database.bindings.is_empty() {
        rows.push(password(st, app, database.engine));
    }
    let alias: &str = if st.drafts.bind_alias.is_empty() { "main" } else { &st.drafts.bind_alias };
    rows.extend(advanced(
        st,
        app,
        || vec![typed(app, DatabaseField::BindAlias, alias, "azworkspace-databases-bind-alias", "azworkspace-databases-bind-alias-ph", "workspace-database-bind-alias", "")],
    ));
    rows.push(foot(app, vec![go_button(st, app, Some(id), "azworkspace-databases-bind-go", "workspace-database-bind-go", DatabasesAct::Bind)]));
    rows
}

/// The form that brings a new password to the websites of a database, or to the one that is chosen while none uses it.
fn rotate_form(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let Some(database) = model.database(id) else { return vec![foot(app, Vec::new())] };
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    let hosts: Vec<&str> = database.bindings.iter().map(|binding| binding.host.as_str()).collect();
    if hosts.is_empty() {
        rows.extend(site_list(st, model, app, database.engine, Some(id)));
    } else {
        rows.push(plain(&t_args("azworkspace-databases-rotate-sites", &[("hosts", Arg::from(hosts.join(", ").as_str()))])).with_id("workspace-database-rotate-sites"));
    }
    rows.push(password(st, app, database.engine));
    rows.extend(advanced(st, app, || vec![password_name(st, app)]));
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
    rows.push(at_the_end(vec![button(app, "azworkspace-close", "workspace-sheet-cancel", act(DatabasesAct::Back))]));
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
    rows.push(at_the_end(vec![button(app, "azworkspace-close", "workspace-sheet-cancel", act(DatabasesAct::Back))]));
    rows
}
