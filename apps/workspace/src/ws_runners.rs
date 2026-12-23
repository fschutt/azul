//! The runners: what the screen holds of them while it runs, and what its buttons do.
//!
//! The model is the core crate's (`runners`, `runner_settings`): this file only decides who acts, what is open and what a form
//! holds, and it calls the model's commands. A refusal of the model is words; they go to the notice and the sheet shows them.
//! A command that worked asks for a save. The person who acts and the clock come from [`Facts`] (`screen`); what lies outside
//! the screen is a [`Cmd`].
//!
//! No secret value is ever here: a secret is a name. A name that looks like a value is refused by the model, and its draft is
//! cleared at once, so that the text does not stay in memory.

use std::fmt;

use azworkspace_core::{
    admin_model::{ServerRole, Workspace},
    runners::{Duty, RunnersCtx},
    words::Words,
};

use crate::screen::{self, done, Facts};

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

/// The pages of the section: the runners, the names of the secrets, the agents, the compute choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunnersPage {
    Runners,
    Secrets,
    Agents,
    Compute,
}

/// The texts of the Runners section that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunnerField {
    /// The name of a secret being put into the list (never the secret itself).
    Secret,
    /// The name of an agent being put into the list.
    Agent,
}

/// What the forms of the Runners section hold. A text here may be a pasted value by mistake, so it prints as `***`.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct RunnersDrafts {
    /// The name of a secret. A text that looks like a secret is refused and cleared.
    pub(crate) secret: String,
    pub(crate) agent: String,
}

impl RunnersDrafts {
    /// The text of `field`.
    pub(crate) fn get(&self, field: RunnerField) -> &str {
        match field {
            RunnerField::Secret => &self.secret,
            RunnerField::Agent => &self.agent,
        }
    }

    /// Keeps `text` as the text of `field`.
    pub(crate) fn set(&mut self, field: RunnerField, text: &str) {
        match field {
            RunnerField::Secret => self.secret = text.to_string(),
            RunnerField::Agent => self.agent = text.to_string(),
        }
    }
}

impl fmt::Debug for RunnersDrafts {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = |text: &str| if text.is_empty() { "" } else { "***" };
        out.debug_struct("RunnersDrafts").field("secret", &shown(&self.secret)).field("agent", &shown(&self.agent)).finish()
    }
}

/// What the Runners section has open and what its sheets hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunnersUi {
    /// The runner the Runners tab shows.
    pub(crate) runner: Option<String>,
    /// Whether the person said they understand what the compute choice means.
    pub(crate) understood: bool,
    pub(crate) drafts: RunnersDrafts,
}

/// What only this screen asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Out {
    /// The form that adds a server opens, for a server with this role.
    AddServer(ServerRole),
}

/// What the Runners section asks of its host.
pub(crate) type Cmd = screen::Cmd<RunnerSheet, Out>;

/// The runner the page shows: the one chosen if it is still a runner, else the first.
pub(crate) fn open_runner(st: &RunnersUi, model: &Workspace) -> Option<String> {
    let runners = model.runner_servers();
    st.runner.clone().filter(|id| runners.iter().any(|s| s.id == *id)).or_else(|| runners.first().map(|s| s.id.clone()))
}

/// The runner a sheet was opened from: only a phone's sheet of a runner leads on to other sheets,
/// and the sheet that is done goes back to it.
pub(crate) fn runner_behind(st: &RunnersUi, model: &Workspace, f: &Facts<'_>) -> Option<String> {
    if f.phone && f.shown { open_runner(st, model) } else { None }
}

/// The name of a runner, or what stands for one that is gone.
pub(crate) fn runner_name(model: &Workspace, id: &str) -> String {
    model.server(id).map_or_else(|| id.to_string(), |s| s.name.clone())
}

/// The name of a secret, or what stands for one that is gone.
pub(crate) fn secret_name(model: &Workspace, id: &str) -> String {
    model.runners.secret(id).map_or_else(|| id.to_string(), |s| s.name.clone())
}

/// The name of an agent, or what stands for one that is gone.
pub(crate) fn agent_name(model: &Workspace, id: &str) -> String {
    model.runners.agent(id).map_or_else(|| id.to_string(), |a| a.name.clone())
}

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

/// Where the screen goes after a sheet is done: a phone back to the runner, a desktop to the page.
fn back_to(f: &Facts<'_>, runner: Option<&str>, cmds: &mut Vec<Cmd>) {
    match (f.phone, runner) {
        (true, Some(runner)) => cmds.push(Cmd::Open(RunnerSheet::Runner { id: runner.to_string() })),
        _ => cmds.push(Cmd::Close),
    }
}

/// Opens a sheet with its form empty (or with what the sheet is about).
fn open_sheet(st: &mut RunnersUi, model: &Workspace, sheet: RunnerSheet, cmds: &mut Vec<Cmd>) {
    st.drafts.secret.clear();
    st.drafts.agent.clear();
    st.understood = false;
    cmds.push(Cmd::Unfocus);
    if let RunnerSheet::Secret { rename: Some(id) } = &sheet {
        st.drafts.secret = model.runners.secret(id).map(|s| s.name.clone()).unwrap_or_default();
    }
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Open(sheet));
}

