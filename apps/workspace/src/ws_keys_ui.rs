//! The page of the SSH keys: one list of every key with its name, where it is used, where it lies and when it was made; the details of
//! one key with what can be done about it; and the keys of one server, for the page of that server.
//!
//! What is wrong stands at the key that it is about, in a few words. A key that is fine has no mark.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Server,
    checks::Level,
    key_list::{ListedKey, Made, Place, Todo, UsedOn},
    ssh_audit::{ConfigIssue, KeyIssue},
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_groups_ui::icon,
    ws_key_work::{KeyAct, KeySheet, SshField},
    ws_look::{button, card, controls, danger, dot, frame_page, heading, icon_button, line_row, muted, plain, pressable, primary, secret_field},
    ws_sshkeys::{listed, listed_key, OpenKey, OpenedFrom, SshAct},
    ws_updates::setting,
};

fn act(a: KeyAct) -> Act {
    Act::Ssh(SshAct::Key(a))
}

/// The page: the open key, or the list.
pub(crate) fn page(ws: &Ws, app: &RefAny) -> Dom {
    let open = ws.ssh_ui.open.as_ref().and_then(|open| listed_key(ws, &open.id));
    match open {
        Some(key) => detail(ws, app, &key),
        None => list(ws, app),
    }
}

/// The name of the open key, for the band over the page.
#[must_use]
pub(crate) fn open_name(ws: &Ws) -> Option<String> {
    ws.ssh_ui.open.as_ref().and_then(|open| listed_key(ws, &open.id)).map(|key| key.name)
}

// ---- the words ----

/// The hosts of a line of the config, as words.
fn hosts_words(hosts: &[String]) -> String {
    let said: Vec<String> = hosts.iter().map(|host| if host == "*" { t("azworkspace-keys-any-host") } else { host.clone() }).collect();
    said.join(", ")
}

fn used_words(used: &UsedOn) -> String {
    match used {
        UsedOn::Server { name, .. } => name.clone(),
        UsedOn::Host(host) | UsedOn::Rule(host) => host.clone(),
        UsedOn::AnyHost => t("azworkspace-keys-any-host"),
    }
}

/// Names shown of where a key is used, before the rest is a number.
const USED_SHOWN: usize = 3;

fn used_line(key: &ListedKey) -> String {
    if key.used_on.is_empty() {
        return t("azworkspace-keys-not-known");
    }
    let mut said: Vec<String> = key.used_on.iter().take(USED_SHOWN).map(used_words).collect();
    let rest = key.used_on.len().saturating_sub(USED_SHOWN);
    if rest > 0 {
        said.push(format!("+{rest}"));
    }
    said.join(", ")
}

fn place_words(place: &Place) -> String {
    match place {
        Place::Keychain => t("azworkspace-keys-place-keychain"),
        Place::File(_) => t("azworkspace-keys-place-disk"),
        Place::OtherProgram => t("azworkspace-keys-place-program"),
    }
}

fn places_line(key: &ListedKey) -> String {
    let mut said: Vec<String> = Vec::new();
    for place in &key.places {
        let words = place_words(place);
        if !said.contains(&words) {
            said.push(words);
        }
    }
    said.join(", ")
}

fn made_words(made: Made) -> String {
    const DAY: u64 = 24 * 60 * 60;
    match made {
        // a day far beyond the calendar is no day
        Made::At(at) => u32::try_from(at / DAY).ok().filter(|day| *day < 1_000_000).map_or_else(|| t("azworkspace-keys-not-known"), crate::ws_groups::date_year_words),
        Made::NotKnown => t("azworkspace-keys-not-known"),
    }
}

