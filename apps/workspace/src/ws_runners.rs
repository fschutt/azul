//! The runners: what the window holds of them while it runs, and what its buttons do.
//!
//! The model is the core crate's (`runners`, `runner_settings`): this file only decides who acts,
//! what is open and what a form holds, and it calls the model's commands. A refusal of the model
//! is words; they go to the notice and the sheet shows them. A command that worked asks for a
//! save. The person who acts is the one of the people sections (`Ws::actor`).
//!
//! No secret value is ever here: a secret is a name. A name that looks like a value is refused by
//! the model, and its draft is cleared at once, so that the text does not stay in memory.

use azworkspace_core::{
    admin_model::{Action, ServerRole},
    runners::{Duty, RunnersCtx},
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::Effect,
    ws_nav::View,
};

/// What lies over the page in the Runners section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RunnerSheet {
    /// One runner (a phone shows it as a sheet, a desktop beside the list).
    Runner { id: String },
    /// A new secret name, or the new name of `rename`.
    Secret { rename: Option<String> },
    /// Take a secret name out of the list: asked once.
    RemoveSecret { id: String },
    /// A new agent.
    Agent,
    /// Take an agent out of the list: asked once.
    RemoveAgent { id: String },
    /// What the compute choice means, before it is turned on.
    Compute { runner: String },
}

/// What the buttons of the Runners section do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RunnersAct {
    OpenRunner(String),
    /// Opens a sheet with its form empty (or with what the sheet is about).
    Sheet(RunnerSheet),
    /// A sheet is left: a phone goes back to the runner it was opened from.
    Back(Option<String>),
    /// The form that adds a server, for a runner.
    AddRunner,
    Duty { runner: String, duty: Duty, on: bool },
    Offload { runner: String, on: bool },
    Secret { runner: String, secret: String, on: bool },
    Agent { runner: String, agent: String, on: bool },
    SaveSecret,
    RemoveSecret(String),
    SaveAgent,
    ConfirmAgent(String),
    RemoveAgent(String),
    /// The sentence "I understand" of the compute sheet.
    Understood(bool),
    ComputeOn(String),
    ComputeOff(String),
    ComputeIdle { runner: String, idle_only: bool },
}

/// What the Runners section has open and what its sheets hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunnersUi {
    /// The runner the Runners tab shows.
    pub(crate) runner: Option<String>,
    /// Whether the person said they understand what the compute choice means.
    pub(crate) understood: bool,
}

impl Ws {
    /// Whether the person who acts may change the runners (what the model asks of them).
    pub(crate) fn may_change_runners(&self) -> bool {
        self.actor_role().is_some_and(|role| role.allows(Action::ManageServers))
    }
}

/// The runner the page shows: the one chosen if it is still a runner, else the first.
pub(crate) fn open_runner(ws: &Ws) -> Option<String> {
    let runners = ws.workspace.runner_servers();
    ws.runners_ui.runner.clone().filter(|id| runners.iter().any(|s| s.id == *id)).or_else(|| runners.first().map(|s| s.id.clone()))
}

/// The runner a sheet was opened from: only a phone's sheet of a runner leads on to other sheets,
/// and the sheet that is done goes back to it.
pub(crate) fn runner_behind(ws: &Ws) -> Option<String> {
    if ws.phone && ws.view() == View::Runners { open_runner(ws) } else { None }
}

/// The name of a runner, or what stands for one that is gone.
pub(crate) fn runner_name(ws: &Ws, id: &str) -> String {
    ws.workspace.server(id).map_or_else(|| id.to_string(), |s| s.name.clone())
}

/// The name of a secret, or what stands for one that is gone.
pub(crate) fn secret_name(ws: &Ws, id: &str) -> String {
    ws.workspace.runners.secret(id).map_or_else(|| id.to_string(), |s| s.name.clone())
}

/// The name of an agent, or what stands for one that is gone.
pub(crate) fn agent_name(ws: &Ws, id: &str) -> String {
    ws.workspace.runners.agent(id).map_or_else(|| id.to_string(), |a| a.name.clone())
}

/// Whether a model command worked: its first note goes to the notice, its refusal too.
pub(crate) fn done<T>(ws: &mut Ws, result: Outcome<T>, notes: impl FnOnce(T) -> Vec<Words>, out: &mut Vec<Effect>) -> bool {
    match result {
        Ok(value) => {
            ws.notice = notes(value).into_iter().next();
            out.push(Effect::Save);
            true
        }
        Err(words) => {
            ws.notice = Some(words);
            false
        }
    }
}

/// Where the window goes after a sheet is done: a phone back to the runner, a desktop to the page.
fn back_to(ws: &mut Ws, runner: Option<&str>) {
    ws.sheet = match (ws.phone, runner) {
        (true, Some(runner)) => Sheet::Runners(RunnerSheet::Runner { id: runner.to_string() }),
        _ => Sheet::None,
    };
}

/// Opens a sheet with its form empty (or with what the sheet is about).
fn open_sheet(ws: &mut Ws, sheet: RunnerSheet) {
    ws.drafts.runner_secret.clear();
    ws.drafts.runner_agent.clear();
    ws.runners_ui.understood = false;
    ws.field = Field::None;
    if let RunnerSheet::Secret { rename: Some(id) } = &sheet {
        ws.drafts.runner_secret = ws.workspace.runners.secret(id).map(|s| s.name.clone()).unwrap_or_default();
    }
    ws.notice = None;
    ws.sheet = Sheet::Runners(sheet);
}

