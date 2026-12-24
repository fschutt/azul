//! The real seam of the runs: the job store of AzCI on this computer, read in this process ([`azci::runs_view`]). It holds every run
//! this computer started, also the ones that work on another machine. Nothing is made: a computer that never ran a job has no
//! store, and its list is empty. Every call may wait, so only a job makes it.

use std::path::PathBuf;

use azci::{
    job::Store,
    runs_view::{self, JobRow, RunRow, Standing, StepRow},
};
use azworkspace_core::runs::{Run, RunJob, RunState, RunStep, RunsBackend, RunsError};

/// The runs of the store of AzCI.
pub(crate) struct AzciRuns {
    /// The folder of the store; none when this computer has no home folder.
    root: Option<PathBuf>,
}

impl AzciRuns {
    /// The store as azci finds it (`AZCI_HOME`, else the data folder of the user).
    pub(crate) fn of_this_computer() -> AzciRuns {
        let variable = |name: &str| std::env::var_os(name).and_then(|value| value.into_string().ok());
        AzciRuns { root: azci::job::store_root_in(&variable).ok() }
    }

    /// The store in the folder `root`.
    #[cfg(test)]
    pub(crate) fn at(root: PathBuf) -> AzciRuns {
        AzciRuns { root: Some(root) }
    }

    /// The store, when there is one. A store that other accounts can write in is refused, as azci refuses it.
    fn store(&self) -> Result<Option<Store>, RunsError> {
        match self.root.as_ref().filter(|root| root.is_dir()) {
            Some(root) => Store::open_at(root.clone()).map(Some).map_err(RunsError::Failed),
            None => Ok(None),
        }
    }

    fn need(&self) -> Result<Store, RunsError> {
        self.store()?.ok_or_else(|| RunsError::Failed("azci has no job store on this computer".to_string()))
    }
}

fn state_of(standing: Standing) -> RunState {
    match standing {
        Standing::Waiting => RunState::Waiting,
        Standing::Running => RunState::Running,
        Standing::Passed => RunState::Passed,
        Standing::Unchanged => RunState::Unchanged,
        Standing::Partly => RunState::Partly,
        Standing::Failed => RunState::Failed,
        Standing::TimedOut => RunState::TimedOut,
        Standing::Cancelled => RunState::Cancelled,
        Standing::Skipped => RunState::Skipped,
        Standing::LeftOut => RunState::LeftOut,
        Standing::Blocked => RunState::Blocked,
        Standing::Lost => RunState::Lost,
    }
}

fn job_of(job: JobRow) -> RunJob {
    RunJob { name: job.name, state: state_of(job.standing), code: job.code, node: job.node, seconds: job.seconds, reason: job.reason }
}

pub(crate) fn run_of(run: RunRow) -> Run {
    Run {
        code: run.code,
        title: run.title,
        repository: run.repository,
        branch: run.branch,
        state: state_of(run.standing),
        started_at: run.started_ms / 1000,
        seconds: run.seconds,
        jobs: run.jobs.into_iter().map(job_of).collect(),
        notes: run.notes,
    }
}

pub(crate) fn step_of(step: StepRow) -> RunStep {
    RunStep { label: step.label, state: state_of(step.standing), seconds: step.ms / 1000, code: step.code, reason: step.reason }
}

impl RunsBackend for AzciRuns {
    fn runs(&self, most: usize) -> Result<Vec<Run>, RunsError> {
        let store = self.store()?;
        Ok(store.map_or_else(Vec::new, |store| runs_view::runs(&store, most).into_iter().map(run_of).collect()))
    }

    fn steps(&self, code: &str) -> Result<Vec<RunStep>, RunsError> {
        let steps = runs_view::steps(&self.need()?, code);
        Ok(steps.into_iter().map(step_of).collect())
    }

    fn log(&self, code: &str, most: u64) -> Result<String, RunsError> {
        runs_view::log(&self.need()?, code, most).map_err(RunsError::Failed)
    }

    fn stop(&self, code: &str) -> Result<(), RunsError> {
        runs_view::stop(&self.need()?, code).map_err(RunsError::Failed)
    }
}

#[cfg(test)]
#[path = "ws_runs_real_test.rs"]
mod ws_runs_real_test;
