//! The sheets of the Runners section: one runner (a phone's page for it), the name of a secret to
//! put into the list or to change, the question before a name or an agent is taken out, the form
//! of a new agent, and what the compute choice means before it is turned on.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog. Each
//! form stops at the model's answer: a refusal is shown inside the sheet, in the words the model
//! gives. A secret is a name: no form here asks for a value.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_group_sheets::said,
    ws_look::{button, controls, danger, field, heading, idle_button, muted, plain, primary},
    ws_runners::{RunnerSheet, RunnersAct},
    ws_runners_ui::{act, runner_card, switch, title_of},
};

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &RunnerSheet) -> &'static str {
    match sheet {
        RunnerSheet::Runner { .. } => "runner",
        RunnerSheet::Secret { rename: None } => "secret-new",
        RunnerSheet::Secret { rename: Some(_) } => "secret-rename",
        RunnerSheet::RemoveSecret { .. } => "secret-remove",
        RunnerSheet::Agent => "agent-new",
        RunnerSheet::RemoveAgent { .. } => "agent-remove",
        RunnerSheet::Compute { .. } => "compute",
    }
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &RunnerSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        RunnerSheet::Runner { id } => ("azworkspace-runners-sheet-runner", runner(ws, app, id)),
        RunnerSheet::Secret { rename } => (
            if rename.is_some() { "azworkspace-secrets-sheet-rename" } else { "azworkspace-secrets-sheet-new" },
            secret(ws, app, rename.is_some()),
        ),
        RunnerSheet::RemoveSecret { id } => ("azworkspace-secrets-sheet-remove", remove_secret(ws, app, sheet, id)),
        RunnerSheet::Agent => ("azworkspace-agents-sheet-new", agent(ws, app)),
        RunnerSheet::RemoveAgent { id } => ("azworkspace-agents-sheet-remove", remove_agent(ws, app, sheet, id)),
        RunnerSheet::Compute { runner } => ("azworkspace-compute-sheet-title", compute(ws, app, runner)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// "Cancel" and the button that does it. A phone's "Cancel" goes back to the runner it came from.
fn foot(app: &RefAny, back: Option<&str>, ok: Dom) -> Dom {
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(RunnersAct::Back(back.map(str::to_string))));
    controls(vec![cancel, ok])
}

// ---- one runner ----

fn runner(ws: &Ws, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(runner_card(ws, app, id));
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}

// ---- the secret names ----

fn secret(ws: &Ws, app: &RefAny, renaming: bool) -> Vec<Dom> {
    let mut rows = vec![muted(&t("azworkspace-secrets-name-note"))];
    rows.extend(said(ws));
    rows.push(field(app, Field::SecretName, &ws.drafts.runner_secret, "azworkspace-secrets-name", "azworkspace-secrets-name-placeholder", "workspace-secret-name", "gap: 3px;"));
    let go = primary(app, if renaming { "azworkspace-secrets-rename-go" } else { "azworkspace-secrets-add-go" }, "workspace-secret-save", act(RunnersAct::SaveSecret));
    rows.push(foot(app, crate::ws_runners::runner_behind(ws).as_deref(), go));
    rows
}

fn remove_secret(ws: &Ws, app: &RefAny, sheet: &RunnerSheet, id: &str) -> Vec<Dom> {
    let name = title_of(ws, sheet);
    let mut rows = vec![heading(&t_args("azworkspace-secrets-remove-title", &[("name", Arg::from(name.as_str()))])), plain(&t("azworkspace-secrets-remove-lead"))];
    rows.extend(said(ws));
    let go = danger(app, "azworkspace-secrets-remove-go", "workspace-secret-remove-go", act(RunnersAct::RemoveSecret(id.to_string())));
    rows.push(foot(app, None, go));
    rows
}

// ---- the agents ----

fn agent(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = vec![muted(&t("azworkspace-agents-new-note"))];
    rows.extend(said(ws));
    rows.push(field(app, Field::AgentName, &ws.drafts.runner_agent, "azworkspace-agents-name", "azworkspace-agents-name-placeholder", "workspace-agent-name", "gap: 3px;"));
    let go = primary(app, "azworkspace-agents-add-go", "workspace-agent-save", act(RunnersAct::SaveAgent));
    rows.push(foot(app, crate::ws_runners::runner_behind(ws).as_deref(), go));
    rows
}

fn remove_agent(ws: &Ws, app: &RefAny, sheet: &RunnerSheet, id: &str) -> Vec<Dom> {
    let name = title_of(ws, sheet);
    let mut rows = vec![heading(&t_args("azworkspace-agents-remove-title", &[("name", Arg::from(name.as_str()))])), plain(&t("azworkspace-agents-remove-lead"))];
    rows.extend(said(ws));
    let go = danger(app, "azworkspace-agents-remove-go", "workspace-agent-remove-go", act(RunnersAct::RemoveAgent(id.to_string())));
    rows.push(foot(app, None, go));
    rows
}

// ---- compute ----

fn compute(ws: &Ws, app: &RefAny, runner: &str) -> Vec<Dom> {
    let name = title_of(ws, &RunnerSheet::Compute { runner: runner.to_string() });
    let mut rows = vec![
        heading(&t_args("azworkspace-compute-sheet-lead", &[("runner", Arg::from(name.as_str()))])),
        plain(&t("azworkspace-compute-what-1")),
        plain(&t("azworkspace-compute-what-2")),
        plain(&t("azworkspace-compute-what-3")),
        muted(&t("azworkspace-compute-note")),
        switch(app, "workspace-compute-understood", &t("azworkspace-compute-understand"), ws.runners_ui.understood, act(RunnersAct::Understood(!ws.runners_ui.understood)), true),
    ];
    rows.extend(said(ws));
    let go = if ws.runners_ui.understood {
        primary(app, "azworkspace-compute-go", "workspace-compute-go", act(RunnersAct::ComputeOn(runner.to_string())))
    } else {
        idle_button(app, "azworkspace-compute-go", "workspace-compute-go", act(RunnersAct::ComputeOn(runner.to_string())), "azworkspace-runners-compute-confirm")
    };
    rows.push(foot(app, None, go));
    rows
}

#[cfg(test)]
#[path = "ws_runner_sheets_test.rs"]
mod ws_runner_sheets_test;
