//! The runners: what the screen holds of them while it runs, and what its buttons do.
//!
//! What a runner may do is azci's (`runner_rules` of the core crate): the mesh asks for it and saves it (`ws_mesh`). This file holds the
//! change that is not saved yet, and what is open. The names of the secrets are the model's (`runners`); a refusal of the model is words,
//! they go to the notice and the sheet shows them. The person who acts and the clock come from [`Facts`] (`screen`); what lies outside
//! the screen is a [`Cmd`].
//!
//! No secret value is ever here: a secret is a name. A name that looks like a value is refused by the model, and its draft is
//! cleared at once, so that the text does not stay in memory.

use std::fmt;

use azworkspace_core::{
    admin_model::{ServerRole, Workspace},
    runner_rules::{RunnerList, Rules},
    runners::RunnersCtx,
    words::Words,
};

use crate::{
    screen::{self, done, Facts},
    ws_mesh::{Draft, MeshAct},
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
}

/// What the buttons of the Runners section do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RunnersAct {
    OpenRunner(String),
    /// Opens a sheet with its form empty (or with what the sheet is about).
    Sheet(RunnerSheet),
    /// The form that adds a server, for a runner.
    AddRunner,
    /// "Advanced" of the runner that is open: shown or closed.
    Advanced,
    /// A switch of a runner was changed: what it would be allowed, not saved yet.
    Draft(Box<Draft>),
    /// "Save": the change goes to azci.
    SaveRules,
    SaveSecret,
    RemoveSecret(String),
}

/// The pages of the section: the runners, the names of the secrets, the agents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunnersPage {
    Runners,
    Secrets,
    Agents,
}

/// The texts of the Runners section that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunnerField {
    /// The name of a secret being put into the list (never the secret itself).
    Secret,
}

/// What the forms of the Runners section hold. A text here may be a pasted value by mistake, so it prints as `***`.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct RunnersDrafts {
    /// The name of a secret. A text that looks like a secret is refused and cleared.
    pub(crate) secret: String,
}

impl RunnersDrafts {
    /// The text of `field`.
    pub(crate) fn get(&self, field: RunnerField) -> &str {
        match field {
            RunnerField::Secret => &self.secret,
        }
    }

    /// Keeps `text` as the text of `field`.
    pub(crate) fn set(&mut self, field: RunnerField, text: &str) {
        match field {
            RunnerField::Secret => self.secret = text.to_string(),
        }
    }
}

impl fmt::Debug for RunnersDrafts {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = |text: &str| if text.is_empty() { "" } else { "***" };
        out.debug_struct("RunnersDrafts").field("secret", &shown(&self.secret)).finish()
    }
}

/// What the Runners section has open and what its sheets hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunnersUi {
    /// The machine of the network whose card is open, by its id.
    pub(crate) runner: Option<String>,
    /// "Advanced" of that card is open.
    pub(crate) advanced: bool,
    /// The change of a runner that is not saved.
    pub(crate) draft: Option<Box<Draft>>,
    pub(crate) drafts: RunnersDrafts,
}

/// What only this screen asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Out {
    /// The form that adds a server opens, for a server with this role.
    AddServer(ServerRole),
    /// The mesh does this.
    Mesh(MeshAct),
}

/// What the Runners section asks of its host.
pub(crate) type Cmd = screen::Cmd<RunnerSheet, Out>;

/// What the card of this runner shows: the change that is not saved, else what azci holds.
pub(crate) fn shown_rules<'a>(st: &'a RunnersUi, id: &str, saved: &'a Rules) -> &'a Rules {
    st.draft.as_ref().filter(|draft| draft.id == id).map_or(saved, |draft| &draft.rules)
}

