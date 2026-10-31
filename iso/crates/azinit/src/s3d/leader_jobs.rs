//! When this server last ran each of the leader's daily jobs: the cold export, the compaction of the
//! block's rows, the remote reconcile (DURABLE27 round 2, a K4 pattern). They were phased from the
//! process's start: a node restarted more often than daily ran them at every start, and one that
//! was not the leader at that moment did not for another day, as a new leader waited a day of its
//! own. The loops look every [`look_every`] and run a job when this server leads and the job's
//! interval passed since it last ran here, as kept in [`FILE`] in the state home.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::util::durable::{Durable, DurableFile};

/// The jobs' last runs on this server, in its state home.
pub const FILE: &str = "leader-jobs.json";

/// A job that failed is tried again after this long rather than after its whole interval.
pub const RETRY_SECS: i64 = 3600;

/// How often the loops look whether a job is due.
pub fn look_every() -> Duration {
    Duration::from_secs(if cfg!(feature = "dev") { 15 } else { 300 })
}

/// The jobs' last runs ([`FILE`]).
#[derive(Debug)]
pub struct LeaderJobs {
    kept: Durable<BTreeMap<String, i64>>,
}

impl Default for LeaderJobs {
    fn default() -> Self {
        LeaderJobs {
            kept: Durable::memory(BTreeMap::new()),
        }
    }
}

impl LeaderJobs {
    /// The last runs kept in `file` (none: in memory only). A file that does not read is said; the
    /// jobs then run at their next look (each is safe to run again).
    pub fn load(file: Option<PathBuf>) -> LeaderJobs {
        let (kept, problem) = Durable::load(file.map(DurableFile::new), 64 * 1024);
        if let Some(why) = problem {
            crate::event!(
                log::Level::Warn,
                "leader_jobs",
                "{why}: the daily jobs run at their next look"
            );
        }
        LeaderJobs { kept }
    }

    /// Whether `job` is due at `now` with `interval` seconds between runs: it never ran here, or
    /// the interval passed since.
    pub fn due(&self, job: &str, interval: i64, now: i64) -> bool {
        self.kept.with(|m| {
            m.get(job)
                .is_none_or(|at| now.saturating_sub(*at) >= interval)
        })
    }

    /// `job` ran at `now`.
    pub fn ran(&self, job: &str, now: i64) {
        self.keep(job, now);
    }

    /// `job` failed at `now`: it is due again after [`RETRY_SECS`], not after its whole interval.
    pub fn failed(&self, job: &str, interval: i64, now: i64) {
        let at = now.saturating_sub(interval.saturating_sub(RETRY_SECS).max(0));
        self.keep(job, at);
    }

    fn keep(&self, job: &str, at: i64) {
        let ((), saved) = self.kept.update(|m| {
            m.insert(job.to_string(), at);
        });
        if let Err(e) = saved {
            log::warn!(target: "azlin::leader_jobs", "{FILE}: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DURABLE27 round 2 (a K4 pattern): the daily jobs ran by the clock of the process's start. A
    /// restart lost when they last ran; now the last run is kept and a job is due once its interval
    /// passed, whenever the server restarted in between; a failed one again after an hour.
    #[test]
    fn round2_a_daily_job_is_due_by_its_last_run_not_by_the_start() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join(FILE);
        let t = 1_800_000_000;
        let jobs = LeaderJobs::load(Some(file.clone()));
        assert!(jobs.due("cold_export", 86_400, t), "never ran here: due");
        jobs.ran("cold_export", t);
        assert!(!jobs.due("cold_export", 86_400, t + 600));
        drop(jobs);
        // the restart, ten minutes later: not due again
        let again = LeaderJobs::load(Some(file.clone()));
        assert!(
            !again.due("cold_export", 86_400, t + 600),
            "a restart ran the daily job again"
        );
        assert!(again.due("cold_export", 86_400, t + 86_400));
        again.failed("compaction", 86_400, t);
        assert!(!again.due("compaction", 86_400, t + RETRY_SECS - 1));
        assert!(again.due("compaction", 86_400, t + RETRY_SECS));
        std::fs::write(&file, b"{torn").unwrap();
        assert!(LeaderJobs::load(Some(file)).due("cold_export", 86_400, t + 600));
    }

    /// TESTREVIEW27 (DURABLE27, a K5 default inside RF3): a `Durable` fact whose file does not
    /// read loads as its default; the caller must say so. The leader's jobs raise an event
    /// naming the file, and run at their next look.
    #[test]
    fn a_damaged_leader_jobs_file_raises_an_event_not_a_silent_default() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join(FILE);
        std::fs::write(&file, b"{torn").unwrap();
        crate::util::logging::tap();
        let jobs = LeaderJobs::load(Some(file.clone()));
        let ev = crate::util::logging::tapped();
        assert!(
            ev.iter()
                .any(|e| e.kind == "leader_jobs" && e.message.contains(FILE)),
            "{ev:?}"
        );
        assert!(jobs.due("cold_export", 86_400, 1_800_000_000));
        // a file that is not there is no news
        let none = d.path().join("other").join(FILE);
        crate::util::logging::tap();
        LeaderJobs::load(Some(none));
        assert!(crate::util::logging::tapped().is_empty());
    }
}