/// The kind of a key as people call it, with the size where it matters.
fn kind_words(key: &ListedKey) -> String {
    let name = match key.algorithm.as_str() {
        "ssh-ed25519" => "Ed25519",
        "ssh-mldsa44-ed25519" => "ML-DSA-44 + Ed25519",
        "sk-ssh-ed25519@openssh.com" => "Ed25519-SK",
        "sk-ecdsa-sha2-nistp256@openssh.com" => "ECDSA-SK",
        "ssh-rsa" | "rsa" => "RSA",
        "ssh-dss" | "dsa" => "DSA",
        other if other.starts_with("ecdsa-") || other == "ec" => "ECDSA",
        other => other,
    };
    match key.bits {
        Some(bits) => t_args("azworkspace-keys-kind-bits", &[("kind", Arg::from(name)), ("bits", Arg::from(bits.to_string()))]),
        None => name.to_string(),
    }
}

/// What there is to do about a key: how bad, and the words.
fn todo_words(todo: &Todo) -> (Level, String) {
    match todo {
        Todo::Issue(KeyIssue::Broken) => (Level::Fail, t("azworkspace-keys-todo-broken")),
        Todo::Issue(KeyIssue::TooShort { bits }) => (Level::Fail, t_args("azworkspace-keys-todo-too-short", &[("bits", Arg::from(bits.to_string()))])),
        Todo::Issue(KeyIssue::Short { bits }) => (Level::Warn, t_args("azworkspace-keys-todo-short", &[("bits", Arg::from(bits.to_string()))])),
        Todo::Issue(KeyIssue::Readable { .. }) => (Level::Warn, t("azworkspace-keys-todo-readable")),
        Todo::Issue(KeyIssue::NoPassword) => (Level::Warn, t("azworkspace-keys-todo-no-password")),
        Todo::StillOn { name, .. } => (Level::Warn, t_args("azworkspace-keys-todo-still-on", &[("server", Arg::from(name.as_str()))])),
        Todo::FileStillThere => (Level::Warn, t("azworkspace-keys-todo-file-there")),
        Todo::NotForTerminal => (Level::Warn, t("azworkspace-keys-todo-no-terminal")),
    }
}

fn config_words(issue: &ConfigIssue) -> String {
    match issue {
        ConfigIssue::FolderReadable { folder, .. } => t_args("azworkspace-keys-config-folder", &[("folder", Arg::from(folder.as_str()))]),
        ConfigIssue::KeyMissing { file, hosts } => t_args("azworkspace-keys-config-missing", &[("file", Arg::from(file.as_str())), ("hosts", Arg::from(hosts_words(hosts)))]),
        ConfigIssue::HostsNotChecked { hosts } => t_args("azworkspace-keys-config-unchecked", &[("hosts", Arg::from(hosts_words(hosts)))]),
        ConfigIssue::ForwardedToAll => t("azworkspace-keys-config-forward"),
    }
}

// ---- the list ----

const CELL: &str = "min-width: 0px; font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;";

fn cell(grow: u32, css: &str, words: &str) -> Dom {
    pieces::block(&format!("flex-grow: {grow}; flex-shrink: 1; flex-basis: 0px; {CELL} {css}"), pieces::text(words))
}

/// The words over the columns.
fn columns() -> Dom {
    let quiet = "opacity: 0.75; font-size: 12px;";
    pieces::flex_row(
        "gap: 12px; padding: 0px 12px;",
        vec![
            cell(3, quiet, &t("azworkspace-keys-column-name")),
            cell(4, quiet, &t("azworkspace-keys-column-used")),
            cell(2, quiet, &t("azworkspace-keys-column-place")),
            cell(2, quiet, &t("azworkspace-keys-column-made")),
        ],
    )
}

/// What is wrong with a key, one line for each.
fn todo_lines(key: &ListedKey) -> Vec<Dom> {
    key.todo
        .iter()
        .map(|todo| {
            let (level, words) = todo_words(todo);
            pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![dot(level), pieces::block("font-size: 12px; min-width: 0px;", pieces::text(words))])
        })
        .collect()
}

const ROW: &str = "gap: 5px; padding: 10px 12px; border: 1px solid system:separator; border-radius: 8px; background: system:control-background; min-width: 0px; flex-shrink: 0; @theme(flora) { border-radius: 3px; background: system:window-background; }";