/// The change that is not saved, after azci said what it holds now; `saved`: the change of this window that was signed just now. A change
/// that is what azci holds is none any more. Gives the name of the machine whose settings somebody else changed meanwhile: the change
/// goes, and the page shows what holds.
#[must_use]
pub(crate) fn settle(st: &mut RunnersUi, held: &RunnerList, saved: Option<&Draft>) -> Option<String> {
    let mut draft = st.draft.take()?;
    let runner = match held.get(&draft.id) {
        Some(runner) if runner.rules != held.without_gone(&draft.rules) => runner,
        Some(_) | None => return None,
    };
    // a switch that was pressed meanwhile goes on from what was signed
    if let Some(saved) = saved.filter(|saved| saved.id == draft.id) {
        draft.was = held.without_gone(&saved.rules);
    }
    if draft.was != runner.rules {
        return Some(runner.name.clone());
    }
    st.draft = Some(draft);
    None
}

/// The name of a secret, or what stands for one that is gone.
pub(crate) fn secret_name(model: &Workspace, id: &str) -> String {
    model.runners.secret(id).map_or_else(|| id.to_string(), |s| s.name.clone())
}

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &RunnerSheet) -> &'static str {
    match sheet {
        RunnerSheet::Runner { .. } => "runner",
        RunnerSheet::Secret { rename: None } => "secret-new",
        RunnerSheet::Secret { rename: Some(_) } => "secret-rename",
        RunnerSheet::RemoveSecret { .. } => "secret-remove",
    }
}

/// Opens a sheet with its form empty (or with what the sheet is about).
fn open_sheet(st: &mut RunnersUi, model: &Workspace, sheet: RunnerSheet, cmds: &mut Vec<Cmd>) {
    st.drafts.secret.clear();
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
    let c = RunnersCtx { actor: f.actor, limits: f.limits };
    match msg {
        RunnersAct::OpenRunner(id) => {
            if st.runner.as_ref() != Some(&id) {
                st.advanced = false;
                st.draft = None;
            }
            st.runner = Some(id.clone());
            cmds.push(Cmd::Notice(None));
            if f.phone {
                cmds.push(Cmd::Open(RunnerSheet::Runner { id }));
            }
        }
        RunnersAct::Sheet(sheet) => open_sheet(st, model, sheet, &mut cmds),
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
        RunnersAct::Advanced => st.advanced = !st.advanced,
        RunnersAct::Draft(mut draft) => {
            if f.may_manage_servers(model) {
                // the second switch goes on from where the first one began
                if let Some(first) = st.draft.take().filter(|first| first.id == draft.id) {
                    draft.was = first.was;
                }
                st.draft = Some(draft);
            } else {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-runners-not-allowed"))));
            }
        }
        // the change stays until the mesh says that it is saved: a refusal loses nothing
        RunnersAct::SaveRules => {
            if let Some(draft) = st.draft.clone() {
                cmds.push(Cmd::Out(Out::Mesh(MeshAct::SaveRules(draft))));
            }
        }
        RunnersAct::SaveSecret => save_secret(st, model, f, sheet, &mut cmds),
        RunnersAct::RemoveSecret(id) => {
            let result = model.remove_secret(&c, &id);
            if done(result, |()| Vec::new(), &mut cmds) {
                cmds.push(Cmd::Close);
            }
        }
    }
    cmds
}

/// "Add the name" or "Rename" of the secret sheet.
fn save_secret(st: &mut RunnersUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&RunnerSheet>, cmds: &mut Vec<Cmd>) {
    let Some(RunnerSheet::Secret { rename }) = sheet else { return };
    let typed = st.drafts.secret.clone();
    let c = RunnersCtx { actor: f.actor, limits: f.limits };
    let result = match rename {
        Some(id) => model.rename_secret(&c, id, &typed),
        None => model.add_secret(&c, &typed).map(|_| ()),
    };
    match result {
        Ok(()) => {
            st.drafts.secret.clear();
            cmds.extend([Cmd::Notice(None), Cmd::Save, Cmd::Close]);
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

#[cfg(test)]
#[path = "ws_runners_test.rs"]
mod ws_runners_test;
