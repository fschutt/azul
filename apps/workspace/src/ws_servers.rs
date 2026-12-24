//! Servers: the list of the company's servers with what each is used for and how it stands, what
//! was installed on the open one, its keys and what its health lines say, and the log of what was
//! done. And the sheets that add a server by its key: the form, the key
//! (made or pasted), and the question "Is this your server?" with the key the server shows.
//!
//! The private key is never shown and never written to the workspace file: the form shows the
//! public half, the fingerprint of the server is the user's to confirm, and a key that changed
//! is a red line, never a silent accept.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    commands::{Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Server, ServerRole, StepStatus},
    checks::Level,
    half::{Stand, Thing},
    stalwart_plan::StepId,
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::Act,
    ws_commands::{again, card_bar, page_bar, row_dots, with_menu, BUSY},
    ws_group_sheets::said,
    ws_half,
    ws_lines::{self, Line},
    ws_look::{self, area, button, card, code, controls, dot, field, heading, line_row, muted, frame_page, plain, pressable, primary},
    ws_nav::View,
    ws_domains::ago,
    Manager,
};

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// The words of a role.
fn role_words(role: ServerRole) -> &'static str {
    match role {
        ServerRole::Mail => "azworkspace-role-mail",
        ServerRole::Pages => "azworkspace-role-pages",
        ServerRole::Runner => "azworkspace-role-runner",
    }
}

/// How a server stands: its worst level and the words that say it.
fn standing(server: &Server) -> (Level, String) {
    let worst = server.checks.iter().map(|c| c.level).max().unwrap_or(Level::Ok);
    let open = server.checks.iter().filter(|c| c.level != Level::Ok).count();
    match worst {
        Level::Ok => (Level::Ok, t("azworkspace-server-works")),
        Level::Warn => (Level::Warn, t_args("azworkspace-server-look", &[("count", Arg::from(open))])),
        Level::Fail => (Level::Fail, t("azworkspace-server-trouble")),
    }
}

/// The page of the open view.
pub(crate) fn page(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    match m.ws.view() {
        View::Activity => activity(&m.ws),
        _ => list(&m.ws, app, lines),
    }
}

// ---- the list ----

fn list(ws: &Ws, app: &RefAny, lines: &[Line]) -> Dom {
    let head = Commands::of("workspace-servers", t("azworkspace-section-servers"))
        .main(Command::new("workspace-server-add", "azworkspace-server-add", "add", Act::AddServerSheet))
        .sign(again("workspace-servers-check", "azworkspace-check-now", Act::CheckNow).held_while(ws.running > 0, BUSY));
    let mut children = vec![page_bar(app, &head)];
    if ws.workspace.servers.is_empty() {
        children.push(card("workspace-servers-none", vec![plain(&t("azworkspace-servers-none"))]));
    }
    for server in &ws.workspace.servers {
        children.push(server_row(ws, app, server, ws.server_open.as_deref() == Some(server.id.as_str())));
        if ws.server_open.as_deref() == Some(server.id.as_str()) {
            children.push(detail(ws, app, server, lines));
        }
    }
    children.extend(crate::ws_vm_page::earlier(ws, app));
    frame_page("workspace-page-servers", children)
}

/// What can be done with one server. A server whose key nobody confirmed yet is asked for it by the same look. One that an earlier
/// version ordered can be deleted at its provider.
fn server_commands(ws: &Ws, server: &Server) -> Commands<Act> {
    let id = &server.id;
    let check = if server.host_key.is_some() { "azworkspace-check-now" } else { "azworkspace-server-confirm" };
    Commands::of(format!("workspace-server-{id}"), server.name.as_str())
        .main(again("workspace-server-check", check, Act::CheckServer(id.clone())).held_while(ws.running > 0, BUSY))
        .with(Command::new("workspace-server-change", "azworkspace-server-change", "edit", Act::ChangeServerSheet(id.clone())).held_while(ws.running > 0, BUSY))
        .danger(Command::new("workspace-server-remove", "azworkspace-server-remove", "delete", Act::Ask(Box::new(Act::RemoveServer(id.clone())))))
        .danger_some(crate::ws_vm_delete::order_of(ws, server).map(|intent| crate::ws_vm_delete::end_command(ws, intent)))
}

