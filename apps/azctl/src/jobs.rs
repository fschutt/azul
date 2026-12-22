//! The job book: what a command is for ([`Effect`]), what two commands may not do at once
//! ([`FlightKey`], [`JobBook::admit`]), what stopping or quitting costs ([`JobBook::stop`],
//! [`JobBook::quit_gate`]), how long a stopped job is waited for ([`grace_of`]) and how a job that
//! was asked to stop ended ([`Ending::of`]) - plain Rust, no azul types, tested without a window
//! (ARCH28 RF31; REVIEW28 A1-1 to A1-4, A1-19, X-AR4-31).
//!
//! Before the book five places decided a job's life, each by itself: `start_work` (admission),
//! `cancel_job` and Escape (stopping), the window's close (no guard), `finish_job` (the ending:
//! it returned on a cancel before it read the exit code) and the runner's give-up after five
//! seconds. A job is read (it changes nothing; stopping it drops it) or a change (it may be
//! halfway through when it is stopped, so stopping asks, it is waited for, and quitting under it
//! asks). The rules are here, once.

use std::{collections::BTreeMap, time::Duration};

use crate::{
    forms::Field,
    golive::GField,
    runner::{JobDone, CANCEL_GRACE},
    Purpose,
};

// ==== what a job does ====

/// What a job does to the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// It changes nothing: a fetch, a plan (`--dry-run`), a stream. Stopping it drops it.
    Read,
    /// A confirmed run or a form's save. What it did before it was stopped stays done.
    Change,
}

impl Purpose {
    /// What a job of this purpose does. Every purpose is named here, none by a wildcard: a new
    /// one does not compile until it says whether it changes anything.
    #[must_use]
    pub fn effect(&self) -> Effect {
        match self {
            Purpose::Fetch { .. } | Purpose::Plan(_) | Purpose::Follow => Effect::Read,
            Purpose::Run(_) | Purpose::Submit { .. } => Effect::Change,
        }
    }

    /// A confirmed run or a form's save: what stopping it halfway, forgetting it or quitting under
    /// it can leave in part. A read, a plan and a stream lose nothing.
    #[must_use]
    pub fn changes(&self) -> bool {
        self.effect() == Effect::Change
    }
}

// ==== the same thing ====

/// What two jobs may not both be doing: a group and the thing in it (an environment, a node).
/// Two changes with one key do not run together; a plan of it waits for a change of it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FlightKey(pub &'static str, pub String);

/// The words a command starts with, up to its first flag: its path and the thing it names
/// (`node provision srv1`, `disk evacuate n1 d1`, `block order`).
fn lead(args: &[String]) -> Vec<&str> {
    args.iter()
        .map(String::as_str)
        .take_while(|w| !w.starts_with('-'))
        .collect()
}

/// The flight of a command line (`args` without `--json` and `--env`) on `env`: the same command
/// on the same environment with the same target is the same thing, except
/// - every write to the secrets store is one thing per environment (the store is one repository:
///   one run reads a file, changes it and writes it back, and a second at once loses an update);
/// - every step on the map draft and its publishing is one thing per environment;
/// - a go-live or setup call is one thing per call and environment, whatever it was given.
#[must_use]
pub fn flight_of_words(args: &[String], env: Option<&str>) -> FlightKey {
    let env = env.unwrap_or("-");
    let lead = lead(args);
    let first = lead.first().copied();
    let second = lead.get(1).copied();
    match (first, second) {
        (
            Some("golive" | "setup"),
            Some("secret-set" | "secrets-set" | "secrets-init" | "cash-key" | "provider-add"),
        )
        | (Some("secrets"), Some("init")) => FlightKey("secrets", env.to_string()),
        (Some("map"), Some("apply" | "edit"))
        | (Some("server"), Some("add" | "drain" | "remove" | "confirm"))
        | (Some("disk"), Some("replace" | "weight" | "state")) => FlightKey("map", env.to_string()),
        (Some("golive"), Some(what)) => FlightKey("golive", format!("{env}/{what}")),
        (Some("setup"), Some(what)) => FlightKey("setup", format!("{env}/{what}")),
        _ => FlightKey("command", format!("{env}/{}", lead.join(" "))),
    }
}

