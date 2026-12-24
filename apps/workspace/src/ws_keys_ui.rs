//! The page of the SSH keys: one list of every key with its name, where it is used, where it lies and when it was made; the details of
//! one key with what can be done about it; and the keys of one server, for the page of that server.
//!
//! What is wrong stands at the key that it is about, in a few words. A key that is fine has no mark. What can be done with a key is one
//! list ([`commands`]): the menu of its row and the head of its page are made from it.

use azul::prelude::*;
use azul_appkit::{
    commands::{Choice, Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Server,
    checks::Level,
    key_list::{can_be_put, ListedKey, Made, NotDeleted, NotPut, NotReplaced, Place, Todo, UsedOn},
    ssh_audit::{ConfigIssue, KeyIssue},
    ssh_rotate::{Spot, MAX_SPOTS},
    ssh_vault::{id_of, Standing},
};

use crate::{
    ws::{Field, Ws},
    ws_actions::{Act, PathKind},
    ws_commands::{card_bar, choice, page_bar, row_dots, with_menu, BUSY},
    ws_group_sheets::said,
    ws_groups_ui::icon,
    ws_key_work::{KeyAct, KeySheet, OwnWay, SshField},
    ws_look::{area, button, card, controls, danger, dot, field, frame_page, heading, icon_button, line_row, muted, path_field, plain, pressable, primary, secret_field},
    ws_servers::KeyWork,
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
        UsedOn::Host(host) | UsedOn::SameServer(host) | UsedOn::Rule(host) => host.clone(),
        UsedOn::AnyHost => t("azworkspace-keys-any-host"),
    }
}

/// Names shown of where a key is used, before the rest is a number.
const USED_SHOWN: usize = 3;

fn used_line(key: &ListedKey) -> String {
    let mut said: Vec<String> = key.shown_on().take(USED_SHOWN).map(used_words).collect();
    if said.is_empty() {
        return t("azworkspace-keys-not-known");
    }
    let rest = key.shown_on().count().saturating_sub(USED_SHOWN);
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
        Todo::Replaced => (Level::Warn, t("azworkspace-keys-todo-replaced")),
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

// ---- what can be done ----

/// Why the key cannot be put on a server now: a key of the resources.
fn put_held(ws: &Ws, key: &ListedKey) -> Option<&'static str> {
    if key.public_line.is_none() {
        Some("azworkspace-key-no-public")
    } else if key.todo.contains(&Todo::Replaced) {
        Some("azworkspace-keys-todo-replaced")
    } else if ws.workspace.servers.is_empty() {
        Some("azworkspace-key-put-no-server")
    } else if ws.workspace.servers.iter().all(|server| key.opens(&server.id)) {
        Some("azworkspace-key-put-everywhere")
    } else {
        None
    }
}

/// Why the key cannot be replaced from here.
fn replace_held(key: &ListedKey) -> Option<String> {
    match key.replaced_on() {
        Ok(_) if key.public_line.is_none() => Some(t("azworkspace-key-no-public")),
        Ok(_) => None,
        Err(NotReplaced::NoServer) => Some(t("azworkspace-key-replace-no-server")),
        Err(NotReplaced::TwoPlaces) => Some(t("azworkspace-key-replace-two-places")),
        Err(NotReplaced::NotForTerminal) => Some(t("azworkspace-keys-todo-no-terminal")),
        Err(NotReplaced::OtherProgram) => Some(t("azworkspace-key-other-program")),
        Err(NotReplaced::HasNewer) => Some(t("azworkspace-keys-todo-replaced")),
        Err(NotReplaced::TooMany) => Some(t_args("azworkspace-rotate-too-many", &[("max", Arg::from(MAX_SPOTS))])),
    }
}

/// Why the key cannot be deleted from here: it names the servers that the app would be locked out of.
fn delete_held(key: &ListedKey) -> Option<String> {
    match key.may_be_deleted() {
        Ok(()) => None,
        Err(NotDeleted::SignsIn(servers)) => Some(t_args("azworkspace-key-delete-signs-in", &[("servers", Arg::from(servers.join(", ")))])),
        Err(NotDeleted::StillOn(server)) => Some(t_args("azworkspace-key-delete-still-on", &[("server", Arg::from(server))])),
        Err(NotDeleted::OtherProgram) => Some(t("azworkspace-key-other-program")),
    }
}

