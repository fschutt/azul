//! Publishing the settings of the runners: the button on the Runners tab, the work that signs the
//! settings and writes them into the folder of the drive, and what the workspace keeps of it.
//!
//! The model is the core crate's (`runner_publish`). The folder is the one of the inputs of the copy
//! to the drive (`DriveSetup::folder`). The signing key is made once and lives in the key store of
//! this computer; no file of the window holds it.

use std::{path::PathBuf, sync::Arc};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    admin_model::Workspace,
    runner_publish::{self, PublishState, Published},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_actions::{work, Act, Effect},
    ws_drive::{DriveAct, DriveSheet},
    ws_jobs::Next,
    ws_keystore::KeyringKeys,
};

/// A button of the card on the Runners tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PublishAct {
    /// Signs the settings and writes them into the folder.
    Run,
    /// Opens the inputs of the copy to the drive, where the folder is given.
    Folder,
}

/// A button of the card as an `Act`.
pub(crate) fn act(a: PublishAct) -> Act {
    Act::Publish(a)
}

impl Ws {
    /// The folder of the drive the settings are written to, when one is given.
    pub(crate) fn publish_folder(&self) -> Option<PathBuf> {
        let folder = self.workspace.drive.folder.trim();
        (!folder.is_empty()).then(|| PathBuf::from(folder))
    }
}

/// Where the published file stands against the workspace.
pub(crate) fn state(ws: &Ws) -> PublishState {
    runner_publish::state_of(&ws.workspace)
}

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, act: PublishAct, out: &mut Vec<Effect>) {
    match act {
        PublishAct::Folder => crate::ws_drive::reduce(ws, DriveAct::Sheet(DriveSheet::Form), out),
        PublishAct::Run => {
            if !ws.may_change_runners() {
                ws.notice = Some(Words::new("azworkspace-runners-not-allowed"));
                return;
            }
            let Some(folder) = ws.publish_folder() else {
                ws.notice = Some(Words::new("azworkspace-publish-needs-folder"));
                return;
            };
            ws.notice = None;
            let job = Job { workspace: Box::new(ws.workspace.clone()), folder, keyring: ws.services.keyring.clone() };
            work(ws, "azworkspace-busy-publish", crate::ws_jobs::WsJob::Publish(Box::new(job)), out);
        }
    }
}

// ---- the work ----

/// What one publish needs: the workspace as it stands, the folder and the key store.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) workspace: Box<Workspace>,
    pub(crate) folder: PathBuf,
    pub(crate) keyring: Arc<dyn KeyringStore>,
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// What was written, or why not.
    Published(Result<Published, Words>),
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    let keys = KeyringKeys::new(job.keyring);
    Answer::Published(runner_publish::publish_now(&job.workspace, &job.folder, &keys))
}

/// Puts an answer into the state: the mark of the publish goes into the workspace, so that the
/// card can say whether what is in the folder is what the workspace says now.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let Answer::Published(result) = answer;
    match result {
        Ok(published) => {
            ws.workspace.runners.published = Some(published.mark);
            ws.notice = Some(Words::new("azworkspace-publish-done").arg("rev", published.rev).arg("count", published.runners));
            Next { save: true, ..Next::default() }
        }
        Err(words) => {
            ws.notice = Some(words);
            Next::default()
        }
    }
}

/// What the state op shows of the publish.
pub(crate) fn add_state(state_json: &mut serde_json::Value, ws: &Ws) {
    let (word, rev) = match state(ws) {
        PublishState::Never => ("never", None),
        PublishState::Current(rev) => ("current", Some(rev)),
        PublishState::Changed(rev) => ("changed", Some(rev)),
    };
    state_json["publish"] = serde_json::json!({
        "folder": ws.workspace.drive.folder,
        "state": word,
        "rev": rev,
        "may": ws.may_change_runners(),
    });
}

#[cfg(test)]
#[path = "ws_publish_test.rs"]
mod ws_publish_test;
