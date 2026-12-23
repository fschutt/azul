//! The sheets of the Stores tab: connect a store, a new secret, a value that was asked for, Edit,
//! the question before a new value is made, and the questions before a secret or a store is
//! deleted.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog. Each form
//! stops at the answer of the library: a refusal is shown inside the sheet, in the words the library's
//! kind gives (`StoreError::words`). The sheet shows the rule of a name or a target in words before
//! anything is typed, with the numbers of the library's caps.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    secret_stores::{ScopeKind, SecretKey, StoreKind, SCOPE_KINDS, STORE_KINDS},
    secrets_flow::{scope_words, DeletePlan, LOCAL_RUNNER},
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_group_sheets::said,
    ws_groups_ui::chip,
    ws_look::{self, area, button, code_block, controls, danger, field, heading, muted, plain, primary, secret_field},
    ws_secrets::{SecretField, SecretSheet, SecretsAct},
};

fn act(a: SecretsAct) -> Act {
    Act::Secrets(a)
}

fn input(which: SecretField) -> Field {
    Field::Secrets(which)
}

/// "Cancel" and the button that does it.
fn foot(app: &RefAny, buttons: Vec<Dom>) -> Dom {
    let mut row = vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", Act::CloseSheet)];
    row.extend(buttons);
    controls(row)
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &SecretSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        SecretSheet::Connect => ("azworkspace-store-sheet-connect", connect(ws, app)),
        SecretSheet::New => ("azworkspace-kept-sheet-new", new_secret(ws, app)),
        SecretSheet::Shown => ("azworkspace-kept-sheet-shown", shown(ws, app)),
        SecretSheet::Edit => ("azworkspace-kept-sheet-edit", edit(ws, app)),
        SecretSheet::Rotate(key) => ("azworkspace-kept-sheet-rotate", rotate(ws, app, key)),
        SecretSheet::DeleteSecret(plan) => ("azworkspace-kept-sheet-delete", delete_secret(ws, app, plan)),
        SecretSheet::DeleteStore(name) => ("azworkspace-store-sheet-delete", delete_store(ws, app, name)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

// ---- connect a store ----

fn connect(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.secrets_ui;
    let caps = ws.secret_caps();
    let drafts = &ws.drafts.secrets;
    let kinds: Vec<Dom> = STORE_KINDS
        .iter()
        .map(|kind| chip(app, &ws_look::say(&kind.label()), &format!("workspace-store-kind-{}", kind.id()), act(SecretsAct::PickKind(*kind)), ui.kind == *kind))
        .collect();
    let mut rows = vec![pieces::flex_row("gap: 6px; flex-wrap: wrap;", kinds)];
    rows.extend(said(ws));
    rows.push(field(app, input(SecretField::StoreName), &drafts.store_name, "azworkspace-store-name", "azworkspace-store-name-ph", "workspace-store-name", "gap: 3px;"));
    rows.push(muted(&t_args("azworkspace-store-name-rule", &[("max", Arg::from(caps.target_chars))])));
    let (address_ph, howto) = match ui.kind {
        StoreKind::Libsql => ("azworkspace-store-address-ph-libsql", "azworkspace-store-howto-libsql"),
        StoreKind::Vault => ("azworkspace-store-address-ph-vault", "azworkspace-store-howto-vault"),
        StoreKind::Azlin => ("azworkspace-store-address-ph-azlin", "azworkspace-store-howto-azlin"),
    };
    rows.push(field(app, input(SecretField::StoreAddress), &drafts.store_address, "azworkspace-store-address", address_ph, "workspace-store-address", "gap: 3px;"));
    if ui.kind.needs_token() {
        rows.push(secret_field(app, input(SecretField::StoreToken), &drafts.store_token, "azworkspace-store-token", "azworkspace-store-token-ph", "workspace-store-token", "gap: 3px;"));
    }
    rows.push(muted(&t(howto)));
    rows.push(foot(app, vec![primary(app, "azworkspace-store-connect-go", "workspace-store-connect", act(SecretsAct::Connect))]));
    rows
}

// ---- a new secret ----

/// The line that says what the scope names, before anything is typed.
fn target_rule(kind: ScopeKind) -> &'static str {
    match kind {
        ScopeKind::Org => "azworkspace-kept-target-hint-org",
        ScopeKind::Repo => "azworkspace-kept-target-hint-repo",
        ScopeKind::Env => "azworkspace-kept-target-hint-env",
        ScopeKind::Runner => "azworkspace-kept-target-hint-runner",
    }
}

fn new_secret(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.secrets_ui;
    let caps = ws.secret_caps();
    let drafts = &ws.drafts.secrets;
    let mut rows = vec![
        muted(&t_args("azworkspace-kept-new-intro", &[("store", Arg::from(ui.view.active.as_str()))])),
        muted(&t_args("azworkspace-kept-name-rule", &[("max", Arg::from(caps.name_chars))])),
    ];
    rows.extend(said(ws));
    rows.push(field(app, input(SecretField::Name), &drafts.name, "azworkspace-kept-name", "azworkspace-kept-name-ph", "workspace-kept-name", "gap: 3px;"));
    // the scope: a choice among four, never a text
    let scopes: Vec<Dom> = SCOPE_KINDS
        .iter()
        .map(|kind| chip(app, &ws_look::say(&kind.label()), &format!("workspace-kept-scope-{}", kind.id()), act(SecretsAct::PickScope(*kind)), ui.scope == *kind))
        .collect();
    rows.push(muted(&t("azworkspace-kept-scope")));
    rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", scopes));
    rows.push(muted(&t_args(target_rule(ui.scope), &[("max", Arg::from(caps.target_chars))])));
    if ui.scope.needs_target() {
        if ui.scope == ScopeKind::Runner {
            // the chip says the name of the server and picks the name its AzCI goes by: a job is matched with that one
            let pick = |label: &str, id: &str, target: &str| chip(app, label, id, act(SecretsAct::PickTarget(target.to_string())), drafts.target == target);
            let mut runners = vec![pick(&t("azworkspace-kept-runner-here"), "workspace-kept-runner-local", LOCAL_RUNNER)];
            runners.extend(ws.workspace.runner_targets().iter().enumerate().map(|(i, (name, target))| pick(name, &format!("workspace-kept-runner-{i}"), target)));
            rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", runners));
        }
        rows.push(field(app, input(SecretField::Target), &drafts.target, "azworkspace-kept-target", "azworkspace-kept-target-ph", "workspace-kept-target", "gap: 3px;"));
    }
    rows.push(area(app, input(SecretField::Value), &drafts.value, "azworkspace-kept-value", "azworkspace-kept-value-ph", "workspace-kept-value-field"));
    rows.push(muted(&t_args("azworkspace-kept-value-note", &[("max", Arg::from(caps.value_bytes))])));
    rows.push(foot(
        app,
        vec![
            button(app, "azworkspace-kept-random", "workspace-kept-random", act(SecretsAct::MakeRandom)),
            primary(app, "azworkspace-kept-save", "workspace-kept-save", act(SecretsAct::Save)),
        ],
    ));
    rows
}

// ---- a value on the screen ----

/// What the sheet says about the secret: its name, where it applies and its version.
fn who(key: &SecretKey, version: u64) -> Dom {
    pieces::column(
        "gap: 2px;",
        vec![
            heading(&key.name),
            muted(&format!("{}. {}", ws_look::say(&scope_words(&key.scope)), t_args("azworkspace-kept-version-only", &[("version", Arg::from(version))]))),
        ],
    )
}

fn shown(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let Some(value) = ws.secrets_ui.shown.as_ref() else {
        return vec![muted(&t("azworkspace-kept-gone")), controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)])];
    };
    let mut rows = vec![who(&value.key, value.version)];
    rows.extend(said(ws));
    rows.push(code_block("workspace-kept-value-shown", value.value.as_str()));
    rows.push(controls(vec![primary(app, "azworkspace-kept-hide", "workspace-kept-hide", act(SecretsAct::Hide))]));
    rows
}