/// One server: how it stands in one row, which opens its detail, and below it what it needs or the press that is left.
fn server_row(ws: &Ws, app: &RefAny, server: &Server, open: bool) -> Dom {
    let thing = Thing::Server(server.id.clone());
    let id = format!("workspace-server-{}", server.id);
    let stand = ws.workspace.stand(&thing).unwrap_or(Stand::Unused);
    let looked = (!ws_lines::never_looked(server)).then(|| standing(server));
    let mark = match (&stand, &looked) {
        (Stand::Ready, Some((level, _))) => dot(*level),
        (Stand::Ready, None) => ws_look::grey_dot(),
        (Stand::Needs(_) | Stand::Behind(_) | Stand::Asks(_) | Stand::Failed(_) | Stand::Settling | Stand::Unused, _) => ws_half::mark(&stand),
    };
    let words = match (&stand, looked) {
        (Stand::Ready, Some((_, words))) => Some(words),
        (Stand::Ready, None) => Some(t("azworkspace-server-not-looked")),
        (Stand::Settling, _) => Some(t("azworkspace-half-sets-up")),
        // what it waits for or asks for stands below it
        (Stand::Needs(_) | Stand::Behind(_) | Stand::Asks(_) | Stand::Failed(_) | Stand::Unused, _) => None,
    };
    let roles: Vec<Dom> = server
        .roles
        .iter()
        .map(|role| {
            pieces::block(
                "font-size: 11px; padding: 1px 8px; border-radius: 9px; background: rgba(60, 90, 170, 0.18);",
                pieces::text(t(role_words(*role))),
            )
        })
        .collect();
    let checked = if server.checked_at == 0 { String::new() } else { ago(server.checked_at) };
    let list = server_commands(ws, server);
    let mut end = vec![muted(&checked)];
    if !open {
        end.push(row_dots(app, &list));
    }
    let inside = pieces::flex_row(
        &format!(
            "gap: 12px; {}",
            ws_half::shade(&stand)
        ),
        vec![
            mark,
            pieces::column(
                "gap: 2px; flex-grow: 1; min-width: 0px;",
                [
                    pieces::flex_row("gap: 8px;", {
                        let mut head = vec![pieces::block("font-weight: bold; font-size: 15px;", pieces::text(server.name.as_str()))];
                        head.extend(roles);
                        head
                    }),
                    code(&format!("{}  ({})", server.host, server.user)),
                ]
                .into_iter()
                .chain(words.map(|words| muted(&words)))
                .collect(),
            ),
        ]
        .into_iter()
        .chain(end)
        .collect(),
    );
    let act = if open { Act::BackToServers } else { Act::OpenServer(server.id.clone()) };
    let row = with_menu(pressable(app, inside, &server.name, act).with_id(id.as_str()), app, &list);
    // a press in a press would do both
    let below = ws_half::way(ws, app, &thing, &format!("{id}-needs")).or_else(|| ws_half::press_button(app, &stand, &format!("{id}-next")).map(|button| controls(vec![button])));
    pieces::column(
        &format!(
            "gap: 4px; padding: 10px 12px; border: 1px solid system:separator; border-radius: 8px; flex-shrink: 0; {}",
            if open { "background: rgba(60, 90, 170, 0.10);" } else { "" }
        ),
        [row].into_iter().chain(below.map(|below| pieces::block("padding-left: 22px;", below))).collect(),
    )
}

/// The open server: what was installed, and what its health lines say.
fn detail(ws: &Ws, app: &RefAny, server: &Server, lines: &[Line]) -> Dom {
    let _ = lines;
    // the steps are the mail server's: a server for pages or builds has none
    let steps = if azworkspace_core::fleet::no_mail_install(server) {
        Vec::new()
    } else {
        vec![heading(&t("azworkspace-server-installed")), pieces::column("gap: 4px;", server.install.steps.iter().map(|(step, status)| step_row(*step, status)).collect())]
    };
    let health: Vec<Dom> = if server.checks.is_empty() {
        vec![muted(&t("azworkspace-server-not-looked"))]
    } else {
        server
            .checks
            .iter()
            .map(|check| {
                let id = format!("workspace-check-{}-{}", server.id, check.id);
                // what the app can do about a line is one press away
                let end = check
                    .fix
                    .and_then(ws_lines::fix_label)
                    .map(|label| vec![button(app, label, &format!("{id}-fix"), Act::Fix(format!("server:{}:{}", server.id, check.id)))])
                    .unwrap_or_default();
                line_row(&id, check.level, "", &ws_look::say(&check.words), end)
            })
            .collect()
    };
    let sign_in = server.host_key.as_ref().map_or_else(|| server.user.clone(), |code| format!("{} - {code}", server.user));
    card(
        &format!("workspace-server-detail-{}", server.id),
        vec![
            pieces::column(
                "gap: 2px; min-width: 0px;",
                vec![
                    pieces::block("font-weight: bold; font-size: 16px;", pieces::text(server.name.as_str())),
                    // the code of a server is longer than a phone is wide
                    pieces::selectable(pieces::address(sign_in.as_str())),
                ],
            ),
            card_bar(app, &server_commands(ws, server)),
            crate::ws_host_programs::card_of(ws, app, server),
            crate::ws_keys_ui::server_keys(ws, app, server),
        ]
        .into_iter()
        .chain(steps)
        .chain([heading(&t("azworkspace-server-health")), pieces::column("gap: 6px;", health)])
        .collect(),
    )
}