/// What the buttons of the Runners section do.
pub(crate) fn reduce(ws: &mut Ws, act: RunnersAct, out: &mut Vec<Effect>) {
    let actor = ws.actor();
    let today = ws.today();
    match act {
        RunnersAct::OpenRunner(id) => {
            ws.runners_ui.runner = Some(id.clone());
            if ws.phone {
                ws.sheet = Sheet::Runners(RunnerSheet::Runner { id });
            }
        }
        RunnersAct::Sheet(sheet) => open_sheet(ws, sheet),
        RunnersAct::Back(runner) => back_to(ws, runner.as_deref()),
        RunnersAct::AddRunner => {
            if !ws.may_change_runners() {
                ws.notice = Some(Words::new("azworkspace-runners-not-allowed"));
                return;
            }
            if let Err(words) = ws.workspace.can_add_runner(&ws.limits) {
                ws.notice = Some(words);
                return;
            }
            ws.drafts.server_role = Some(ServerRole::Runner);
            crate::ws_actions::open_server_form(ws);
        }
        RunnersAct::Duty { runner, duty, on } => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_duty(&c, &runner, duty, on);
            done(ws, result, |()| Vec::new(), out);
        }
        RunnersAct::Offload { runner, on } => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_team_offload(&c, &runner, on);
            done(ws, result, |()| Vec::new(), out);
        }
        RunnersAct::Secret { runner, secret, on } => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_secret_access(&c, &runner, &secret, on);
            done(ws, result, |()| Vec::new(), out);
        }
        RunnersAct::Agent { runner, agent, on } => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_agent_access(&c, &runner, &agent, on);
            done(ws, result, |()| Vec::new(), out);
        }
        RunnersAct::SaveSecret => save_secret(ws, &actor, today, out),
        RunnersAct::RemoveSecret(id) => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.remove_secret(&c, &id);
            if done(ws, result, |notes| notes, out) {
                ws.sheet = Sheet::None;
            }
        }
        RunnersAct::SaveAgent => save_agent(ws, &actor, today, out),
        RunnersAct::ConfirmAgent(id) => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.confirm_agent(&c, &id);
            done(ws, result, |()| Vec::new(), out);
        }
        RunnersAct::RemoveAgent(id) => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.remove_agent(&c, &id);
            if done(ws, result, |()| Vec::new(), out) {
                ws.sheet = Sheet::None;
            }
        }
        RunnersAct::Understood(yes) => ws.runners_ui.understood = yes,
        RunnersAct::ComputeOn(runner) => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_compute(&c, &runner, true, ws.runners_ui.understood);
            if done(ws, result, |()| Vec::new(), out) {
                ws.runners_ui.understood = false;
                ws.sheet = Sheet::None;
            }
        }
        RunnersAct::ComputeOff(runner) => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_compute(&c, &runner, false, false);
            done(ws, result, |()| Vec::new(), out);
        }
        RunnersAct::ComputeIdle { runner, idle_only } => {
            let c = RunnersCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_compute_idle_only(&c, &runner, idle_only);
            done(ws, result, |()| Vec::new(), out);
        }
    }
}

/// "Add the name" or "Rename" of the secret sheet.
fn save_secret(ws: &mut Ws, actor: &str, today: u32, out: &mut Vec<Effect>) {
    let Sheet::Runners(RunnerSheet::Secret { rename }) = ws.sheet.clone() else { return };
    let typed = ws.drafts.runner_secret.clone();
    let c = RunnersCtx { actor, today, limits: &ws.limits };
    let result = match rename {
        Some(id) => ws.workspace.rename_secret(&c, &id, &typed),
        None => ws.workspace.add_secret(&c, &typed).map(|added| added.notes),
    };
    match result {
        Ok(notes) => {
            ws.notice = notes.into_iter().next();
            ws.drafts.runner_secret.clear();
            out.push(Effect::Save);
            let behind = runner_behind(ws);
            back_to(ws, behind.as_deref());
        }
        Err(words) => {
            // a text that looks like a secret is not kept: it is cleared with the refusal
            if words.key == "azworkspace-runners-looks-like-value" {
                ws.drafts.runner_secret.clear();
            }
            ws.notice = Some(words);
        }
    }
}

/// "Add the agent" of the agent sheet.
fn save_agent(ws: &mut Ws, actor: &str, today: u32, out: &mut Vec<Effect>) {
    if !matches!(ws.sheet, Sheet::Runners(RunnerSheet::Agent)) {
        return;
    }
    let typed = ws.drafts.runner_agent.clone();
    let c = RunnersCtx { actor, today, limits: &ws.limits };
    match ws.workspace.add_agent(&c, &typed) {
        Ok(added) => {
            ws.notice = added.notes.into_iter().next();
            ws.drafts.runner_agent.clear();
            out.push(Effect::Save);
            let behind = runner_behind(ws);
            back_to(ws, behind.as_deref());
        }
        Err(words) => {
            if words.key == "azworkspace-runners-looks-like-value" {
                ws.drafts.runner_agent.clear();
            }
            ws.notice = Some(words);
        }
    }
}

#[cfg(test)]
#[path = "ws_runners_test.rs"]
mod ws_runners_test;
