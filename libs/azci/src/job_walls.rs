//! The box round a native CI job, whichever system it runs on. The lane speaks to this and to neither of the two, so that no step runs beside a box on one
//! of them.

use std::{path::{Path, PathBuf}, time::Duration};

use crate::{
    mac_job::MacJob,
    own_box::{self, Needs, Outside, Sealed, Step},
    own_end::{BoxEnd, Has, NotStarted},
};

/// The two are of very different size, and there is one for each job.
pub enum JobWalls {
    Linux(Box<Sealed>),
    Mac(Box<MacJob>),
}

/// Which variables of azci's own environment the steps begin with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Begins {
    /// Those of a list (`job_run::step_environment`).
    WithAList,
    /// None but those that the owner of the machine names one by one in `AZCI_STEP_KEEP`.
    Empty,
}

/// A box whose programs azci runs and notes: the one of a job, or the one of a single command.
pub trait Steps {
    /// Runs a step to its end, or until its time is over or `cancelled` says so. `started` gets the number of its process.
    fn run(&self, step: Step, limit: Duration, started: &mut dyn FnMut(u32), cancelled: &dyn Fn() -> bool) -> BoxEnd;
    /// What there is to tell after a step besides its end.
    fn take_told(&self) -> Vec<String>;
}

impl Steps for Sealed {
    fn run(&self, step: Step, limit: Duration, started: &mut dyn FnMut(u32), cancelled: &dyn Fn() -> bool) -> BoxEnd {
        Sealed::run(self, step, limit, started, cancelled)
    }

    fn take_told(&self) -> Vec<String> {
        Vec::new()
    }
}

impl Steps for JobWalls {
    fn run(&self, step: Step, limit: Duration, started: &mut dyn FnMut(u32), cancelled: &dyn Fn() -> bool) -> BoxEnd {
        match self {
            JobWalls::Linux(sealed) => sealed.run(step, limit, started, cancelled),
            JobWalls::Mac(job) => job.run(step, limit, started, cancelled),
        }
    }

    fn take_told(&self) -> Vec<String> {
        match self {
            JobWalls::Linux(_) => Vec::new(),
            JobWalls::Mac(job) => job.take_told(),
        }
    }
}

impl JobWalls {
    /// Makes the box of the job `name`. `disk`: what its repository names in azci.json, in MB. There is no way on without a box.
    ///
    /// # Errors
    ///
    /// The box does not stand on this machine.
    pub fn start(outside: &Outside, needs: &Needs, name: &str, disk: Option<u64>, door: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<JobWalls, NotStarted> {
        if cfg!(target_os = "macos") {
            return MacJob::start(outside, needs, name, disk, door, say).map(|job| JobWalls::Mac(Box::new(job)));
        }
        Ok(Sealed::start(outside, needs, door, say).map(|sealed| JobWalls::Linux(Box::new(sealed)))?)
    }

    pub fn begins(&self) -> Begins {
        match self {
            JobWalls::Linux(_) => Begins::WithAList,
            JobWalls::Mac(_) => Begins::Empty,
        }
    }

    pub fn step(&self, script: &str, variables: &[(String, String)]) -> Step {
        match self {
            JobWalls::Linux(sealed) => sealed.step(script, variables),
            JobWalls::Mac(job) => job.step(script, variables),
        }
    }

    pub fn has(&self, program: &str) -> Has {
        match self {
            JobWalls::Linux(sealed) => sealed.has(program),
            JobWalls::Mac(job) => job.has(program),
        }
    }

    pub fn told(&self, name: &str, most: u64) -> String {
        match self {
            JobWalls::Linux(sealed) => sealed.told(name, most),
            JobWalls::Mac(job) => job.told(name, most),
        }
    }

    /// The folder where azci puts files for the steps.
    pub fn seen(&self) -> &Path {
        match self {
            JobWalls::Linux(sealed) => sealed.seen(),
            JobWalls::Mac(job) => job.seen(),
        }
    }

    /// The same folder as the steps call it.
    pub fn seen_inside(&self) -> &Path {
        match self {
            JobWalls::Linux(_) => Path::new(own_box::SEEN),
            JobWalls::Mac(job) => job.seen(),
        }
    }

    /// The folder for temporary files as the steps call it.
    pub fn temporary(&self) -> PathBuf {
        match self {
            JobWalls::Linux(_) => PathBuf::from(own_box::TEMPORARY),
            JobWalls::Mac(job) => job.temporary(),
        }
    }

    pub fn name_inside(&self, folder: &Path) -> Option<PathBuf> {
        match self {
            JobWalls::Linux(sealed) => sealed.name_inside(folder),
            JobWalls::Mac(job) => job.name_inside(folder),
        }
    }
}