/// One key: a press opens it.
fn row(ws: &Ws, app: &RefAny, key: &ListedKey, id: &str, from: OpenedFrom) -> Dom {
    let head = if ws.phone {
        let below = format!("{} \u{b7} {}", places_line(key), made_words(key.made));
        vec![
            pieces::block("font-weight: bold; font-size: 14px; min-width: 0px; word-break: break-word;", pieces::text(key.name.as_str())),
            pieces::block("font-size: 13px; min-width: 0px; word-break: break-word;", pieces::text(used_line(key))),
            muted(&below),
        ]
    } else {
        vec![pieces::flex_row(
            "gap: 12px; align-items: center; min-width: 0px;",
            vec![cell(3, "font-weight: bold;", &key.name), cell(4, "", &used_line(key)), cell(2, "", &places_line(key)), cell(2, "", &made_words(key.made))],
        )]
    };
    let inside = pieces::column(ROW, head.into_iter().chain(todo_lines(key)).collect());
    pressable(app, inside, &key.name, Act::Ssh(SshAct::OpenKey(OpenKey { id: key.id.clone(), from }))).with_id(id)
}

fn spinner() -> Dom {
    let ring = azul::widgets::Spinner::with_size(14).dom();
    pieces::flex_row("gap: 8px; align-items: center;", vec![ring, muted(&t("azworkspace-keys-looking"))]).with_id("workspace-keys-looking")
}

fn list(ws: &Ws, app: &RefAny) -> Dom {
    let keys = listed(ws);
    let mut children = Vec::new();
    if keys.is_empty() && !ws.ssh_ui.looking {
        children.push(plain(&t("azworkspace-keys-none")).with_id("workspace-keys-none"));
    }
    if !keys.is_empty() {
        let rows = keys.iter().enumerate().map(|(i, key)| row(ws, app, key, &format!("workspace-keys-row-{i}"), OpenedFrom::List));
        let head = (!ws.phone).then(columns);
        children.push(pieces::column("gap: 6px; min-width: 0px; flex-shrink: 0;", head.into_iter().chain(rows).collect()));
    }
    if ws.ssh_ui.looking {
        children.push(spinner());
    }
    if let Some(report) = &ws.ssh_ui.audit {
        if !report.config.is_empty() {
            children.push(config_notes(app, &report.config, ws.ssh_ui.config_open));
        }
        if report.truncated {
            children.push(muted(&t("azworkspace-audit-truncated")));
        }
    }
    frame_page("workspace-page-keys", children)
}

/// What is wrong in the config of ssh: one line, and the notes when they are asked for.
fn config_notes(app: &RefAny, notes: &[ConfigIssue], open: bool) -> Dom {
    let label = if open { "azworkspace-keys-config-hide" } else { "azworkspace-keys-config-show" };
    let count = t_args("azworkspace-keys-config", &[("count", Arg::from(notes.len()))]);
    let mut rows = vec![line_row("workspace-keys-config-line", Level::Warn, "", &count, vec![button(app, label, "workspace-keys-config-open", Act::Ssh(SshAct::ConfigNotes))])];
    if open {
        rows.extend(notes.iter().enumerate().map(|(i, issue)| plain(&config_words(issue)).with_id(format!("workspace-keys-config-{i}").as_str())));
    }
    card("workspace-keys-config", rows)
}

// ---- one key ----

/// What can be done about a line, where the app can do it.
fn todo_button(app: &RefAny, key: &ListedKey, todo: &Todo, index: usize) -> Vec<Dom> {
    let id = format!("workspace-key-todo-button-{index}");
    match todo {
        Todo::StillOn { server, .. } => vec![button(app, "azworkspace-ssh-classical-remove", &id, Act::Ssh(SshAct::AskRemoveClassical(server.clone())))],
        Todo::NotForTerminal => key.fingerprint.iter().map(|fingerprint| button(app, "azworkspace-moved-write-back", &id, act(KeyAct::WriteBack(fingerprint.clone())))).collect(),
        // the button to replace the key stands below, once
        Todo::Issue(KeyIssue::Broken | KeyIssue::TooShort { .. } | KeyIssue::Short { .. }) => Vec::new(),
        Todo::Issue(KeyIssue::Readable { .. } | KeyIssue::NoPassword) | Todo::FileStillThere => Vec::new(),
    }
}