/// `command`, held for the reason that there is, and while something runs.
fn held(ws: &Ws, command: Command<Act>, reason: Option<&str>) -> Command<Act> {
    command.held_while(reason.is_some(), reason.unwrap_or_default()).held_while(ws.running > 0, BUSY)
}

fn replace_command(ws: &Ws, key: &ListedKey) -> Command<Act> {
    held(ws, Command::new("workspace-key-replace", "azworkspace-rotate-button", "autorenew", act(KeyAct::ReplaceAsk(key.id.clone()))), replace_held(key).as_deref())
}

/// What can be done with a key.
fn commands(ws: &Ws, key: &ListedKey, id: &str) -> Commands<Act> {
    let put = Command::new("workspace-key-put", "azworkspace-key-put", "upload", act(KeyAct::PutAsk(key.id.clone())));
    let copy = Command::new("workspace-key-copy-line", "azworkspace-key-copy", "content_copy", Act::CopyText(key.public_line.clone().unwrap_or_default()));
    let protect = is_readable(key).then(|| held(ws, Command::new("workspace-key-protect", "azworkspace-key-protect", "lock", act(KeyAct::Protect(key.id.clone()))), None));
    let delete = Command::new("workspace-key-delete", "azworkspace-key-delete", "delete", act(KeyAct::DeleteAsk(key.id.clone())));
    Commands::of(id, key.name.as_str())
        .main(held(ws, put, put_held(ws, key)))
        .with(copy.held_while(key.public_line.is_none(), "azworkspace-key-no-public"))
        .with(replace_command(ws, key))
        .with_some(protect)
        .danger(held(ws, delete, delete_held(key).as_deref()))
}

fn is_readable(key: &ListedKey) -> bool {
    key.todo.iter().any(|todo| matches!(todo, Todo::Issue(KeyIssue::Readable { .. })))
}

// ---- the list ----

const CELL: &str = "min-width: 0px; font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;";

fn cell(grow: u32, css: &str, words: &str) -> Dom {
    pieces::block(&format!("flex-grow: {grow}; flex-shrink: 1; flex-basis: 0px; {CELL} {css}"), pieces::text(words))
}

/// The place of the "..." at the end of a row, so that the columns stand below their words.
const DOTS: &str = "width: 40px; flex-shrink: 0;";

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
            pieces::block(DOTS, pieces::text("")),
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

/// One key: a press opens it, and its menu has what can be done with it.
fn row(ws: &Ws, app: &RefAny, key: &ListedKey, id: &str, from: OpenedFrom) -> Dom {
    let list = commands(ws, key, id);
    let head = if ws.phone {
        let below = format!("{} \u{b7} {}", places_line(key), made_words(key.made));
        let name = pieces::block("font-weight: bold; font-size: 14px; min-width: 0px; flex-grow: 1; word-break: break-word;", pieces::text(key.name.as_str()));
        vec![
            pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![name, row_dots(app, &list)]),
            pieces::block("font-size: 13px; min-width: 0px; word-break: break-word;", pieces::text(used_line(key))),
            muted(&below),
        ]
    } else {
        vec![pieces::flex_row(
            "gap: 12px; align-items: center; min-width: 0px;",
            vec![
                cell(3, "font-weight: bold;", &key.name),
                cell(4, "", &used_line(key)),
                cell(2, "", &places_line(key)),
                cell(2, "", &made_words(key.made)),
                pieces::block(DOTS, row_dots(app, &list)),
            ],
        )]
    };
    let inside = pieces::column(ROW, head.into_iter().chain(todo_lines(key)).collect());
    let row = pressable(app, inside, &key.name, Act::Ssh(SshAct::OpenKey(OpenKey { id: key.id.clone(), from }))).with_id(id);
    with_menu(row, app, &list)
}

fn spinner() -> Dom {
    let ring = azul::widgets::Spinner::with_size(14).dom();
    pieces::flex_row("gap: 8px; align-items: center;", vec![ring, muted(&t("azworkspace-keys-looking"))]).with_id("workspace-keys-looking")
}

fn list(ws: &Ws, app: &RefAny) -> Dom {
    let keys = listed(ws);
    let new = held(ws, Command::new("workspace-key-new", "azworkspace-key-new", "add", act(KeyAct::NewAsk)), None);
    let mut children = vec![controls(vec![page_bar(app, &Commands::of("workspace-keys", t("azworkspace-view-keys")).main(new))])];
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
        rows.extend(notes.iter().enumerate().map(|(i, issue)| line_row(&format!("workspace-keys-config-{i}"), Level::Warn, "", &config_words(issue), config_button(app, issue))));
    }
    card("workspace-keys-config", rows)
}