/// One step of the install: done, waiting, or stopped with its reason.
pub(crate) fn step_row(step: StepId, status: &StepStatus) -> Dom {
    let (level, extra) = match status {
        StepStatus::Done(_) => (Level::Ok, String::new()),
        StepStatus::Failed(words) => (Level::Fail, ws_look::say(words)),
        StepStatus::Running => (Level::Warn, t("azworkspace-step-running")),
        StepStatus::Pending => (Level::Warn, t("azworkspace-step-pending")),
    };
    let mut words = vec![plain(&ws_look::say(&step.words()))];
    if !extra.is_empty() {
        words.push(muted(&extra));
    }
    pieces::flex_row(
        "gap: 10px; padding: 3px 4px;",
        vec![
            if matches!(status, StepStatus::Pending) { ws_look::grey_dot() } else { dot(level) },
            pieces::column("flex-grow: 1; min-width: 0px; gap: 2px;", words),
        ],
    )
}

// ---- the log ----

/// What was done, the newest first.
fn activity(ws: &Ws) -> Dom {
    let mut children = Vec::new();
    if ws.activity.is_empty() {
        children.push(muted(&t("azworkspace-activity-none")));
    }
    for (i, entry) in ws.activity.iter().enumerate() {
        let level = if entry.words.key == "azworkspace-log-why" { Level::Warn } else { Level::Ok };
        children.push(line_row(&format!("workspace-activity-{i}"), level, &ago(entry.at), &ws_look::say(&entry.words), Vec::new()));
    }
    frame_page("workspace-page-activity", children)
}

// ---- the sheets ----

/// The title and the content of the sheet of a server, if the open sheet is one.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> Option<(&'static str, Dom)> {
    match &ws.sheet {
        Sheet::ChangeServer { .. } => Some(("azworkspace-server-change-title", change_form(ws, app))),
        Sheet::Key => Some(("azworkspace-key-title", key_form(ws, app))),
        Sheet::HostKey { host, key, changed, .. } => Some(("azworkspace-hostkey-title", host_key(app, host, &key.fingerprint, *changed))),
        Sheet::Password { address, password, ended } => Some(("azworkspace-password-title", password_sheet(ws, app, address, password, ended.as_deref()))),
        _ => None,
    }
}

/// Whether the app makes the key of a new server now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyWork {
    #[default]
    Idle,
    Making,
}

/// "Advanced" of the key of a new server: a key of one's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyMore {
    #[default]
    Shut,
    Open,
}

impl KeyMore {
    pub(crate) const fn other(self) -> KeyMore {
        match self {
            KeyMore::Shut => KeyMore::Open,
            KeyMore::Open => KeyMore::Shut,
        }
    }
}

/// The part of the form about the key. The app made one already: here stands what the provider's page wants to have pasted. A key of one's own
/// is under "Advanced".
pub(crate) fn key_part(ws: &Ws, app: &RefAny) -> Dom {
    let mut rows = Vec::new();
    match (&ws.pending_key, ws.key_work) {
        (Some(key), _) => match &key.public_line {
            Some(line) if key.generated => {
                rows.push(ws_look::heading_help(&t("azworkspace-server-key-share"), &t("azworkspace-server-key-info")));
                rows.extend(crate::ws_sshkeys_ui::public_key(ws, app, line, ""));
                rows.push(crate::ws_sshkeys_ui::paste_help(ws, app, line));
            }
            _ => rows.push(plain(&t_args("azworkspace-server-key-kept", &[("fingerprint", Arg::from(key.fingerprint.as_deref().unwrap_or("")))]))),
        },
        (None, KeyWork::Making) => rows.push(muted(&t("azworkspace-busy-key")).with_id("workspace-key-making")),
        // the keyring did not keep it, or nobody has shown yet that he may have one made
        (None, KeyWork::Idle) => rows.push(controls(vec![button(app, "azworkspace-key-make", "workspace-key-make", Act::MakeKey)])),
    }
    let is_open = ws.key_more == KeyMore::Open;
    rows.push(crate::ws_groups_ui::advanced_toggle(app, "workspace-key-advanced", is_open, 0, Act::KeyMore));
    if is_open {
        let own = button(app, "azworkspace-key-paste", "workspace-key-paste", Act::KeySheet);
        // one that was pasted gives way to one that the app makes
        let made = ws.pending_key.as_ref().filter(|key| !key.generated).map(|_| button(app, "azworkspace-key-make", "workspace-key-other", Act::Ask(Box::new(Act::DropKey))));
        rows.push(controls(made.into_iter().chain([own]).chain(crate::ws_keys_ui::existing_keys(ws, app)).collect()));
    }
    pieces::column("gap: 6px;", rows)
}