/// What the buttons of the Runners section do. `sheet` is the sheet of the section that lies open, if one does.
pub(crate) fn update(st: &mut RunnersUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&RunnerSheet>, msg: RunnersAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    let c = RunnersCtx { actor: f.actor, today: f.today, limits: f.limits };
    match msg {
        RunnersAct::OpenRunner(id) => {
            st.runner = Some(id.clone());
            if f.phone {
                cmds.push(Cmd::Open(RunnerSheet::Runner { id }));
            }
        }
        RunnersAct::Sheet(sheet) => open_sheet(st, model, sheet, &mut cmds),
        RunnersAct::Back(runner) => back_to(f, runner.as_deref(), &mut cmds),
        RunnersAct::AddRunner => {
            if !f.may_manage_servers(model) {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-runners-not-allowed"))));
                return cmds;
            }
            if let Err(words) = model.can_add_runner(f.limits) {
                cmds.push(Cmd::Notice(Some(words)));
                return cmds;
            }
            cmds.push(Cmd::Out(Out::AddServer(ServerRole::Runner)));
        }
        RunnersAct::Duty { runner, duty, on } => {
            let result = model.set_duty(&c, &runner, duty, on);
            done(result, |()| Vec::new(), &mut cmds);
        }
        RunnersAct::Offload { runner, on } => {
            let result = model.set_team_offload(&c, &runner, on);
            done(result, |()| Vec::new(), &mut cmds);
        }
        RunnersAct::Secret { runner, secret, on } => {
            let result = model.set_secret_access(&c, &runner, &secret, on);
            done(result, |()| Vec::new(), &mut cmds);
        }
        RunnersAct::Agent { runner, agent, on } => {
            let result = model.set_agent_access(&c, &runner, &agent, on);
            done(result, |()| Vec::new(), &mut cmds);
        }
        RunnersAct::SaveSecret => save_secret(st, model, f, sheet, &mut cmds),
        RunnersAct::RemoveSecret(id) => {
            let result = model.remove_secret(&c, &id);
            if done(result, |notes| notes, &mut cmds) {
                cmds.push(Cmd::Close);
            }
        }
        RunnersAct::SaveAgent => save_agent(st, model, f, sheet, &mut cmds),
        RunnersAct::ConfirmAgent(id) => {
            let result = model.confirm_agent(&c, &id);
            done(result, |()| Vec::new(), &mut cmds);
        }
        RunnersAct::RemoveAgent(id) => {
            let result = model.remove_agent(&c, &id);
            if done(result, |()| Vec::new(), &mut cmds) {
                cmds.push(Cmd::Close);
            }
        }
        RunnersAct::Understood(yes) => st.understood = yes,
        RunnersAct::ComputeOn(runner) => {
            let result = model.set_compute(&c, &runner, true, st.understood);
            if done(result, |()| Vec::new(), &mut cmds) {
                st.understood = false;
                cmds.push(Cmd::Close);
            }
        }
        RunnersAct::ComputeOff(runner) => {
            let result = model.set_compute(&c, &runner, false, false);
            done(result, |()| Vec::new(), &mut cmds);
        }
        RunnersAct::ComputeIdle { runner, idle_only } => {
            let result = model.set_compute_idle_only(&c, &runner, idle_only);
            done(result, |()| Vec::new(), &mut cmds);
        }
    }
    cmds
}

/// "Add the name" or "Rename" of the secret sheet.
fn save_secret(st: &mut RunnersUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&RunnerSheet>, cmds: &mut Vec<Cmd>) {
    let Some(RunnerSheet::Secret { rename }) = sheet else { return };
    let typed = st.drafts.secret.clone();
    let c = RunnersCtx { actor: f.actor, today: f.today, limits: f.limits };
    let result = match rename {
        Some(id) => model.rename_secret(&c, id, &typed),
        None => model.add_secret(&c, &typed).map(|added| added.notes),
    };
    match result {
        Ok(notes) => {
            cmds.push(Cmd::Notice(notes.into_iter().next()));
            st.drafts.secret.clear();
            cmds.push(Cmd::Save);
            let behind = runner_behind(st, model, f);
            back_to(f, behind.as_deref(), cmds);
        }
        Err(words) => {
            // a text that looks like a secret is not kept: it is cleared with the refusal
            if words.key == "azworkspace-runners-looks-like-value" {
                st.drafts.secret.clear();
            }
            cmds.push(Cmd::Notice(Some(words)));
        }
    }
}

/// "Add the agent" of the agent sheet.
fn save_agent(st: &mut RunnersUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&RunnerSheet>, cmds: &mut Vec<Cmd>) {
    if !matches!(sheet, Some(RunnerSheet::Agent)) {
        return;
    }
    let typed = st.drafts.agent.clone();
    let c = RunnersCtx { actor: f.actor, today: f.today, limits: f.limits };
    match model.add_agent(&c, &typed) {
        Ok(added) => {
            cmds.push(Cmd::Notice(added.notes.into_iter().next()));
            st.drafts.agent.clear();
            cmds.push(Cmd::Save);
            let behind = runner_behind(st, model, f);
            back_to(f, behind.as_deref(), cmds);
        }
        Err(words) => {
            if words.key == "azworkspace-runners-looks-like-value" {
                st.drafts.agent.clear();
            }
            cmds.push(Cmd::Notice(Some(words)));
        }
    }
}

#[cfg(test)]
#[path = "ws_runners_test.rs"]
mod ws_runners_test;