/// What the app can do about a note: it closes the folder. The config is the person's own.
fn config_button(app: &RefAny, issue: &ConfigIssue) -> Vec<Dom> {
    match issue {
        ConfigIssue::FolderReadable { folder, .. } => vec![button(app, "azworkspace-key-protect-folder", "workspace-keys-protect-folder", act(KeyAct::ProtectFolder(folder.clone())))],
        ConfigIssue::KeyMissing { .. } | ConfigIssue::HostsNotChecked { .. } | ConfigIssue::ForwardedToAll => Vec::new(),
    }
}

// ---- one key ----

/// What can be done about a line, where the app can do it.
fn todo_button(app: &RefAny, key: &ListedKey, todo: &Todo, index: usize) -> Vec<Dom> {
    let id = format!("workspace-key-todo-button-{index}");
    match todo {
        Todo::StillOn { server, .. } => vec![button(app, "azworkspace-ssh-classical-remove", &id, Act::Ssh(SshAct::AskRemoveClassical(server.clone())))],
        Todo::NotForTerminal => key.fingerprint.iter().map(|fingerprint| button(app, "azworkspace-moved-write-back", &id, act(KeyAct::WriteBack(fingerprint.clone())))).collect(),
        Todo::Replaced if key.may_be_deleted().is_ok() => vec![button(app, "azworkspace-key-delete", &id, act(KeyAct::DeleteAsk(key.id.clone())))],
        Todo::Issue(KeyIssue::Broken | KeyIssue::TooShort { .. } | KeyIssue::Short { .. }) if replace_held(key).is_none() => {
            vec![button(app, "azworkspace-rotate-button", &id, act(KeyAct::ReplaceAsk(key.id.clone())))]
        }
        Todo::Issue(KeyIssue::Readable { .. }) => vec![button(app, "azworkspace-key-protect", &id, act(KeyAct::Protect(key.id.clone())))],
        Todo::Replaced | Todo::Issue(KeyIssue::Broken | KeyIssue::TooShort { .. } | KeyIssue::Short { .. } | KeyIssue::NoPassword) | Todo::FileStillThere => Vec::new(),
    }
}

/// Where the key is used, each on a line of its own; a server of the workspace opens.
fn used_list(app: &RefAny, key: &ListedKey) -> Dom {
    if key.used_on.is_empty() {
        return plain(&t("azworkspace-keys-not-known"));
    }
    let lines = key
        .shown_on()
        .enumerate()
        .map(|(i, used)| {
            let id = format!("workspace-key-used-{i}");
            match used {
                UsedOn::Server { id: server, name, .. } => {
                    let line = pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![icon("dns"), plain(name)]);
                    pressable(app, line, name, Act::Ssh(SshAct::OpenServer(server.clone()))).with_id(id.as_str())
                }
                UsedOn::Host(_) | UsedOn::SameServer(_) | UsedOn::Rule(_) | UsedOn::AnyHost => plain(&used_words(used)).with_id(id.as_str()),
            }
        })
        .collect();
    pieces::column("gap: 4px; min-width: 0px;", lines)
}

fn detail(ws: &Ws, app: &RefAny, key: &ListedKey) -> Dom {
    let back = icon_button(app, "azworkspace-keys-back-button", "arrow_back", "workspace-key-back", Act::Ssh(SshAct::CloseKey));
    let mut children = vec![controls(vec![back, page_bar(app, &commands(ws, key, "workspace-key"))])];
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
    let ask = |id: &str, label: &str, icon: &'static str, wanted: KeyAct| held(ws, Command::new(id, label, icon, act(wanted)), None);
    let can_sign_in = server.key.as_ref().and_then(|key| key.store_name()).is_some();
    let mut sign_in = Commands::of(format!("workspace-server-login-{}", server.id), server.name.as_str());
    if can_sign_in {
        sign_in = sign_in
            .with(ask("workspace-first-login", "azworkspace-first-login-button", "login", KeyAct::FirstLoginAsk(server.id.clone())))
            .with(ask("workspace-password-off", "azworkspace-password-off-button", "password", KeyAct::PasswordOffAsk(server.id.clone())));
    }
    let title = pieces::block("flex-grow: 1; min-width: 0px;", heading(&t("azworkspace-keys-of-server-title")));
    let mut rows = vec![pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![title, card_bar(app, &sign_in)])];
    let keys: Vec<ListedKey> = listed(ws).into_iter().filter(|key| key.opens(&server.id)).collect();
    if keys.is_empty() {
        rows.push(plain(&t("azworkspace-keys-none")));
    }
    for (i, key) in keys.iter().enumerate() {
        rows.push(row(ws, app, key, &format!("workspace-server-key-{i}"), OpenedFrom::Server(server.id.clone())));
    }
    pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-server-keys")
}