/// The flight of a job of `purpose` running `args` on `env`. A fetch and a stream are reads of
/// one slot each (the slot's own single flight is `AzCtl::fetching`); they have none.
#[must_use]
pub fn flight_of(purpose: &Purpose, args: &[String], env: Option<&str>) -> Option<FlightKey> {
    match purpose {
        Purpose::Fetch { .. } | Purpose::Follow => None,
        Purpose::Plan(_) | Purpose::Run(_) | Purpose::Submit { .. } => {
            Some(flight_of_words(args, env))
        }
    }
}

// ==== the book ====

/// What the book knows of one job that has not ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: u64,
    pub effect: Effect,
    pub flight: Option<FlightKey>,
    /// What it is called on screen.
    pub label: String,
    /// Its cancel flag is set: it was asked to stop and has not ended.
    pub stopping: bool,
}

/// May a job start?
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admit {
    Go,
    /// A change of the same flight is in flight, running or stopping: what it is called.
    Busy(String),
}

/// What stopping a job asks of the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// A read (or one already stopping): its flag is set at once.
    Now,
    /// A change: it may be halfway, what it did stays done. The person is asked first.
    Ask,
}

/// What quitting now would lose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuitReason {
    /// The recovery key's step is open and the key is not ticked as stored: nothing else holds it.
    RecoveryKey,
    /// A confirmed change or a form's save runs, or is still stopping: what it is called.
    Running(String),
}

/// The jobs in flight and the rules over them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobBook {
    entries: Vec<Entry>,
}

/// How long a stopped job is waited for before the window lets it go: a read gets
/// [`CANCEL_GRACE`] (its thread may be blocked on something that never returns); a change gets
/// none - its command may be in the middle of a step, so the job stays, shown as stopping, until
/// the command ends.
#[must_use]
pub fn grace_of(effect: Effect) -> Option<Duration> {
    match effect {
        Effect::Read => Some(CANCEL_GRACE),
        Effect::Change => None,
    }
}

impl JobBook {
    /// The book of these jobs, in the order they started.
    #[must_use]
    pub fn new(entries: Vec<Entry>) -> Self {
        Self { entries }
    }

    /// Whether a job of `flight` may start now: not while a change of its flight is in flight
    /// (running, or stopping - a stopping change is still doing its step). A plan is a read, but
    /// it has its change's flight and waits for it; a job without a flight (a fetch) always goes.
    #[must_use]
    pub fn admit(&self, flight: Option<&FlightKey>) -> Admit {
        let Some(flight) = flight else {
            return Admit::Go;
        };
        match self
            .entries
            .iter()
            .find(|e| e.effect == Effect::Change && e.flight.as_ref() == Some(flight))
        {
            Some(held) => Admit::Busy(held.label.clone()),
            None => Admit::Go,
        }
    }

    /// What stopping job `id` asks: a change asks first; a read, a job already stopping and a job
    /// the book does not know stop at once.
    #[must_use]
    pub fn stop(&self, id: u64) -> Stop {
        match self.entries.iter().find(|e| e.id == id) {
            Some(e) if e.effect == Effect::Change && !e.stopping => Stop::Ask,
            _ => Stop::Now,
        }
    }

    /// What quitting now would lose, if anything: the recovery key's open step first (nothing
    /// else holds that key), then a change in flight - running or stopping. A fetch, a plan and
    /// a stream lose nothing, and neither does a plan waiting in the confirm: nothing has been
    /// done in its name, so it is dropped without a question.
    #[must_use]
    pub fn quit_gate(&self, recovery_open: bool) -> Option<QuitReason> {
        if recovery_open {
            return Some(QuitReason::RecoveryKey);
        }
        self.entries
            .iter()
            .rev()
            .find(|e| e.effect == Effect::Change)
            .map(|e| QuitReason::Running(e.label.clone()))
    }
}

// ==== what a job took from a form ====

