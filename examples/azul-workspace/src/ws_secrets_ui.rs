//! The Stores tab of the Runners section: the stores that keep the values of secrets (a file on this
//! computer, a Turso database, a vault), and the secrets kept in the active one.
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
    secret_stores::{SecretInfo, SecretKey, StoreEntry},
    secrets_flow::scope_words,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_groups::date_words,
    ws_groups_ui::{icon_in, tag, GREEN, GREY, YELLOW},
    ws_look::{self, button, card, controls, frame_page, heading, idle_button, muted, plain, primary},
    ws_secrets::{SecretSheet, SecretsAct},
    Manager,
};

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
        pieces::block("font-family: monospace; font-size: 11px; opacity: 0.7; word-break: break-all;", pieces::text(store.address.as_str())),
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
    pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;", cells)
        .with_id(row_id("store", "row", index).as_str())
}

fn secret_row(ws: &Ws, app: &RefAny, store: &str, info: &SecretInfo, index: usize, may: bool) -> Dom {
    let key = SecretKey { store: store.to_string(), scope: info.scope.clone(), name: info.name.clone() };
    let seen = ws.workspace.runners_seeing_secret(&info.name);
    let seen_by = if seen.is_empty() { t("azworkspace-secrets-seen-by-none") } else { t_args("azworkspace-secrets-seen-by", &[("runners", Arg::from(seen.join(", ")))]) };
    let made = t_args("azworkspace-kept-version", &[("version", Arg::from(info.version)), ("date", Arg::from(date_words(day_of(info.created_at))))]);
    let scope = ws_look::say(&scope_words(&info.scope));
    let lines = vec![
        pieces::block("font-weight: bold; font-size: 14px; word-break: break-all;", pieces::text(info.name.as_str())),
        muted(&format!("{scope}. {made}")),
        muted(&seen_by),
    ];
    let mut cells = vec![icon_in("password", "#8a8a8a"), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines)];
    if may {
        let show = act(SecretsAct::Show(key.clone()));
        let show = if ws.services.secrets.check.can_ask() {
            button(app, "azworkspace-kept-show", &row_id("kept", "show", index), show)
        } else {
            idle_button(app, "azworkspace-kept-show", &row_id("kept", "show", index), show, "azworkspace-kept-check-unavailable")
        };
        cells.push(controls(vec![
            show,
            button(app, "azworkspace-kept-edit", &row_id("kept", "edit", index), act(SecretsAct::EditOpen(key.clone()))),
            button(app, "azworkspace-kept-rotate", &row_id("kept", "rotate", index), act(SecretsAct::Sheet(SecretSheet::Rotate(key.clone())))),
            button(app, "azworkspace-kept-delete", &row_id("kept", "delete", index), act(SecretsAct::AskDelete(key))),
        ]));
    }
    pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;", cells)
        .with_id(row_id("kept", "row", index).as_str())
}

/// The page of the Stores tab.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let view = &ws.secrets_ui.view;
    let allowed = ws.workspace.may_manage_secrets(&ws.actor());
    let may = allowed.is_ok();
    let connect = if may {
        primary(app, "azworkspace-stores-add", "workspace-store-add", act(SecretsAct::Sheet(SecretSheet::Connect)))
    } else {
        idle_button(app, "azworkspace-stores-add", "workspace-store-add", act(SecretsAct::Sheet(SecretSheet::Connect)), "azworkspace-kept-not-allowed")
    };
    let mut children = vec![
        controls(vec![connect, button(app, "azworkspace-stores-reload", "workspace-store-reload", act(SecretsAct::Reload))]),
        card("workspace-stores-note", vec![plain(&t("azworkspace-stores-intro"))]),
    ];
    if let Err(words) = &allowed {
        children.push(muted(&ws_look::say(words)).with_id("workspace-stores-not-allowed"));
    }
    if let Some(words) = &view.keyring {
        children.push(pieces::column(&format!("background: {YELLOW}; border-radius: 8px;"), vec![card("workspace-stores-keyring", vec![plain(&ws_look::say(words))])]));
    }
    if !ws.secrets_ui.loaded {
        children.push(muted(&t("azworkspace-stores-not-loaded")).with_id("workspace-stores-not-loaded"));
        return frame_page("workspace-page-stores", children);
    }
    // the stores
    children.push(heading(&t("azworkspace-stores-heading")));
    for (i, store) in view.stores.iter().enumerate() {
        children.push(store_row(ws, app, store, i, may));
    }
    // the secrets of the active store
    if view.keyring.is_none() && !view.active.is_empty() {
        children.push(heading(&t_args("azworkspace-kept-heading", &[("store", Arg::from(view.active.as_str()))])));
        if may {
            children.push(controls(vec![primary(app, "azworkspace-kept-add", "workspace-kept-add", act(SecretsAct::Sheet(SecretSheet::New)))]));
        }
        if let Some(words) = &view.problem {
            children.push(card("workspace-kept-problem", vec![plain(&ws_look::say(words))]));
        } else if view.secrets.is_empty() {
            children.push(muted(&t("azworkspace-kept-empty")).with_id("workspace-kept-empty"));
        }
        for (i, info) in view.secrets.iter().enumerate() {
            children.push(secret_row(ws, app, &view.active, info, i, may));
        }
    }
    frame_page("workspace-page-stores", children)
}

#[cfg(test)]
#[path = "ws_secrets_ui_test.rs"]
mod ws_secrets_ui_test;
