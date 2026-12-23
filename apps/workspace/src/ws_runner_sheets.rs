//! The sheets of the Runners section: one runner (a phone's page for it), the name of a secret to
//! put into the list or to change, the question before a name or an agent is taken out, the form
//! of a new agent.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog. Each
//! form stops at the model's answer: a refusal is shown inside the sheet, in the words the model
//! gives. A secret is a name: no form here asks for a value.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};

use azworkspace_core::admin_model::Workspace;

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_group_sheets::said_words,
    ws_look::{button, controls, danger, field, heading, muted, plain, primary},
    ws_runners::{runner_behind, RunnerField, RunnerSheet, RunnersAct, RunnersUi},
    ws_runners_ui::{act, runner_card, title_of},
};

/// The key the look layer gives a field of the forms.
fn key(field: RunnerField) -> Field {
    Field::Runners(field)
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(st: &RunnersUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &RunnerSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        RunnerSheet::Runner { id } => ("azworkspace-runners-sheet-runner", runner(model, f, app, id)),
        RunnerSheet::Secret { rename } => (
            if rename.is_some() { "azworkspace-secrets-sheet-rename" } else { "azworkspace-secrets-sheet-new" },
            secret(st, model, f, app, rename.is_some()),
        ),
        RunnerSheet::RemoveSecret { id } => ("azworkspace-secrets-sheet-remove", remove_secret(model, f, app, sheet, id)),
        RunnerSheet::Agent => ("azworkspace-agents-sheet-new", agent(st, model, f, app)),
        RunnerSheet::RemoveAgent { id } => ("azworkspace-agents-sheet-remove", remove_agent(model, f, app, sheet, id)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// "Cancel" and the button that does it. A phone's "Cancel" goes back to the runner it came from.
fn foot(app: &RefAny, back: Option<&str>, ok: Dom) -> Dom {
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(RunnersAct::Back(back.map(str::to_string))));
    controls(vec![cancel, ok])
}

// ---- one runner ----

fn runner(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.push(runner_card(model, f, app, id));
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}

// ---- the secret names ----

fn secret(st: &RunnersUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, renaming: bool) -> Vec<Dom> {
    let mut rows = vec![muted(&t("azworkspace-secrets-name-note"))];
    rows.extend(said_words(f.notice));
    rows.push(field(app, key(RunnerField::Secret), st.drafts.get(RunnerField::Secret), "azworkspace-secrets-name", "azworkspace-secrets-name-placeholder", "workspace-secret-name", "gap: 3px;"));
    let go = primary(app, if renaming { "azworkspace-secrets-rename-go" } else { "azworkspace-secrets-add-go" }, "workspace-secret-save", act(RunnersAct::SaveSecret));
    rows.push(foot(app, runner_behind(st, model, f).as_deref(), go));
    rows
}

fn remove_secret(model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &RunnerSheet, id: &str) -> Vec<Dom> {
    let name = title_of(model, sheet);
    let mut rows = vec![heading(&t_args("azworkspace-secrets-remove-title", &[("name", Arg::from(name.as_str()))])), plain(&t("azworkspace-secrets-remove-lead"))];
    rows.extend(said_words(f.notice));
    let go = danger(app, "azworkspace-secrets-remove-go", "workspace-secret-remove-go", act(RunnersAct::RemoveSecret(id.to_string())));
    rows.push(foot(app, None, go));
    rows
}

// ---- the agents ----

fn agent(st: &RunnersUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = Vec::new();
    rows.extend(said_words(f.notice));
    rows.push(field(app, key(RunnerField::Agent), st.drafts.get(RunnerField::Agent), "azworkspace-agents-name", "azworkspace-agents-name-placeholder", "workspace-agent-name", "gap: 3px;"));
    let go = primary(app, "azworkspace-agents-add-go", "workspace-agent-save", act(RunnersAct::SaveAgent));
    rows.push(foot(app, runner_behind(st, model, f).as_deref(), go));
    rows
}

fn remove_agent(model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &RunnerSheet, id: &str) -> Vec<Dom> {
    let name = title_of(model, sheet);
    let mut rows = vec![heading(&t_args("azworkspace-agents-remove-title", &[("name", Arg::from(name.as_str()))])), plain(&t("azworkspace-agents-remove-lead"))];
    rows.extend(said_words(f.notice));
    let go = danger(app, "azworkspace-agents-remove-go", "workspace-agent-remove-go", act(RunnersAct::RemoveAgent(id.to_string())));
    rows.push(foot(app, None, go));
    rows
}