/// Where the key is used, each on a line of its own; a server of the workspace opens.
fn used_list(app: &RefAny, key: &ListedKey) -> Dom {
    if key.used_on.is_empty() {
        return plain(&t("azworkspace-keys-not-known"));
    }
    let lines = key
        .used_on
        .iter()
        .enumerate()
        .map(|(i, used)| {
            let id = format!("workspace-key-used-{i}");
            match used {
                UsedOn::Server { id: server, name } => {
                    let line = pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![icon("dns"), plain(name)]);
                    pressable(app, line, name, Act::Ssh(SshAct::OpenServer(server.clone()))).with_id(id.as_str())
                }
                UsedOn::Host(_) | UsedOn::Rule(_) | UsedOn::AnyHost => plain(&used_words(used)).with_id(id.as_str()),
            }
        })
        .collect();
    pieces::column("gap: 4px; min-width: 0px;", lines)
}

fn detail(ws: &Ws, app: &RefAny, key: &ListedKey) -> Dom {
    let mut children = vec![controls(vec![icon_button(app, "azworkspace-keys-back-button", "arrow_back", "workspace-key-back", Act::Ssh(SshAct::CloseKey))])];
    if !key.todo.is_empty() {
        let lines = key
            .todo
            .iter()
            .enumerate()
            .map(|(i, todo)| {
                let (level, words) = todo_words(todo);
                line_row(&format!("workspace-key-todo-{i}"), level, "", &words, todo_button(app, key, todo, i))
            })
            .collect();
        children.push(card("workspace-key-todo", lines));
    }
    let mut facts = vec![
        setting(&t("azworkspace-keys-column-used"), used_list(app, key)),
        setting(&t("azworkspace-keys-column-place"), places(key)),
        setting(&t("azworkspace-keys-column-made"), plain(&made_words(key.made))),
        setting(&t("azworkspace-keys-kind-label"), plain(&kind_words(key))),
    ];
    if let Some(fingerprint) = &key.fingerprint {
        facts.push(setting(&t("azworkspace-keys-fingerprint-label"), crate::ws_look::code(fingerprint)));
    }
    children.push(card("workspace-key-facts", facts));
    if let Some(line) = &key.public_line {
        let rows = [heading(&t("azworkspace-keys-public-title"))].into_iter().chain(crate::ws_sshkeys_ui::public_key(ws, app, line, "")).collect();
        children.push(card("workspace-key-public", rows));
    }
    if key.replaced_on().is_some() {
        let replace = if ws.ssh_ui.replacing.contains(&key.id) {
            crate::ws_look::idle_button(app, "azworkspace-rotate-button", "workspace-key-replace", act(KeyAct::ReplaceAsk(key.id.clone())), "azworkspace-busy")
        } else {
            button(app, "azworkspace-rotate-button", "workspace-key-replace", act(KeyAct::ReplaceAsk(key.id.clone())))
        };
        children.push(controls(vec![replace]));
    }
    frame_page("workspace-page-key", children)
}

/// Where it lies, a file with its path.
fn places(key: &ListedKey) -> Dom {
    let lines = key
        .places
        .iter()
        .map(|place| match place {
            Place::File(path) => crate::ws_look::code(path),
            Place::Keychain | Place::OtherProgram => plain(&place_words(place)),
        })
        .collect();
    pieces::column("gap: 4px; min-width: 0px;", lines)
}

// ---- the keys of one server ----

