//! How an s3d run ends, as init reads it (REVIEW28 B5-4, X-AR4-1; ARCH28 RF28 step 5). `azinit
//! s3d` returned 1 for every error: a node.toml that does not parse, a control plane that never
//! answered, a data directory that is not this node's and a panic alike, and init recorded every
//! exit in one `CrashWindow` and rolled the release back after five. The rollback is meant for a
//! release that crashes; an environment fault set it off too.
//!
//! The codes are sysexits(3): [`EX_SOFTWARE`] (70), [`EX_TEMPFAIL`] (75), [`EX_CONFIG`] (78).
//! [`ExitClass`] is what init makes of a code. The list of causes that exit 75 or 78 is short on
//! purpose: a release fault that returns one of them is never rolled back.

use azlin_proto::units::Secs;

/// A fault of the release: a start step that hangs for ever (`s3d::StartWatch`) ends the process
/// with it. It counts toward init's rollback, and it is never 75: a start that hangs for ever is
/// the release's fault and has to reach the rollback (AR4 corrects verify-B7-2's 75).
pub const EX_SOFTWARE: i32 = 70;
/// The environment is not ready: the control plane never answered, the data directories are not
/// this node's or do not open. Restarting later may work; the release is not at fault.
pub const EX_TEMPFAIL: i32 = 75;
/// node.toml is wrong: it does not read or does not parse. (A wrong command line is a fault of
/// the release that built it, [`EX_FAILED`]: init makes the arguments.)
pub const EX_CONFIG: i32 = 78;
/// What every other error returns (an old s3d returns it for all of them): a fault of the release.
pub const EX_FAILED: i32 = 1;

/// What init makes of the exit of an s3d run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitClass {
    /// Exit 0: s3d ended on purpose.
    Clean,
    /// 75 or 78: a fault of the environment or the configuration. It restarts with its backoff and
    /// is said (`s3d-environment-exit`); it never counts toward a rollback.
    Environment,
    /// Anything else, a signal (none) and [`EX_SOFTWARE`] included: a fault of the release. It
    /// counts toward the crash loop that rolls the release back.
    ReleaseFault,
}

impl ExitClass {
    /// The class of an exit code (`None`: the process was killed by a signal).
    pub fn of(code: Option<i32>) -> ExitClass {
        match code {
            Some(0) => ExitClass::Clean,
            Some(EX_TEMPFAIL | EX_CONFIG) => ExitClass::Environment,
            _ => ExitClass::ReleaseFault,
        }
    }
}

/// Why s3d's start failed, when the cause is the environment or the configuration: carried in the
/// error chain of the start, so `main` can turn it into the code init reads ([`code_of`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// node.toml is wrong, or there is none to run on: [`EX_CONFIG`].
    Config(String),
    /// The machine or the network is not as the node needs it: [`EX_TEMPFAIL`].
    Environment(String),
}

impl Fault {
    /// A configuration fault as an error.
    pub fn config(why: impl std::fmt::Display) -> anyhow::Error {
        anyhow::Error::new(Fault::Config(why.to_string()))
    }

    /// An environment fault as an error.
    pub fn environment(why: impl std::fmt::Display) -> anyhow::Error {
        anyhow::Error::new(Fault::Environment(why.to_string()))
    }

    /// `err` (everything it says) as an environment fault.
    pub fn environment_err(err: anyhow::Error) -> anyhow::Error {
        Fault::environment(format!("{err:#}"))
    }

    /// The exit code of the fault.
    pub fn code(&self) -> i32 {
        match self {
            Fault::Config(_) => EX_CONFIG,
            Fault::Environment(_) => EX_TEMPFAIL,
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Config(why) | Fault::Environment(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Fault {}

/// The exit code of an error that ended a run: its [`Fault`]'s, else [`EX_FAILED`].
pub fn code_of(err: &anyhow::Error) -> i32 {
    err.chain()
        .find_map(|cause| cause.downcast_ref::<Fault>())
        .map_or(EX_FAILED, Fault::code)
}

/// How a run of a role ends: its code, or the error said on stderr and [`code_of`] it. The
/// binary's `main` ends every role through it, so the code init reads is this function's.
pub fn finish(result: anyhow::Result<i32>) -> i32 {
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            code_of(&e)
        }
    }
}

/// A release whose s3d fails this many starts ...
pub const CRASH_LOOP_STARTS: usize = 5;
/// ... within this long crash-loops: init rolls back to the other slot (`init::upgrade`).
pub const CRASH_LOOP_WINDOW_SECS: Secs = Secs::new(600);

/// The child's last failed starts, for the crash-loop check: init's reading of the exits of s3d.
/// Only a fault of the release counts ([`ExitClass::ReleaseFault`]); an exit of the environment
/// restarts s3d with its backoff and never rolls the release back (REVIEW28 B5-4).
#[derive(Debug, Default, Clone)]
pub struct CrashWindow {
    /// init's monotonic seconds of the last failed starts, oldest first, at most
    /// [`CRASH_LOOP_STARTS`]. The main loop rolls the release back when [`CrashWindow::count`]
    /// reaches that limit.
    failures: std::collections::VecDeque<Secs>,
}

impl CrashWindow {
    /// A failed start at `at`, counted as a fault of the release (a spawn that failed).
    pub fn record(&mut self, at: Secs) {
        self.failures.push_back(at);
        while self.failures.len() > CRASH_LOOP_STARTS {
            self.failures.pop_front();
        }
    }

    /// An exit of s3d at `at` with `code` (none: a signal). Whether it counted: only a fault of
    /// the release does.
    pub fn record_exit(&mut self, at: Secs, code: Option<i32>) -> bool {
        let counts = ExitClass::of(code) == ExitClass::ReleaseFault;
        if counts {
            self.record(at);
        }
        counts
    }

    /// The failures within [`CRASH_LOOP_WINDOW_SECS`] before `now`.
    pub fn count(&self, now: Secs) -> usize {
        self.failures
            .iter()
            .filter(|t| now.saturating_sub(**t) <= CRASH_LOOP_WINDOW_SECS)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_failed_starts_within_ten_minutes_are_a_crash_loop() {
        let mut w = CrashWindow::default();
        for t in [0, 60, 120, 180] {
            w.record(Secs::new(t));
        }
        assert_eq!(w.count(Secs::new(200)), 4);
        w.record(Secs::new(240));
        assert_eq!(w.count(Secs::new(250)), CRASH_LOOP_STARTS);
        assert_eq!(
            w.count(Secs::new(60 + CRASH_LOOP_WINDOW_SECS.get() + 1)),
            3,
            "older failures fall out of the window"
        );
        for t in 300..400 {
            w.record(Secs::new(t));
        }
        assert!(w.failures.len() <= CRASH_LOOP_STARTS, "bounded");
    }
}
