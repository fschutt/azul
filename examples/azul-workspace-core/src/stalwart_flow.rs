//! The whole set-up of a mail server as one run: the seven steps of the Stalwart install
//! ([`crate::stalwart_ssh::install`]), then the four steps of the mail to the drive, in this
//! order: `Deliver` (the program `azdrive`, two users, two units), `Names` (the DNS lines of the
//! domain), `Drive` (the link to the drive, the public drop key, the credential, and the start of
//! the two units) and `SyncRule` (the rules of the sync). The page shows [`StepId::FLOW`]: eleven
//! rows, each with the sentence of [`StepId::words`].
//!
//! Everything the four steps write is checked before the first script runs: a file that is not
//! valid is refused with its field, and nothing of the server has been changed yet. A step that is
//! done is not run again; every step is safe to run again.
//!
//! The values of the storage steps come from the app ([`StorageInputs`]): the program list from the
//! release, the link from the storage settings of the team (server, drive id, bucket), the public
//! drop key from the drive's own key object, and the upload credential from the storage server.
//! This module reads no storage and holds no storage secret.

use std::path::Path;

use crate::{
    admin_model::{Install, StepStatus},
    limits::Limits,
    server_files::{drive_script, rules_script, DriveCredentials, DriveLink, DropFile, Rules, ServerBinary},
    ssh::{SshTransport, Target},
    stalwart_plan::{triple_for, Mode, Spec, StepId, StepState},
    stalwart_ssh::{apply_deliver, apply_script_step, install, Event, HostCheck, Installed},
    words::Outcome,
};

/// The four steps after the Stalwart install, in the order they run.
pub const STORAGE_STEPS: [StepId; 4] = [StepId::Deliver, StepId::Names, StepId::Drive, StepId::SyncRule];

/// What the storage steps write on the server.
#[derive(Clone, Copy, Debug)]
pub struct StorageInputs<'a> {
    /// The pinned programs for every CPU ([`crate::server_files::ServerBinary`]).
    pub binaries: &'a [ServerBinary],
    /// The folder of the program list: a relative `local_path` is read from it.
    pub list_dir: &'a Path,
    /// `drive.json`: how the server reaches the drive (server, drive id, region, bucket).
    pub link: &'a DriveLink,
    /// `drop.json`: the public drop key of the drive.
    pub drop: &'a DropFile,
    /// The upload credential; `None` leaves the credential file as it is (a refresh writes it
    /// later with [`crate::server_files::credentials_script`]).
    pub credentials: Option<&'a DriveCredentials>,
    /// `rules.json`: what is read from Stalwart and what is done with it.
    pub rules: &'a Rules,
    /// Unix seconds now (the credential's expiry is judged against it).
    pub now: u64,
}

impl StorageInputs<'_> {
    /// Refuses what cannot be written, before any step runs.
    ///
    /// # Errors
    ///
    /// The words of the file that is not valid (`azworkspace-drive-link-bad`,
    /// `azworkspace-rules-bad`), or of a program list that has no entry for `triple`
    /// (`azworkspace-deliver-binaries`, `azworkspace-deliver-binary-bad`).
    pub fn check(&self, triple: &str, limits: &Limits) -> Outcome<()> {
        for binary in crate::server_files::chosen_binaries(self.binaries, triple)? {
            binary.check()?;
        }
        drive_script(self.link, self.drop, self.credentials, self.now, Mode::Apply, limits)?;
        rules_script(self.rules, Mode::Apply, limits)?;
        Ok(())
    }
}

/// What the set-up needs: the connection, the wanted state, what the storage steps write.
pub struct Flow<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: &'a Target,
    pub spec: &'a Spec,
    /// What [`crate::stalwart_ssh::check_host`] found.
    pub host: &'a HostCheck,
    pub storage: &'a StorageInputs<'a>,
    pub limits: &'a Limits,
}

/// How far the four steps of the mail to the drive got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageRun {
    /// Every step that was not done is done now.
    Done,
    /// The lines of the domain are not all there yet: `Names` and the steps after it were not run
    /// and stay as they were.
    WaitingForNames,
}

impl Flow<'_> {
    /// Runs the eleven steps. `names` is the app's own step: it writes the DNS lines of the domain
    /// through the way the user chose and reads them back from the zone's name servers; it says
    /// what it did. `on_event` is told before and after each step of all eleven, and `state`
    /// records them.
    ///
    /// # Errors
    ///
    /// A file of the storage steps is not valid (before anything runs); otherwise as [`install`],
    /// and the words of the failing storage step (its step is `Failed` in `state` and the later
    /// ones stay as they were).
    pub fn run(&self, state: &mut Install, names: &mut dyn FnMut() -> Outcome<StepState>, on_event: &mut dyn FnMut(StepId, &Event)) -> Outcome<Installed> {
        let Flow { ssh, target, spec, host, storage, limits } = *self;
        let triple = triple_for(&host.report.arch)?;
        storage.check(triple, limits)?;
        let installed = install(ssh, target, spec, host, state, limits, on_event)?;
        self.run_storage(state, &mut || names().map(Some), on_event)?;
        Ok(installed)
    }

    /// Runs the four steps of the mail to the drive that are not done, for a server whose mail is
    /// installed. `names` reads the zone: `Some(state)` when the lines of the domain are there (or
    /// were written), `None` when they are not all there yet. Then `Names` goes back to `Pending`,
    /// nothing after it runs, and the answer says so: the user adds the lines, and the steps are
    /// run again.
    ///
    /// # Errors
    ///
    /// A file of the storage steps is not valid (before anything runs), or the words of the failing
    /// step (its step is `Failed` in `state` and the later ones stay as they were).
    pub fn run_storage(&self, state: &mut Install, names: &mut dyn FnMut() -> Outcome<Option<StepState>>, on_event: &mut dyn FnMut(StepId, &Event)) -> Outcome<StorageRun> {
        let Flow { ssh, target, host, storage, limits, .. } = *self;
        let triple = triple_for(&host.report.arch)?;
        storage.check(triple, limits)?;
        for step in STORAGE_STEPS {
            if matches!(state.status(step), StepStatus::Done(_)) {
                continue;
            }
            state.set(step, StepStatus::Running);
            on_event(step, &Event::Started);
            let result = match step {
                StepId::Deliver => apply_deliver(ssh, target, storage.binaries, triple, storage.list_dir, limits).map(Some),
                StepId::Names => names(),
                StepId::Drive => drive_script(storage.link, storage.drop, storage.credentials, storage.now, Mode::Apply, limits).and_then(|script| apply_script_step(ssh, target, &script, limits)).map(Some),
                _ => rules_script(storage.rules, Mode::Apply, limits).and_then(|script| apply_script_step(ssh, target, &script, limits)).map(Some),
            };
            match result {
                Ok(Some(done)) => {
                    state.set(step, StepStatus::Done(done));
                    on_event(step, &Event::Done(done));
                }
                Ok(None) => {
                    state.set(step, StepStatus::Pending);
                    return Ok(StorageRun::WaitingForNames);
                }
                Err(words) => {
                    state.set(step, StepStatus::Failed(words.clone()));
                    on_event(step, &Event::Failed(words.clone()));
                    return Err(words);
                }
            }
        }
        Ok(StorageRun::Done)
    }
}
