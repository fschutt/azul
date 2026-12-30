//! The groups as a signed file in the shared folder: the card on the Groups tab, the sheet
//! that shows what a file holds before it replaces the groups, and the work that signs, writes and
//! reads.
//!
//! The model is the core crate's (`groups_settings`). The folder is the one of the
//! workspace (`Ws::publish_folder`), and the signing key is the workspace's own, in the key store of
//! this computer. Reading changes nothing: the file is shown first, with the key that signed it, and
//! the groups are replaced only when the person presses the button of the sheet.

use std::{path::PathBuf, sync::Arc};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    admin_model::Workspace,
    groups::{GroupAction, GroupCtx},
    groups_settings::{publish_groups_now, read_groups_file_now, sign_again_now, GroupsFile, PublishedGroups, SignedAgain},
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_groups::GroupSheet,
    ws_jobs::{Next, WsJob},
    ws_keystore::KeyringKeys,
    ws_sign_out::Kind,
};

/// A button of the card and of the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileAct {
    /// Signs the groups and writes them into the folder.
    Write,
    /// Reads the file of the folder and shows what it holds.
    Read,
    /// Replaces the groups here by the ones of the file that was read.
    Import,
    /// Leaves the sheet, and forgets the file that was read.
    Cancel,
    /// Asks for another folder.
    Folder,
    /// Keeps the folder that was typed.
    Keep,
    /// Closes the question for another folder: the one from before stays.
    OldFolder,
}

/// A button as an `Act`.
pub(crate) fn act(a: FileAct) -> Act {
    Act::GroupsFile(a)
}

/// Whether the actor may write the file and read it: an admin or owner of the workspace, as for
/// the import itself.
pub(crate) fn may(ws: &Ws) -> bool {
    ws.allowed(None).contains(&GroupAction::SetMemberRole)
}

/// Whether the file that was read is newer than the groups here, so that the import goes.
pub(crate) fn is_newer(ws: &Ws, file: &GroupsFile) -> bool {
    file.doc.groups.rev > ws.workspace.groups.rev
}

impl Ws {
    /// The folder the groups file is written to, when one is given.
    pub(crate) fn publish_folder(&self) -> Option<PathBuf> {
        let folder = self.workspace.folder.trim();
        (!folder.is_empty()).then(|| PathBuf::from(folder))
    }
}

/// The work after a new signing key: the file in the folder gets its signature. `None`: there is no folder, or somebody else publishes the groups.
pub(crate) fn again(ws: &Ws) -> Option<WsJob> {
    let folder = ws.publish_folder().filter(|_| may(ws))?;
    let task = Task::SignAgain(Box::new(ws.workspace.clone()));
    Some(WsJob::GroupsFile(Box::new(Job { task, folder, keyring: ws.services.keyring.clone() })))
}

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, act: FileAct, out: &mut Vec<Effect>) {
    match act {
        FileAct::Folder => {
            ws.drafts.shared_folder.clone_from(&ws.workspace.folder);
            ws.groups_ui.folder_open = true;
        }
        FileAct::OldFolder => {
            ws.drafts.shared_folder.clear();
            ws.groups_ui.folder_open = false;
            ws.notice = None;
        }
        FileAct::Keep => {
            if !may(ws) {
                ws.notice = Some(Words::new("azworkspace-groups-not-allowed"));
                return;
            }
            match crate::ws_folder::checked(ws, &ws.drafts.shared_folder) {
                Ok(folder) => {
                    ws.workspace.folder = folder;
                    ws.groups_ui.folder_open = false;
                    ws.notice = None;
                    out.push(Effect::Save);
                }
                Err(why) => ws.notice = Some(why),
            }
        }
        FileAct::Cancel => {
            ws.groups_ui.file = None;
            ws.sheet = Sheet::None;
            ws.notice = None;
        }
        FileAct::Write | FileAct::Read => {
            if !may(ws) {
                ws.notice = Some(Words::new("azworkspace-groups-not-allowed"));
                return;
            }
            let Some(folder) = ws.publish_folder() else {
                ws.notice = Some(Words::new("azworkspace-publish-needs-folder"));
                return;
            };
            ws.notice = None;
            let (task, words) = if act == FileAct::Write {
                (Task::Write(Box::new(ws.workspace.clone())), "azworkspace-busy-groups-write")
            } else {
                (Task::Read, "azworkspace-busy-groups-read")
            };
            let job = Job { task, folder, keyring: ws.services.keyring.clone() };
            work(ws, words, WsJob::GroupsFile(Box::new(job)), out);
        }
        FileAct::Import => crate::ws_access::guarded(ws, crate::ws_actions::Act::GroupsFile(FileAct::Import), import, out),
    }
}