/// "Use my own key": its file and the password of the file, or the key as a text, and where it is kept.
pub(crate) fn own_sheet(ws: &Ws, app: &RefAny) -> Dom {
    let ways = [(OwnWay::File, "azworkspace-key-from-file", "workspace-key-from-file"), (OwnWay::Text, "azworkspace-key-from-text", "workspace-key-from-text")];
    let options = ways.map(|(way, label, id)| Choice::new(id, t(label), act(KeyAct::OwnBy(way))));
    let drafts = &ws.ssh_ui.drafts;
    let from = match ws.ssh_ui.own {
        OwnWay::File => path_field(app, Field::Ssh(SshField::File), &drafts.file, "azworkspace-key-file", "azworkspace-key-file-placeholder", "workspace-key-file", PathKind::File),
        OwnWay::Text => area(app, Field::KeyText, &ws.drafts.key_text, "azworkspace-key-paste-label", "azworkspace-key-paste-placeholder", "workspace-key-text"),
    };
    let kept = match ws.ssh_ui.own {
        OwnWay::File => "azworkspace-key-own-kept-file",
        OwnWay::Text => "azworkspace-key-own-kept",
    };
    let rows = [
        controls(vec![choice(app, "workspace-key-way", "azworkspace-key-way", &options, ways.iter().position(|(way, ..)| *way == ws.ssh_ui.own))]),
        from,
        secret_field(app, Field::Ssh(SshField::FilePassword), &drafts.file_password, "azworkspace-key-file-password", "azworkspace-key-file-password-placeholder", "workspace-key-file-password", "gap: 3px;"),
        muted(&t(kept)).with_id("workspace-key-own-kept"),
        controls(vec![button(app, "azworkspace-cancel", "workspace-key-cancel", Act::CloseSheet), primary(app, "azworkspace-key-use", "workspace-key-use", Act::UseKey)]),
    ];
    sheet_body("workspace-key-own-sheet", said(ws).into_iter().chain(rows).collect())
}

/// The keys of the list for the form of a new server: one of them instead of the one that the app makes for it.
pub(crate) fn existing_keys(ws: &Ws, app: &RefAny) -> Option<Dom> {
    // in the first setup a key that is being made would take the place of the chosen one
    if ws.onboarding_open && ws.key_work != KeyWork::Idle {
        return None;
    }
    let keys: Vec<_> = ws.workspace.ssh.kept.iter().filter(|kept| kept.standing == Standing::InUse && kept.key.public_line.is_some()).collect();
    let now = if ws.onboarding_open { ws.pending_key.as_ref() } else { crate::ws_vm_picker::key_of(ws, crate::ws_vm_picker::Place::Own) };
    let chosen = now.and_then(|pending| keys.iter().position(|kept| id_of(&kept.key) == id_of(pending)));
    let options: Vec<Choice<Act>> = keys.iter().enumerate().map(|(i, kept)| Choice::new(format!("workspace-key-existing-{i}"), kept.name.text(), act(KeyAct::UseForServer(id_of(&kept.key))))).collect();
    (!options.is_empty()).then(|| choice(app, "workspace-key-existing", "azworkspace-key-existing", &options, chosen))
}

// ---- the sheets ----

/// Enter in a field of the keys.
pub(crate) fn enter(field: SshField) -> Option<Act> {
    match field {
        SshField::Password => None,
        SshField::Name => Some(act(KeyAct::New)),
        SshField::File | SshField::FilePassword => Some(Act::UseKey),
    }
}

fn sheet_body(id: &str, rows: Vec<Dom>) -> Dom {
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows).with_id(id)
}

fn cancel(app: &RefAny) -> Dom {
    button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet)
}