/// The form of a server that is in the list.
fn change_form(ws: &Ws, app: &RefAny) -> Dom {
    let mut children: Vec<Dom> = said(ws).into_iter().collect();
    children.extend(address_fields(ws, app));
    children.push(controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet), primary(app, "azworkspace-access-save", "workspace-server-save", Act::ChangeServer)]));
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", children)
}

/// The name of a server, and where and as whom the app signs in.
fn address_fields(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    vec![
        field(app, Field::ServerName, &ws.drafts.server_name, "azworkspace-server-name", "azworkspace-server-name-placeholder", "workspace-server-name", "gap: 3px;"),
        field(app, Field::ServerHost, &ws.drafts.server_host, "azworkspace-server-host", "azworkspace-server-host-placeholder", "workspace-server-host", "gap: 3px;"),
        controls(vec![
            field(app, Field::ServerUser, &ws.drafts.server_user, "azworkspace-server-user", "azworkspace-server-user-placeholder", "workspace-server-user", "gap: 3px; flex-grow: 1;"),
            field(app, Field::ServerPort, &ws.drafts.server_port, "azworkspace-server-port", "azworkspace-server-port-placeholder", "workspace-server-port", "gap: 3px; width: 90px;"),
        ]),
    ]
}

/// The paste sheet: the user's own private key.
fn key_form(ws: &Ws, app: &RefAny) -> Dom {
    pieces::column(
        "gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;",
        said(ws)
            .into_iter()
            .chain([
                area(app, Field::KeyText, &ws.drafts.key_text, "azworkspace-key-paste-label", "azworkspace-key-paste-placeholder", "workspace-key-text"),
                controls(vec![
                    button(app, "azworkspace-cancel", "workspace-key-cancel", Act::CloseSheet),
                    primary(app, "azworkspace-key-use", "workspace-key-use", Act::UseKey),
                ]),
            ])
            .collect(),
    )
}

/// "Is this your server?": the key it shows, to compare with what the server company shows.
pub(crate) fn host_key(app: &RefAny, host: &str, fingerprint: &str, changed: bool) -> Dom {
    let mut rows = Vec::new();
    if changed {
        rows.push(
            pieces::block("font-weight: bold; color: system:danger;", pieces::text(t_args("azworkspace-hostkey-changed", &[("host", Arg::from(host))]))),
        );
        rows.push(code(fingerprint));
        rows.push(muted(&t("azworkspace-hostkey-set-up-again")));
        rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    } else {
        rows.push(plain(&t_args("azworkspace-hostkey-ask", &[("host", Arg::from(host))])));
        rows.push(code(fingerprint));
        rows.push(muted(&t("azworkspace-hostkey-note")));
        rows.push(muted(&t("azworkspace-hostkey-where")));
        rows.push(controls(vec![
            primary(app, "azworkspace-hostkey-yes", "workspace-hostkey-yes", Act::ConfirmHostKey),
            button(app, "azworkspace-hostkey-no", "workspace-hostkey-no", Act::RefuseHostKey),
        ]));
    }
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows).with_id(s("workspace-hostkey"))
}

/// A mailbox password, shown once.
fn password_sheet(ws: &Ws, app: &RefAny, address: &str, password: &str, ended: Option<&azworkspace_core::access::mail::Ended>) -> Dom {
    let mut rows = vec![plain(&t_args("azworkspace-password-for", &[("address", Arg::from(address))])), code(password), muted(&t("azworkspace-password-once"))];
    rows.extend(ended.map(crate::ws_password::ended_lines));
    rows.extend(test_mail_line(ws, address));
    rows.push(controls(vec![
        primary(app, "azworkspace-password-copy", "workspace-password-copy", Act::CopyText(password.to_string())),
        button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet),
    ]));
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows)
}

/// What the test mail to `address` found: a line with its dot, or the sentence that it is on its way.
fn test_mail_line(ws: &Ws, address: &str) -> Option<Dom> {
    let test = ws.mail_test.as_ref().filter(|test| test.address == address)?;
    Some(match &test.check {
        Some(check) => pieces::flex_row("gap: 8px; align-items: center;", vec![dot(check.level), plain(&ws_look::say(&check.words))]).with_id("workspace-test-mail"),
        None => muted(&t("azworkspace-test-mail-running")).with_id("workspace-test-mail"),
    })
}

#[cfg(test)]
#[path = "ws_servers_test.rs"]
mod ws_servers_test;
