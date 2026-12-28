//! The page of the secrets of the jobs: the names without a value, the secrets of the store in use, and the stores that keep the values (a
//! file on this computer, a Turso database, a vault).
//!
//! A row says what the library says: the kind, the address, what the token may do (once it was
//! tested in this run), and which store is in use. The library refuses what it must (the active store
//! is not forgotten, a name is not taken twice); this page shows its words and decides nothing.
//! A value is never on this page: "Show" and "Edit" open a sheet after the check on this computer.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    groups::day_of,
    runners::SecretRef,
    secret_stores::{SecretInfo, SecretKey, StoreEntry},
    secrets_flow::{job_line, scope_words},
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_groups::date_words,
    ws_groups_ui::{icon_in, tag, GREEN, GREY, YELLOW},
    ws_runners::{RunnerSheet, RunnersAct},
    ws_runners_ui::seen_by,
    ws_look::{self, button, card, code, controls, frame_page, heading, idle_button, muted, plain, primary},
    ws_secrets::{SecretSheet, SecretsAct},
    Manager,
};

const ROW: &str = "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;";

/// A button of the stores and the kept secrets as an `Act`.
pub(crate) fn act(a: SecretsAct) -> Act {
    Act::Secrets(a)
}

/// The id of a store or a secret in the id of its button: the position in the list.
fn row_id(what: &str, part: &str, index: usize) -> String {
    format!("workspace-{what}-{part}-{index}")
}

fn store_row(ws: &Ws, app: &RefAny, store: &StoreEntry, index: usize, may: bool) -> Dom {
    let active = ws.secrets_ui.view.active == store.name;
    let mut tags = vec![tag(&ws_look::say(&store.kind.label()), GREY)];
    if let Some(access) = ws.secrets_ui.access_of(&store.name) {
        tags.push(tag(&ws_look::say(&access.label()), GREY));
    }
    if active {
        tags.push(tag(&t("azworkspace-store-active"), GREEN));
    }
    let lines = vec![
        pieces::block("font-weight: bold; font-size: 14px;", pieces::text(store.name.as_str())),
        pieces::selectable(pieces::address(store.address.as_str())),
    ];
    let mut cells = vec![icon_in("key", "#8a8a8a"), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines), pieces::flex_row("gap: 6px; flex-wrap: wrap;", tags)];
    if may {
        let mut buttons = Vec::new();
        if !active {
            buttons.push(primary(app, "azworkspace-store-use", &row_id("store", "use", index), act(SecretsAct::Switch(store.name.clone()))));
        }
        if store.kind.needs_token() {
            buttons.push(button(app, "azworkspace-store-test", &row_id("store", "test", index), act(SecretsAct::CheckStore(store.name.clone()))));
        }
        buttons.push(button(app, "azworkspace-store-forget", &row_id("store", "forget", index), act(SecretsAct::Sheet(SecretSheet::DeleteStore(store.name.clone())))));
        cells.push(controls(buttons));
    }
    pieces::flex_row(ROW, cells)
        .with_id(row_id("store", "row", index).as_str())
}

fn secret_row(ws: &Ws, app: &RefAny, store: &str, info: &SecretInfo, index: usize, may: bool) -> Dom {
    let key = SecretKey { store: store.to_string(), scope: info.scope.clone(), name: info.name.clone() };
    let made = t_args("azworkspace-kept-version", &[("version", Arg::from(info.version)), ("date", Arg::from(date_words(day_of(info.created_at))))]);
    let scope = ws_look::say(&scope_words(&info.scope));
    let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px; word-break: break-all;", pieces::text(info.name.as_str())), muted(&format!("{scope}. {made}"))];
    lines.extend(seen_by(&ws.mesh_ui, &info.name).map(|line| muted(&line)));
    lines.push(code(&job_line(store, true, info)));
    let mut cells = vec![icon_in("password", "#8a8a8a"), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines)];
    if may {
        cells.push(controls(vec![
            button(app, "azworkspace-kept-show", &row_id("kept", "show", index), act(SecretsAct::Show(key.clone()))),
            button(app, "azworkspace-kept-edit", &row_id("kept", "edit", index), act(SecretsAct::EditOpen(key.clone()))),
            button(app, "azworkspace-kept-rotate", &row_id("kept", "rotate", index), act(SecretsAct::Sheet(SecretSheet::Rotate(key.clone())))),
            button(app, "azworkspace-kept-delete", &row_id("kept", "delete", index), act(SecretsAct::AskDelete(key))),
        ]));
    }
    pieces::flex_row(ROW, cells)
        .with_id(row_id("kept", "row", index).as_str())
}

