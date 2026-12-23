//! The runs of AzCI that this computer started, as the window sees them: a run, its jobs, the steps of a job and a log.
//!
//! [`RunsBackend`] is the seam: the window looks through it and stops a run with it. The real one reads the job store of
//! AzCI on this computer; [`crate::runs_fake`] is the stand-in of the tests and the sample run. A run that works on another
//! machine is in the list too, with the name of that machine.
//!
//! What to show when nothing was picked is decided here ([`job_to_show`], [`step_to_show`]): the part that failed, else the
//! part that runs, else the last one.

use crate::{checks::Level, words::Words};

/// The most runs the window lists.
pub const RUNS_SHOWN: usize = 60;
/// The most of a log the window asks for, in bytes, and the most lines of it that it shows.
pub const LOG_BYTES: u64 = 256 * 1024;
pub const LOG_LINES: usize = 400;

/// Where a run, a job or a step stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunState {
    Waiting,
    Running,
    Passed,
    /// It passed before with the same files and was not run again.
    Unchanged,
    /// Nothing failed, and AzCI left something out that GitHub would have run.
    Partly,
    Failed,
    /// The time that its workflow gives it was over.
    TimedOut,
    Cancelled,
    /// The workflow leaves it out.
    Skipped,
    /// AzCI leaves it out, and GitHub would have run it.
    LeftOut,
    /// It needs something this computer does not have.
    Blocked,
    /// Its process ended without an answer.
    Lost,
}

impl RunState {
    /// Every state, for the tests of the words.
    pub const ALL: [RunState; 12] = [
        RunState::Waiting,
        RunState::Running,
        RunState::Passed,
        RunState::Unchanged,
        RunState::Partly,
        RunState::Failed,
        RunState::TimedOut,
        RunState::Cancelled,
        RunState::Skipped,
        RunState::LeftOut,
        RunState::Blocked,
        RunState::Lost,
    ];

    /// The name of the state, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            RunState::Waiting => "azworkspace-runs-state-waiting",
            RunState::Running => "azworkspace-runs-state-running",
            RunState::Passed => "azworkspace-runs-state-passed",
            RunState::Unchanged => "azworkspace-runs-state-unchanged",
            RunState::Partly => "azworkspace-runs-state-partly",
            RunState::Failed => "azworkspace-runs-state-failed",
            RunState::TimedOut => "azworkspace-runs-state-timed-out",
            RunState::Cancelled => "azworkspace-runs-state-cancelled",
            RunState::Skipped => "azworkspace-runs-state-skipped",
            RunState::LeftOut => "azworkspace-runs-state-left-out",
            RunState::Blocked => "azworkspace-runs-state-blocked",
            RunState::Lost => "azworkspace-runs-state-lost",
        })
    }

    /// The colour of its mark: `None` for a state that is neither good nor bad (it waits, its workflow leaves it out).
    #[must_use]
    pub const fn level(self) -> Option<Level> {
        match self {
            RunState::Passed | RunState::Unchanged => Some(Level::Ok),
            RunState::Running | RunState::Partly | RunState::LeftOut | RunState::Blocked | RunState::Lost => Some(Level::Warn),
            RunState::Failed | RunState::TimedOut => Some(Level::Fail),
            RunState::Waiting | RunState::Cancelled | RunState::Skipped => None,
        }
    }

    /// Whether it still changes.
    #[must_use]
    pub const fn is_going(self) -> bool {
        matches!(self, RunState::Waiting | RunState::Running)
    }
}

/// One job of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunJob {
    pub name: String,
    pub state: RunState,
    /// What its steps and its log are asked for with. `None`: it has not started.
    pub code: Option<String>,
    /// The machine it runs on; empty for this computer.
    pub node: String,
    pub seconds: u64,
    /// Why it failed or did not run, as AzCI says it.
    pub reason: String,
}

/// One run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub code: String,
    /// The event (`ci:push`) or the command.
    pub title: String,
    pub repository: String,
    pub branch: String,
    pub state: RunState,
    /// Seconds since 1970.
    pub started_at: u64,
    pub seconds: u64,
    pub jobs: Vec<RunJob>,
    /// What AzCI says of the run and of none of its jobs: a workflow that it left out, a file that did not arrive.
    pub notes: Vec<String>,
}

/// One step of a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunStep {
    pub label: String,
    pub state: RunState,
    pub seconds: u64,
    /// What its log is asked for with.
    pub code: Option<String>,
    /// Why it failed or did not run, as AzCI says it.
    pub reason: String,
}

/// Why the runs could not be read or stopped. `Failed` keeps what AzCI said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunsError {
    /// This build has no AzCI in it.
    NotBuilt(&'static str),
    Failed(String),
}

impl RunsError {
    /// The words for the person.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            RunsError::NotBuilt(what) => Words::new("azworkspace-mesh-not-built").arg("what", what),
            RunsError::Failed(why) => Words::new("azworkspace-runs-failed").arg("why", why),
        }
    }

    /// The words for a run that could not be stopped.
    #[must_use]
    pub fn stop_words(&self) -> Words {
        match self {
            RunsError::NotBuilt(_) => self.words(),
            RunsError::Failed(why) => Words::new("azworkspace-runs-stop-failed").arg("why", why),
        }
    }
}

/// What the window asks of the runs. Every call may read the disk or wait: a worker makes it.
pub trait RunsBackend: Send + Sync {
    /// The newest runs, at most `most`.
    ///
    /// # Errors
    ///
    /// The runs of this computer cannot be read.
    fn runs(&self, most: usize) -> Result<Vec<Run>, RunsError>;

    /// The steps the job with this code has ended so far.
    ///
    /// # Errors
    ///
    /// As [`RunsBackend::runs`].
    fn steps(&self, code: &str) -> Result<Vec<RunStep>, RunsError>;

    /// The end of the log of the job or the step with this code, at most `most` bytes, plain text.
    ///
    /// # Errors
    ///
    /// The log is not there any more, and why.
    fn log(&self, code: &str, most: u64) -> Result<String, RunsError>;

    /// Stops the run with this code.
    ///
    /// # Errors
    ///
    /// It could not be stopped, and why.
    fn stop(&self, code: &str) -> Result<(), RunsError>;
}

fn worth<T>(list: &[T], state: impl Fn(&T) -> RunState, has_code: impl Fn(&T) -> bool) -> Option<usize> {
    let with = |is: fn(RunState) -> bool| list.iter().position(|item| is(state(item)) && has_code(item));
    with(|state| state.level() == Some(Level::Fail)).or_else(|| with(|state| state == RunState::Running)).or_else(|| list.iter().rposition(has_code))
}

/// The job of a run that is shown when none was picked: the first that failed, else the first that runs, else the last that started.
#[must_use]
pub fn job_to_show(jobs: &[RunJob]) -> Option<usize> {
    worth(jobs, |j| j.state, |j| j.code.is_some())
}

/// The step of a job that is shown when none was picked, by the same rule.
#[must_use]
pub fn step_to_show(steps: &[RunStep]) -> Option<usize> {
    worth(steps, |s| s.state, |s| s.code.is_some())
}

/// The last [`LOG_LINES`] lines of a log.
#[must_use]
pub fn log_lines(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(LOG_LINES)..].join("\n")
}

/// `1:05`, `12:30`, `1:02:07`: a duration.
#[must_use]
pub fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
#[path = "runs_test.rs"]
mod runs_test;
