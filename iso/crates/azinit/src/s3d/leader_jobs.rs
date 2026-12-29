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
use crate::util::exclusive::{AlreadyRunning, Exclusive, Running};

/// The jobs' last runs on this server, in its state home.
pub const FILE: &str = "leader-jobs.json";

/// A job that failed is tried again after this long rather than after its whole interval.
pub const RETRY_SECS: i64 = 3600;

/// How often the loops look whether a job is due.
pub fn look_every(intervals: &super::Intervals) -> Duration {
    Duration::from_secs(intervals.leader_jobs)
}

/// The jobs' last runs ([`FILE`]), and which of them run now.
#[derive(Debug)]
pub struct LeaderJobs {
    kept: Durable<BTreeMap<String, i64>>,
    /// The jobs running on this server now, by name: a job takes its name before its first look
    /// and the guard ends the run, so the daily loop and an admin call cannot run one at once
    /// (REVIEW28 B3-9; the file above knows only when jobs ended).
    running: Exclusive<&'static str>,
}

impl Default for LeaderJobs {
    fn default() -> Self {
        LeaderJobs {
            kept: Durable::memory(BTreeMap::new()),
            running: Exclusive::new(),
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
        LeaderJobs {
            kept,
            running: Exclusive::new(),
        }
    }

    /// Takes `job` for a run by `who`, or says who has it. Whoever runs a job holds the guard for
    /// the whole run; a second start is refused, not queued.
    ///
    /// # Errors
    ///
    /// [`AlreadyRunning`] with the holder's name while the job runs.
    pub fn begin(
        &self,
        job: &'static str,
        who: &str,
    ) -> Result<Running<&'static str>, AlreadyRunning> {
        self.running.begin(job, who)
    }

    /// Whether `job` is due at `now` with `interval` seconds between runs: it never ran here, or
    /// the interval passed since, or its last run is stamped further ahead of `now` than a step of
    /// the clock explains ([`crate::util::stamp::STEP`]): such a stamp is not a run, it is a clock that was
    /// ahead when the job ran (a bad RTC before SNTP) and has been corrected since, and holding
    /// the job back until `now` caught up with it, plus its interval, delayed a daily job by the
    /// whole error (REVIEW28 B1-13). The job runs again, which each of them is safe to do.
    pub fn due(&self, job: &str, interval: i64, now: i64) -> bool {
        let every =
            azlin_proto::units::Secs::from_i64(interval).unwrap_or(azlin_proto::units::Secs::ZERO);
        self.kept.with(|m| {
            m.get(job).is_none_or(|at| {
                crate::util::stamp::due(
                    azlin_proto::units::UnixSecs::<azlin_proto::units::NodeClock>::new(*at),
                    azlin_proto::units::UnixSecs::new(now),
                    every,
                )
            })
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

    /// REVIEW28 B3-9: the daily loop and `POST /admin/compact` could run the rows' compaction at the
    /// same time over the same raw rows. A job is taken by one run at a time; the refusal says who
    /// has it; another job is free; the run's end (the guard's drop) frees it. RED by reasoning:
    /// `begin` does not exist on the old code, where nothing stopped the second run.
    #[test]
    fn b3_9_a_daily_job_runs_once_at_a_time() {
        let jobs = LeaderJobs::default();
        let loop_run = jobs.begin("rows_compaction", "the daily loop").unwrap();
        let admin = jobs.begin("rows_compaction", "an admin call").unwrap_err();
        assert_eq!(admin.who, "the daily loop");
        assert!(
            jobs.begin("cold_export", "the daily loop").is_ok(),
            "another job"
        );
        drop(loop_run);
        assert!(jobs.begin("rows_compaction", "an admin call").is_ok());
    }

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

    /// REVIEW28 B1-13: a node's clock was six days ahead when the cold export ran (a bad RTC before
    /// SNTP); the stamp was in the future, and the daily job was not due again for seven days. A
    /// last run stamped past what a clock step explains is no run; a small step back still is one.
    /// (RED not run: on the old code the first assertion fails, the job is due only after the
    /// stamp plus the interval.)
    #[test]
    fn b1_13_a_run_stamped_in_the_future_does_not_hold_a_job_back() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join(FILE);
        let t = 1_800_000_000;
        let jobs = LeaderJobs::load(Some(file.clone()));
        jobs.ran("cold_export", t + 6 * 86_400);
        assert!(
            jobs.due("cold_export", 86_400, t),
            "a stamp six days ahead held the job back for seven"
        );
        // kept in the file, it is the same after a restart
        drop(jobs);
        assert!(LeaderJobs::load(Some(file)).due("cold_export", 86_400, t));
        // an NTP step back of a few seconds is no reason to run it again at once
        let jobs = LeaderJobs::default();
        jobs.ran("compaction", t + 5);
        assert!(!jobs.due("compaction", 86_400, t));
        assert!(!jobs.due("compaction", 86_400, t + 600));
        // ordinary runs as before: not due inside the interval, due at its end
        jobs.ran("remote_reconcile", t);
        assert!(!jobs.due("remote_reconcile", 86_400, t + 86_399));
        assert!(jobs.due("remote_reconcile", 86_400, t + 86_400));
    }

    /// D11 (X-DELTA-NODE-INIT-26, B3-12; ARCH29 9.10.10; `planning/architecture.md` S40): a scheduled check does not wait
    /// on a stamp from the future. A job whose last run is stamped a day, a week or a year ahead of the clock (a bad RTC
    /// before SNTP, kept in the file) is due, whatever the distance; within a step of the clock it is the present and the
    /// job does not run twice. The slot audit of `repair.rs` (B3-12) stood on the same test and is block-store code
    /// the target deletes (R1): its scheduled-check twins in the code that stays are `offsite::ask_again` and
    /// `pg::scrub::DiskScrub::deep_due`, each held by this property in its own test.
    #[test]
    fn d11_a_daily_job_stamped_in_the_future_is_due_at_any_distance_and_a_step_is_no_reason_to_run_twice(
    ) {
        let t = 1_800_000_000;
        for ahead in [601, 3_600, 86_400, 6 * 86_400, 400 * 86_400] {
            let jobs = LeaderJobs::default();
            jobs.ran("cold_export", t + ahead);
            assert!(
                jobs.due("cold_export", 86_400, t),
                "{ahead} s ahead held the job back"
            );
        }
        for ahead in [0, 1, 599, 600] {
            let jobs = LeaderJobs::default();
            jobs.ran("cold_export", t + ahead);
            assert!(
                !jobs.due("cold_export", 86_400, t),
                "{ahead} s ahead ran just now"
            );
        }
        let jobs = LeaderJobs::default();
        jobs.ran("cold_export", t - 86_399);
        assert!(!jobs.due("cold_export", 86_400, t));
        jobs.ran("cold_export", t - 86_400);
        assert!(jobs.due("cold_export", 86_400, t));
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
