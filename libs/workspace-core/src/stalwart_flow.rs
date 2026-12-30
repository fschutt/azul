//! The whole set-up of a mail server as one run: the seven steps of the Stalwart install
//! ([`crate::stalwart_ssh::install`]), then the four steps of the mail to the drive, in this
//! order: `Deliver` (the program `azdrive`, two users, two units), `Names` (the DNS lines of the
//! domain), `Drive` (the link to the drive, the public drop key, and the start of the two units
//! when the server has its upload key) and `SyncRule` (the rules of the sync). The page shows [`StepId::FLOW`]: eleven
//! rows, each with the sentence of [`StepId::words`].
//!
//! The program list is checked before the first script runs, so a list that is not valid changes nothing on the server. A step that is
//! done is not run again; every step is safe to run again.
//!
//! `Deliver` is a script. The other three are the ones of the app ([`AppSteps`]): `Names` looks at the zone, and `Drive` and `SyncRule` are
//! orders to the server ([`crate::server_orders::drive`]), which the app signs. The upload key goes its own way: this module holds no secret.

use std::path::Path;

use crate::{
    admin_model::{Install, StepStatus},
    limits::Limits,
    server_files::ServerBinary,
    ssh::{SshTransport, Target},
    stalwart_plan::{triple_for, Spec, StepId, StepState},
    stalwart_ssh::{apply_deliver, install, Event, HostCheck, Installed},
    words::Outcome,
};

/// The four steps after the Stalwart install, in the order they run.
pub const STORAGE_STEPS: [StepId; 4] = [StepId::Deliver, StepId::Names, StepId::Drive, StepId::SyncRule];

/// The program that the step `Deliver` puts on the server.
#[derive(Clone, Copy, Debug)]
pub struct StorageInputs<'a> {
    /// The pinned programs for every CPU ([`crate::server_files::ServerBinary`]).
    pub binaries: &'a [ServerBinary],
    /// The folder of the program list: a relative `local_path` is read from it.
    pub list_dir: &'a Path,
}

impl StorageInputs<'_> {
    /// Refuses a list that cannot be used, before any step runs.
    ///
    /// # Errors
    ///
    /// The list has no entry for `triple`, or one that is not valid (`azworkspace-deliver-binaries`, `azworkspace-deliver-binary-bad`).
    pub fn check(&self, triple: &str) -> Outcome<()> {
        for binary in crate::server_files::chosen_binaries(self.binaries, triple)? {
            binary.check()?;
        }
        Ok(())
    }
}

/// The steps that the app does itself.
pub trait AppSteps {
    /// The lines of the domain. `None` when they are not all in the zone yet.
    ///
    /// # Errors
    ///
    /// The zone could not be read, or not be written.
    fn names(&mut self) -> Outcome<Option<StepState>>;

    /// Tells the server where the drive is.
    ///
    /// # Errors
    ///
    /// The server did not take the order.
    fn drive(&mut self) -> Outcome<StepState>;

    /// Tells the server which mailboxes are copied.
    ///
    /// # Errors
    ///
    /// The server did not take the order.
    fn rules(&mut self) -> Outcome<StepState>;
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
    /// Runs the eleven steps. `on_event` is told before and after each of them, and `state` records them.
    ///
    /// # Errors
    ///
    /// The program list is not valid (before anything runs); otherwise as [`install`], and the words of the failing storage step (its step is
    /// `Failed` in `state` and the later ones stay as they were).
    pub fn run(&self, state: &mut Install, app: &mut dyn AppSteps, on_event: &mut dyn FnMut(StepId, &Event)) -> Outcome<(Installed, StorageRun)> {
        let Flow { ssh, target, spec, host, storage, limits } = *self;
        storage.check(triple_for(&host.report.arch)?)?;
        let installed = install(ssh, target, spec, host, state, limits, on_event)?;
        let run = self.run_storage(state, app, on_event)?;
        Ok((installed, run))
    }

    /// Runs the four steps of the mail to the drive that are not done, for a server whose mail is
    /// installed. When the lines of the domain are not all there yet, `Names` goes back to `Pending`,
    /// nothing after it runs, and the answer says so: the user adds the lines, and the steps are
    /// run again.
    ///
    /// # Errors
    ///
    /// The program list is not valid (before anything runs), or the words of the failing
    /// step (its step is `Failed` in `state` and the later ones stay as they were).
    pub fn run_storage(&self, state: &mut Install, app: &mut dyn AppSteps, on_event: &mut dyn FnMut(StepId, &Event)) -> Outcome<StorageRun> {
        let Flow { ssh, target, host, storage, limits, .. } = *self;
        let triple = triple_for(&host.report.arch)?;
        storage.check(triple)?;
        for step in STORAGE_STEPS {
            if matches!(state.status(step), StepStatus::Done(_)) {
                continue;
            }
            state.set(step, StepStatus::Running);
            on_event(step, &Event::Started);
            let result = match step {
                StepId::Deliver => apply_deliver(ssh, target, storage.binaries, triple, storage.list_dir, limits).map(Some),
                StepId::Names => app.names(),
                StepId::Drive => app.drive().map(Some),
                _ => app.rules().map(Some),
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