// ---- Edit ----

fn edit(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.secrets_ui;
    let caps = ws.secret_caps();
    let Some(current) = ui.shown.as_ref() else {
        return vec![muted(&t("azworkspace-kept-gone")), controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)])];
    };
    let mut rows = vec![who(&current.key, current.version)];
    if current.value.is_empty() {
        rows.push(muted(&t("azworkspace-kept-edit-blind")));
    } else {
        rows.push(code_block("workspace-kept-value-shown", current.value.as_str()));
    }
    rows.extend(said(ws));
    let mut buttons = Vec::new();
    if ui.conflict.is_some() {
        buttons.push(button(app, "azworkspace-kept-edit-reload", "workspace-kept-reload", act(SecretsAct::EditReload)));
    }
    buttons.push(primary(app, "azworkspace-kept-save", "workspace-kept-edit-save", act(SecretsAct::EditSave)));
    rows.push(area(app, input(SecretField::NewValue), &ws.drafts.secrets.new_value, "azworkspace-kept-edit-new", "azworkspace-kept-value-ph", "workspace-kept-new-value-field"));
    rows.push(muted(&t_args("azworkspace-kept-value-note", &[("max", Arg::from(caps.value_bytes))])));
    rows.push(foot(app, buttons));
    rows
}

// ---- a new random value ----

fn rotate(ws: &Ws, app: &RefAny, key: &SecretKey) -> Vec<Dom> {
    let mut rows = vec![heading(&t_args("azworkspace-kept-rotate-title", &[("name", Arg::from(key.name.as_str()))])), plain(&t("azworkspace-kept-rotate-lead"))];
    rows.extend(said(ws));
    rows.push(foot(app, vec![primary(app, "azworkspace-kept-rotate-go", "workspace-kept-rotate-go", act(SecretsAct::Rotate(key.clone())))]));
    rows
}

// ---- deleting ----

fn delete_secret(ws: &Ws, app: &RefAny, plan: &DeletePlan) -> Vec<Dom> {
    let mut rows = vec![
        heading(&t_args("azworkspace-kept-delete-title", &[("name", Arg::from(plan.key.name.as_str())), ("store", Arg::from(plan.key.store.as_str()))])),
        muted(&ws_look::say(&scope_words(&plan.key.scope))),
        plain(&t("azworkspace-kept-delete-lead")),
    ];
    if !plan.runners.is_empty() {
        rows.push(plain(&t_args("azworkspace-kept-delete-runners", &[("runners", Arg::from(plan.runners.join(", ")))])));
    } else if !plan.last_of_name {
        rows.push(muted(&t("azworkspace-kept-delete-other-scope")));
    }
    rows.extend(said(ws));
    rows.push(foot(app, vec![danger(app, "azworkspace-kept-delete-go", "workspace-kept-delete-go", act(SecretsAct::DeleteSecret))]));
    rows
}

fn delete_store(ws: &Ws, app: &RefAny, name: &str) -> Vec<Dom> {
    let mut rows = vec![heading(&t_args("azworkspace-store-delete-title", &[("name", Arg::from(name))])), plain(&t("azworkspace-store-delete-lead"))];
    rows.extend(said(ws));
    rows.push(foot(app, vec![danger(app, "azworkspace-store-delete-go", "workspace-store-delete-go", act(SecretsAct::DeleteStore(name.to_string())))]));
    rows
}

#[cfg(test)]
#[path = "ws_secret_sheets_test.rs"]
mod ws_secret_sheets_test;