/// "Keys of this server": each opens its details, and what can be done about the sign-in of the server.
pub(crate) fn server_keys(ws: &Ws, app: &RefAny, server: &Server) -> Dom {
    let mut rows = vec![heading(&t("azworkspace-keys-of-server-title"))];
    let keys: Vec<ListedKey> = listed(ws).into_iter().filter(|key| key.opens(&server.id)).collect();
    if keys.is_empty() {
        rows.push(plain(&t("azworkspace-keys-none")));
    }
    for (i, key) in keys.iter().enumerate() {
        rows.push(row(ws, app, key, &format!("workspace-server-key-{i}"), OpenedFrom::Server(server.id.clone())));
    }
    if server.key.as_ref().and_then(|key| key.store_name()).is_some() {
        rows.push(controls(vec![
            button(app, "azworkspace-first-login-button", &format!("workspace-first-login-{}", server.id), act(KeyAct::FirstLoginAsk(server.id.clone()))),
            button(app, "azworkspace-password-off-button", &format!("workspace-password-off-{}", server.id), act(KeyAct::PasswordOffAsk(server.id.clone()))),
        ]));
    }
    pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-server-keys")
}

// ---- the sheets ----

/// Enter in a field of the keys.
pub(crate) const fn enter(field: SshField) -> Option<Act> {
    match field {
        SshField::Password => None,
    }
}

fn sheet_body(id: &str, rows: Vec<Dom>) -> Dom {
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows).with_id(id)
}

fn cancel(app: &RefAny) -> Dom {
    button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet)
}

/// The sheets.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &KeySheet) -> (&'static str, Dom) {
    let name_of = |server: &str| ws.workspace.server(server).map(|s| s.name.clone()).unwrap_or_default();
    match sheet {
        KeySheet::Replace { key: id } => {
            let key = listed_key(ws, id);
            let hosts = key.as_ref().and_then(ListedKey::replaced_on).unwrap_or_default().join(", ");
            let name = key.map(|key| key.name).unwrap_or_default();
            let body = sheet_body(
                "workspace-rotate",
                vec![
                    plain(&t_args("azworkspace-rotate-ask", &[("key", Arg::from(name)), ("hosts", Arg::from(hosts))])),
                    plain(&t("azworkspace-rotate-loses")),
                    controls(vec![cancel(app), danger(app, "azworkspace-rotate-yes", "workspace-rotate-yes", act(KeyAct::Replace(id.clone())))]),
                ],
            );
            ("azworkspace-rotate-title", body)
        }
        KeySheet::FirstLogin { server } => {
            let body = sheet_body(
                "workspace-first-login",
                vec![
                    plain(&t_args("azworkspace-first-login-ask", &[("server", Arg::from(name_of(server)))])),
                    secret_field(app, Field::Ssh(SshField::Password), &ws.ssh_ui.drafts.password, "azworkspace-first-login-password", "azworkspace-first-login-password-placeholder", "workspace-first-login-password", "gap: 3px;"),
                    controls(vec![cancel(app), primary(app, "azworkspace-first-login-yes", "workspace-first-login-yes", act(KeyAct::FirstLogin(server.clone())))]),
                ],
            );
            ("azworkspace-first-login-title", body)
        }
        KeySheet::PasswordOff { server } => {
            let body = sheet_body(
                "workspace-password-off",
                vec![
                    plain(&t_args("azworkspace-password-off-ask", &[("server", Arg::from(name_of(server)))])),
                    controls(vec![
                        cancel(app),
                        danger(app, "azworkspace-password-off-yes", "workspace-password-off-yes", act(KeyAct::PasswordOff(server.clone()))),
                        button(app, "azworkspace-password-on-button", "workspace-password-on", act(KeyAct::PasswordOn(server.clone()))),
                    ]),
                ],
            );
            ("azworkspace-password-off-title", body)
        }
    }
}

#[cfg(test)]
#[path = "ws_keys_ui_test.rs"]
mod ws_keys_ui_test;