/// The names a job asks for, or the names a store that was not read may hold: each with who gets it, "Enter value" (`fill`), a new name and the
/// way out of the list.
fn name_rows(ws: &Ws, app: &RefAny, names: &[&SecretRef], fill: bool, may: bool) -> Vec<Dom> {
    let row = |(i, secret): (usize, &&SecretRef)| {
        let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px; word-break: break-all;", pieces::text(secret.name.as_str()))];
        lines.extend(seen_by(&ws.mesh_ui, &secret.name).map(|line| muted(&line)));
        let mut cells = vec![icon_in("password", "#8a8a8a"), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines)];
        if may {
            let mut buttons = Vec::new();
            if fill {
                buttons.push(primary(app, "azworkspace-secrets-fill", &format!("workspace-secret-fill-{i}"), act(SecretsAct::Fill(secret.name.clone()))));
            }
            buttons.push(button(app, "azworkspace-secrets-rename", &format!("workspace-secret-rename-{i}"), Act::Runners(RunnersAct::Sheet(RunnerSheet::Secret { rename: Some(secret.id.clone()) }))));
            buttons.push(button(app, "azworkspace-secrets-remove", &format!("workspace-secret-remove-{i}"), Act::Runners(RunnersAct::Sheet(RunnerSheet::RemoveSecret { id: secret.id.clone() }))));
            cells.push(controls(buttons));
        }
        pieces::flex_row(ROW, cells).with_id(format!("workspace-secret-row-{i}").as_str())
    };
    names.iter().enumerate().map(row).collect()
}

/// The names of the list that the store in use holds no value for.
fn without_value(ws: &Ws) -> Vec<&SecretRef> {
    let kept = &ws.secrets_ui.view.secrets;
    ws.workspace.runners.secrets.iter().filter(|name| !kept.iter().any(|info| info.name.eq_ignore_ascii_case(&name.name))).collect()
}

/// The page of the secrets: what a job asks for and has no value first, then what is kept, then where it is kept.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let view = &ws.secrets_ui.view;
    let allowed = ws.workspace.may_manage_secrets(&ws.actor());
    let may = allowed.is_ok();
    // the first button does something: it needs a store that was read
    let is_open = ws.secrets_ui.loaded && view.keyring.is_none() && !view.active.is_empty();
    let is_read = is_open && view.problem.is_none();
    let mut children = Vec::new();
    if is_open && may {
        children.push(controls(vec![primary(app, "azworkspace-secrets-add", "workspace-kept-add", act(SecretsAct::Sheet(SecretSheet::New)))]));
    }
    if let Err(words) = &allowed {
        children.push(muted(&ws_look::say(words)).with_id("workspace-stores-not-allowed"));
    }
    if let Some(words) = &view.keyring {
        children.push(pieces::column(&format!("background: {YELLOW}; border-radius: 8px;"), vec![card("workspace-stores-keyring", vec![plain(&ws_look::say(words))])]));
    }
    if let Some(words) = view.problem.as_ref().filter(|_| is_open) {
        children.push(card("workspace-kept-problem", vec![plain(&ws_look::say(words))]));
    }
    if is_read {
        let open = without_value(ws);
        if !open.is_empty() {
            children.push(heading(&t("azworkspace-secrets-open")).with_id("workspace-secrets-open"));
            children.extend(name_rows(ws, app, &open, true, may));
        }
        if !view.secrets.is_empty() {
            children.push(heading(&t("azworkspace-secrets-kept")));
        } else if open.is_empty() {
            children.push(muted(&t("azworkspace-secrets-empty")).with_id("workspace-secrets-empty"));
        }
        for (i, info) in view.secrets.iter().enumerate() {
            children.push(secret_row(ws, app, &view.active, info, i, may));
        }
    } else {
        // until the key stores are read, the page shows all names in one list; after that the names without a value come first
        let all: Vec<&SecretRef> = ws.workspace.runners.secrets.iter().collect();
        children.extend(name_rows(ws, app, &all, false, may));
    }
    children.push(heading(&t("azworkspace-stores-heading")));
    if ws.secrets_ui.loaded {
        children.extend(view.stores.iter().enumerate().map(|(i, store)| store_row(ws, app, store, i, may)));
    } else {
        children.push(muted(&t("azworkspace-stores-not-loaded")).with_id("workspace-stores-not-loaded"));
    }
    let connect = act(SecretsAct::Sheet(SecretSheet::Connect));
    let connect = if may {
        button(app, "azworkspace-stores-add", "workspace-store-add", connect)
    } else {
        idle_button(app, "azworkspace-stores-add", "workspace-store-add", connect, "azworkspace-kept-not-allowed")
    };
    children.push(controls(vec![connect, button(app, "azworkspace-stores-reload", "workspace-store-reload", act(SecretsAct::Reload))]));
    frame_page("workspace-page-secrets", children)
}

#[cfg(test)]
#[path = "ws_secrets_ui_test.rs"]
mod ws_secrets_ui_test;
