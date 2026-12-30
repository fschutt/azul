//! The stand-in install of [`crate::installs`]: for the tests and the sample run.
//!
//! [`FakeInstall`] walks the four steps of the real install and answers the way it does: the first install of a program on a server
//! changes something, the same install again finds everything as wanted. A server can be made **unreachable** (the walk stops at the
//! first step), and a failure can be made to happen at a step. Nothing is written anywhere and no network is used. The version it
//! reports says `sample`, so that nobody takes it for a real one.

use std::{
    collections::BTreeSet,
    sync::{Mutex, MutexGuard, PoisonError},
};

use crate::installs::{InstallBackend, InstallError, InstallPlan, InstallStage, Installed, Program, ReachedBy, INSTALL_STAGES};

/// The version the stand-in says it put on a server.
pub const SAMPLE_VERSION: &str = "0.1.0 (sample)";

/// Where the programs of the sample answer.
#[must_use]
pub fn sample_reach(program: Program) -> ReachedBy {
    match program {
        Program::Azproxy => ReachedBy::Browsers { https: 443 },
        Program::Azci => ReachedBy::Machines { port: 7477 },
    }
}

#[derive(Debug, Default)]
struct State {
    /// The programs it has installed: server id and program.
    done: BTreeSet<(String, &'static str)>,
    down: BTreeSet<String>,
    fail: Option<(u8, InstallError)>,
    calls: Vec<String>,
}

/// The stand-in install. The state is behind one lock inside the struct; nothing is global.
#[derive(Debug, Default)]
pub struct FakeInstall {
    state: Mutex<State>,
}

impl FakeInstall {
    /// A world where nothing is installed yet.
    #[must_use]
    pub fn new() -> FakeInstall {
        FakeInstall::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes a server answer or not.
    pub fn set_down(&self, server: &str, down: bool) {
        let mut state = self.state();
        if down {
            state.down.insert(server.to_string());
        } else {
            state.down.remove(server);
        }
    }

    /// The next install fails at the step (1 to 4) with this error.
    pub fn fail_at(&self, step: u8, error: InstallError) {
        self.state().fail = Some((step, error));
    }

    /// The installs so far, one line each (the program, the name and the login).
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }
}

impl InstallBackend for FakeInstall {
    fn is_sample(&self) -> bool {
        true
    }

    fn install(&self, plan: &InstallPlan, progress: &mut dyn FnMut(InstallStage)) -> Result<Installed, InstallError> {
        let (unreachable, failure) = {
            let mut state = self.state();
            state.calls.push(format!("{} {} {}", plan.program.bin(), plan.name, plan.login));
            (state.down.contains(&plan.server), state.fail.take())
        };
        for stage in INSTALL_STAGES {
            progress(stage);
            if unreachable && stage == InstallStage::Connect {
                return Err(InstallError::Unreachable);
            }
            if let Some((step, error)) = &failure {
                if *step == stage.number() {
                    return Err(error.clone());
                }
            }
        }
        let first = self.state().done.insert((plan.server.clone(), plan.program.bin()));
        let next = Some(match plan.program {
            Program::Azproxy => format!("azproxy status --proxy {}", plan.name),
            Program::Azci => format!("azci run --node {} -- 'ls'", plan.name),
        });
        Ok(Installed { version: format!("{} {SAMPLE_VERSION}", plan.program.bin()), changed: first, reached_by: sample_reach(plan.program), next, in_the_way: None })
    }
}

#[cfg(test)]
#[path = "installs_fake_test.rs"]
mod installs_fake_test;