/// Puts the groups of the file that was read in place of the ones here.
fn import(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some(file) = ws.groups_ui.file.clone() else { return };
    let actor = ws.actor();
    let c = GroupCtx { actor: &actor, today: ws.today(), limits: &ws.limits };
    match ws.workspace.import_groups(&c, &file) {
        Ok(done) => {
            ws.notice = Some(if done.notes.is_empty() {
                Words::new("azworkspace-groups-file-imported").arg("groups", done.groups).arg("members", done.memberships)
            } else {
                Words::new("azworkspace-groups-file-imported-repaired").arg("groups", done.groups).arg("members", done.memberships).arg("repairs", done.notes.len())
            });
            ws.groups_ui.file = None;
            if ws.groups_ui.group.as_deref().is_some_and(|id| ws.workspace.groups.get(id).is_none()) {
                ws.groups_ui.group = None;
            }
            let known: Vec<String> = ws.workspace.groups.groups.iter().map(|g| g.id.clone()).collect();
            ws.groups_ui.folded.retain(|id| known.contains(id));
            ws.sheet = Sheet::None;
            out.push(Effect::Save);
        }
        Err(words) => ws.notice = Some(words),
    }
}

// ---- the work ----

/// What one piece of work does.
#[derive(Clone)]
pub(crate) enum Task {
    /// Signs this workspace's groups and writes them.
    Write(Box<Workspace>),
    /// Signs the file again that this computer signed with a key of before.
    SignAgain(Box<Workspace>),
    /// Reads and checks the file.
    Read,
}

/// What one piece of work needs: the task, the folder and the key store.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) task: Task,
    pub(crate) folder: PathBuf,
    pub(crate) keyring: Arc<dyn KeyringStore>,
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.task {
            Task::Read => Kind::Looks,
            Task::Write(_) | Task::SignAgain(_) => Kind::Changes,
        }
    }
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// What was written, or why not.
    Written(Result<PublishedGroups, Words>),
    SignedAgain(Result<SignedAgain, Words>),
    /// What the file holds and who signed it, or why it cannot be read.
    Read(Result<GroupsFile, Words>),
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    let keys = KeyringKeys::new(job.keyring);
    match job.task {
        Task::Write(workspace) => Answer::Written(publish_groups_now(&workspace, &job.folder, &keys)),
        Task::SignAgain(workspace) => Answer::SignedAgain(sign_again_now(&workspace, &job.folder, &keys)),
        Task::Read => Answer::Read(read_groups_file_now(&job.folder, &keys)),
    }
}

/// Puts an answer into the state: a file that was read opens its sheet, and nothing is imported yet.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match answer {
        Answer::Written(Ok(done)) => {
            ws.notice = Some(Words::new("azworkspace-groups-file-written").arg("groups", done.groups).arg("members", done.memberships).arg("rev", done.rev));
        }
        Answer::Read(Ok(file)) => {
            ws.groups_ui.file = Some(file);
            ws.notice = None;
            ws.sheet = Sheet::Groups(GroupSheet::Import);
        }
        // the person asked for a new key, and the page of the groups shows whose signature the file has
        Answer::SignedAgain(Ok(SignedAgain::Yes(_) | SignedAgain::Not)) => {}
        Answer::Written(Err(words)) | Answer::SignedAgain(Err(words)) | Answer::Read(Err(words)) => ws.notice = Some(words),
    }
    Next::default()
}

#[cfg(test)]
#[path = "ws_groups_file_test.rs"]
mod ws_groups_file_test;