/// A field a running job took its text from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
    /// A field of a page's form.
    Form(Field),
    /// A field of a go-live screen.
    Golive(GField),
    /// A field of the Setup page, by its key `<screen>.<field>`.
    Setup(String),
}

/// The fields the running jobs took their text from. A form keeps what the person typed until the
/// job reports: a run that failed leaves the text to be corrected and sent again, a run that
/// worked has used it and the form forgets it - a secret is not kept past that. Before, a field
/// was emptied when the job started, so a refused or failed save lost the typed text (A1-3, A1-16).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Held {
    by_job: BTreeMap<u64, Vec<Taken>>,
}

impl Held {
    /// Job `job` runs with the text of `fields`.
    pub fn took(&mut self, job: u64, fields: Vec<Taken>) {
        if !fields.is_empty() {
            self.by_job.insert(job, fields);
        }
    }

    /// Job `job` reported; `ok`: it did what it was asked. The fields to empty now: all it took
    /// after a success, none after a failure (the text stays in the form).
    pub fn reported(&mut self, job: u64, ok: bool) -> Vec<Taken> {
        let fields = self.by_job.remove(&job).unwrap_or_default();
        if ok {
            fields
        } else {
            Vec::new()
        }
    }
}

// ==== the ending ====

/// How a job ended, for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// It was not stopped: its exit code and its answer are what the window shows.
    Finished,
    /// It was stopped and its command did not finish by itself (or was left behind). A change
    /// may have run in part.
    Stopped { may_have_run_in_part: bool },
    /// A stop came, but the command had ended by itself meanwhile, with its own exit code and
    /// answer: a `block order --yes` that went through before the cancel reached it has ordered,
    /// and the window shows that, with the word that the stop came too late (K6).
    StoppedButDone,
}

impl Ending {
    /// How `done`, the end of a job of `effect`, is to be read.
    #[must_use]
    pub fn of(done: &JobDone, effect: Effect) -> Ending {
        if !done.cancelled {
            return Ending::Finished;
        }
        if ended_by_itself(done) {
            Ending::StoppedButDone
        } else {
            Ending::Stopped {
                may_have_run_in_part: effect == Effect::Change,
            }
        }
    }

    /// Whether the window reads the job's answer and exit code as it does a job nobody stopped.
    #[must_use]
    pub fn has_answer(self) -> bool {
        matches!(self, Ending::Finished | Ending::StoppedButDone)
    }
}

/// Whether the command ended with an exit code or an answer of its own, not the stop's: a typed
/// call that answered or failed for another reason than the cancel; a command line that exited
/// with anything but the cancel's code.
fn ended_by_itself(done: &JobDone) -> bool {
    match &done.answer {
        Some(Ok(_)) => true,
        Some(Err(f)) => f.kind != azctl::api::CANCELLED_KIND,
        None => done.exit.is_some_and(|code| code != azctl::CANCELLED),
    }
}

// ==== the keys ====

/// What Escape does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeDoes {
    /// The quit question is open: Keep open.
    KeepOpen,
    /// The stop question is open: Keep running.
    KeepRunning,
    /// A plan's confirm is open: Cancel.
    DeclinePlan,
    /// A change of the page runs: ask whether to stop it (a read stops at once).
    AskStop(u64),
    Nothing,
}

/// What Escape does: the question that is open closes first (the newest question over the oldest),
/// so one Escape never both closes a question and stops a job; else the page's running task.
#[must_use]
pub fn escape_does(
    quit_asked: bool,
    stop_asked: bool,
    confirm_open: bool,
    newest_long_job: Option<u64>,
) -> EscapeDoes {
    if quit_asked {
        EscapeDoes::KeepOpen
    } else if stop_asked {
        EscapeDoes::KeepRunning
    } else if confirm_open {
        EscapeDoes::DeclinePlan
    } else {
        newest_long_job.map_or(EscapeDoes::Nothing, EscapeDoes::AskStop)
    }
}

#[cfg(test)]
#[path = "tests/jobs_tests.rs"]
mod tests;