/// "New key": its name. What kind it is the app knows: every company takes an Ed25519 key, and a server that takes the hybrid gets one
/// by itself at the first look.
fn new_sheet(ws: &Ws, app: &RefAny) -> Dom {
    let name = field(app, Field::Ssh(SshField::Name), &ws.ssh_ui.drafts.name, "azworkspace-key-name", "azworkspace-key-name-placeholder", "workspace-key-name", "gap: 3px;");
    let make = primary(app, "azworkspace-key-make", "workspace-key-new-yes", act(KeyAct::New));
    sheet_body("workspace-key-new-sheet", said(ws).into_iter().chain([name, controls(vec![cancel(app), make])]).collect())
}

/// "Put on server": the servers that the key does not open yet.
fn put_sheet(ws: &Ws, app: &RefAny, key: &ListedKey) -> Dom {
    let servers = ws.workspace.servers.iter().filter(|server| !key.opens(&server.id));
    let rows = servers.map(|server| match can_be_put(key, server) {
        Ok(()) => {
            let line = pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![icon("dns"), plain(&server.name), muted(&server.host)]);
            pressable(app, pieces::column(ROW, vec![line]), &server.name, act(KeyAct::Put { key: key.id.clone(), server: server.id.clone() })).with_id(format!("workspace-key-put-{}", server.id).as_str())
        }
        Err(NotPut::NoSignIn) => muted(&t_args("azworkspace-key-put-no-login", &[("server", Arg::from(server.name.as_str()))])),
        Err(NotPut::TypeNotTaken) => muted(&t_args("azworkspace-key-put-type", &[("server", Arg::from(server.name.as_str()))])),
    });
    sheet_body("workspace-key-put-sheet", rows.chain([controls(vec![cancel(app)])]).collect())
}

/// "Delete key": what goes, and which servers it opens no longer. A key that the app signs in with does not come this far.
fn delete_sheet(ws: &Ws, app: &RefAny, key: &ListedKey) -> Dom {
    let mut rows = vec![plain(&t_args("azworkspace-key-delete-ask", &[("key", Arg::from(key.name.as_str()))]))];
    let servers: Vec<String> = key.shown_on().filter(|used| **used != UsedOn::AnyHost).map(used_words).collect();
    if !servers.is_empty() {
        rows.push(plain(&t_args("azworkspace-key-delete-locks", &[("servers", Arg::from(servers.join(", ")))])).with_id("workspace-key-delete-locks"));
    }
    if crate::ws_key_work::waits(ws, &key.id) {
        rows.push(plain(&t("azworkspace-key-delete-waits")).with_id("workspace-key-delete-waits"));
    }
    if key.used_on.contains(&UsedOn::AnyHost) {
        rows.push(plain(&t("azworkspace-key-delete-any")));
    } else if servers.is_empty() {
        rows.push(plain(&t("azworkspace-key-delete-unknown")));
    }
    rows.push(controls(vec![cancel(app), danger(app, "azworkspace-key-delete-yes", "workspace-key-delete-yes", act(KeyAct::Delete(key.id.clone())))]));
    sheet_body("workspace-key-delete-sheet", rows)
}

/// A sheet about a key that is gone from the list by now.
fn gone(app: &RefAny) -> Dom {
    sheet_body("workspace-key-gone", vec![plain(&t("azworkspace-keys-none")), controls(vec![cancel(app)])])
}

/// The sheets.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &KeySheet) -> (&'static str, Dom) {
    let name_of = |server: &str| ws.workspace.server(server).map(|s| s.name.clone()).unwrap_or_default();
    match sheet {
        KeySheet::New => ("azworkspace-key-new", new_sheet(ws, app)),
        KeySheet::Put { key } => ("azworkspace-key-put", listed_key(ws, key).map_or_else(|| gone(app), |key| put_sheet(ws, app, &key))),
        KeySheet::Delete { key } => ("azworkspace-key-delete", listed_key(ws, key).map_or_else(|| gone(app), |key| delete_sheet(ws, app, &key))),
        KeySheet::Replace { key: id } => {
            let key = listed_key(ws, id);
            let mut hosts: Vec<String> = Vec::new();
            for spot in key.as_ref().and_then(|key| key.replaced_on().ok()).unwrap_or_default() {
                let name = match spot {
                    Spot::Host(name) | Spot::Server { name, .. } => name,
                };
                if !hosts.contains(&name) {
                    hosts.push(name);
                }
            }
            let hosts = hosts.join(", ");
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
