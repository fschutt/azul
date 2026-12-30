//! The four steps that bring the mail of a server into the drive, after the mail server is set up ([`crate::mail_setup`]). The page shows all of
//! [`StepId::FLOW`]: eleven rows, each with the sentence of [`StepId::words`].
//!
//! ```text
//! Deliver     the program `azdrive`, its accounts and both services are on the server
//! Names       the DNS lines of the domain are in its zone. Until then the rest waits
//! Drive       the server knows where the drive is, and the public key that the mail is sealed to
//! SyncRule    which mailboxes are copied
//! ```
//!
//! The app does each step itself ([`AppSteps`]): `Names` is a look at the zone, the others are orders to the server ([`crate::server_orders::drive`]). A
//! step that is done is not run again, and every step can be. The key of the storage goes its own way: this module holds no secret.

use crate::{
    admin_model::{Install, StepStatus},
    stalwart_plan::{StepId, StepState},
    stalwart_ssh::Event,
    words::Outcome,
};

/// The four steps, in the order they run.
pub static STORAGE_STEPS: [StepId; 4] = [StepId::Deliver, StepId::Names, StepId::Drive, StepId::SyncRule];

/// The steps that the app does.
pub trait AppSteps {
    /// Puts the program on the server.
    ///
    /// # Errors
    ///
    /// The program could not be fetched, or the server did not take the order.
    fn deliver(&mut self) -> Outcome<StepState>;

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

/// How far the four steps got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageRun {
    /// Every step that was not done is done now.
    Done,
    /// The lines of the domain are not all there yet: `Names` and the steps after it were not run
    /// and stay as they were.
    WaitingForNames,
}

/// Runs the steps that are not done. `on_event` is told before and after each of them, and `state` records them.
///
/// When the lines of the domain are not all there yet, `Names` goes back to `Pending`, nothing after it runs, and the answer says so: the person adds the
/// lines, and the steps are run again.
///
/// # Errors
///
/// The words of the step that failed. It is `Failed` in `state`, and the later ones stay as they were.
pub fn run_storage(state: &mut Install, app: &mut dyn AppSteps, on_event: &mut dyn FnMut(StepId, &Event)) -> Outcome<StorageRun> {
    let steps: [(StepId, fn(&mut dyn AppSteps) -> Outcome<Option<StepState>>); 4] = [
        (StepId::Deliver, |app| app.deliver().map(Some)),
        (StepId::Names, |app| app.names()),
        (StepId::Drive, |app| app.drive().map(Some)),
        (StepId::SyncRule, |app| app.rules().map(Some)),
    ];
    for (step, run) in steps {
        if matches!(state.status(step), StepStatus::Done(_)) {
            continue;
        }
        state.set(step, StepStatus::Running);
        on_event(step, &Event::Started);
        match run(app) {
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
