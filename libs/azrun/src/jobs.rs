//! The jobs of a version: `every` runs a command on a clock (wp-cron every five minutes, a database backup every six hours),
//! `after-start` once when the version is live, and `before-switch` before a new version takes over (a snapshot of the database).
//!
//! A job is one more process of the engine with the same folders and environment as the app, without a port. It takes its turn at
//! the gate of the site: a job on a site with an exclusive folder takes every place, so no request and no other job touches the
//! folder while it runs. A job that runs over its time gets TERM, and KILL after the grace.

use std::{
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::sitemeta_run::{Job, When};

use crate::{
    child, host_panic,
    instance::{Instance, State},
    logs::redact,
    mounts,
    setup::Talk,
};

/// The time a new process has to be ready while the requests wait at the gate.
pub(crate) const NEW_START: Duration = Duration::from_secs(30);

/// How a job ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobResult {
    pub name: String,
    pub code: Option<i32>,
    pub timed_out: bool,
    pub skipped: bool,
    pub note: String,
}

impl JobResult {
    #[must_use]
    pub fn ok(&self) -> bool {
        self.code == Some(0) && !self.timed_out && !self.skipped
    }
}

/// How the last run of a job of a live version ended. Its word goes over the link of the runner ([`Instance::view`]) to the proxy.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastRun {
    /// It did not run since this version started: its time has not come.
    NotYet,
    /// Another server of the network runs it and knows how it ended.
    Elsewhere,
    /// It ended with 0.
    Done,
    /// It ended with another code, or its engine did.
    Failed,
    /// It was ended because it ran over its time.
    OverTime,
    /// It never began: the site was busy or is not set up, the engine did not start, or a job before it failed.
    NotStarted,
    /// The runner has no thread for the jobs of this version: none of them runs.
    NoClock,
}

impl LastRun {
    pub const ALL: [LastRun; 7] = [LastRun::NotYet, LastRun::Elsewhere, LastRun::Done, LastRun::Failed, LastRun::OverTime, LastRun::NotStarted, LastRun::NoClock];

    pub fn of(result: &JobResult) -> LastRun {
        if result.skipped {
            LastRun::NotStarted
        } else if result.timed_out {
            LastRun::OverTime
        } else if result.code == Some(0) {
            LastRun::Done
        } else {
            LastRun::Failed
        }
    }

    /// The word in the state of the runner and in the state file of the proxy.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            LastRun::NotYet => "not-yet",
            LastRun::Elsewhere => "elsewhere",
            LastRun::Done => "done",
            LastRun::Failed => "failed",
            LastRun::OverTime => "over-time",
            LastRun::NotStarted => "not-started",
            LastRun::NoClock => "no-clock",
        }
    }

    /// The one with this word; `None` is a word that this version does not know, and never a good answer.
    #[must_use]
    pub fn of_word(word: &str) -> Option<LastRun> {
        LastRun::ALL.into_iter().find(|last| last.word() == word)
    }
}

/// How a job of a live version stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobStand {
    pub last: LastRun,
    /// What the run said about its end, without a secret.
    pub note: String,
    /// Since when each run ended like the last one.
    pub since: Instant,
}

/// The places a job takes at the gate: all of them when a folder is exclusive. The database of an app that may have workers is in no folder.
#[must_use]
pub fn places_of(instance: &Instance) -> usize {
    let exclusive = instance.mounts().iter().any(|mount| mount.persist.as_ref().is_some_and(|persist| persist.exclusive));
    if exclusive && !instance.many {
        instance.gate().total()
    } else {
        1
    }
}

/// Runs one job to its end. `cancelled` is asked while the job runs; true ends it.
pub fn run_job(instance: &Arc<Instance>, job: &Job, kill_after: Duration, cancelled: &dyn Fn() -> bool) -> JobResult {
    run_with(instance, job, kill_after, cancelled, None)
}

/// [`run_job`] for a process that is told something ([`crate::setup`]).
pub fn run_with(instance: &Arc<Instance>, job: &Job, kill_after: Duration, cancelled: &dyn Fn() -> bool, talk: Option<&Talk>) -> JobResult {
    let name = job.name.clone();
    let logs = instance.logs();
    let wait = Duration::from_secs(job.timeout_seconds.max(instance.plan.run.limits.queue_seconds));
    let permit = match instance.gate().acquire(places_of(instance), 1000, wait) {
        Ok(permit) => permit,
        Err(why) => {
            logs.line("job", &format!("{name}: skipped, the site is busy ({why:?})"));
            return JobResult { name, code: None, timed_out: false, skipped: true, note: format!("the gate was not free in {} seconds", wait.as_secs()) };
        }
    };
    if places_of(instance) == instance.gate().total() {
        let cleared = mounts::clear_stale_locks(instance.mounts());
        if cleared > 0 {
            logs.line("job", &format!("{name}: {cleared} lock(s) that an ended process left on a database removed"));
        }
    }
    let line = match instance.job_line(&job.command) {
        Ok(line) => line,
        Err(error) => {
            logs.line("job", &format!("{name}: cannot start: {error}"));
            return JobResult { name, code: None, timed_out: false, skipped: true, note: error.to_string() };
        }
    };
    let started = Instant::now();
    let secrets = instance.plan.secret_values();
    // A job before a switch works for a version that has answered nobody yet.
    let databases = (job.when != When::BeforeSwitch).then(|| mounts::databases(instance.mounts()));
    let caps = &instance.ctx.caps;
    let place = caps.job(&instance.allowance, &|refused| logs.line("job", &format!("{name}: {refused}")));
    let mut spawned = match child::spawn_with(&line, logs, &secrets, 8192, place, caps, talk) {
        Ok(spawned) => spawned.noted_in(instance.run_dir()),
        Err(error) => {
            logs.line("job", &format!("{name}: the engine cannot be started: {error}"));
            return JobResult { name, code: None, timed_out: false, skipped: true, note: error.to_string() };
        }
    };
    let limit = Duration::from_secs(job.timeout_seconds);
    let result = loop {
        match spawned.try_wait() {
            Ok(Some(status)) => {
                // the whole error output is read before the job is judged: the line of a host panic may come last
                spawned.settle();
                let panic = spawned.host_panic().map(|reason| redact(&reason, &secrets));
                let how = spawned.place().how(Some(status));
                instance.count_end(how);
                break finished(name.clone(), status.code(), how.to_string(), panic);
            }
            Ok(None) => {}
            Err(error) => break JobResult { name: name.clone(), code: None, timed_out: false, skipped: false, note: error.to_string() },
        }
        if started.elapsed() >= limit || cancelled() {
            let timed_out = started.elapsed() >= limit;
            let status = spawned.end(kill_after);
            break JobResult { name: name.clone(), code: None, timed_out, skipped: false, note: format!("{} ({})", if timed_out { "over its time" } else { "cancelled" }, child::describe(status)) };
        }
        thread::sleep(Duration::from_millis(20));
    };
    logs.line("job", &format!("{name}: {} after {:.1} seconds", result.note, started.elapsed().as_secs_f32()));
    if databases.is_some_and(|before| before != mounts::databases(instance.mounts())) {
        instance.start_anew(&format!("the job {name} changed the length of a database, and the engine goes on with the old one"), NEW_START);
    }
    drop(permit);
    result
}

/// How a job ended whose engine exited with `code` (described as `described`), given the reason of a host panic of the engine when
/// its error output had one. A host panic fails the job whatever the exit code; an exit of 0 is then recorded as
/// [`host_panic::PANIC_EXIT`], and the note names the panic and the real exit.
#[must_use]
pub fn finished(name: String, code: Option<i32>, described: String, panic: Option<String>) -> JobResult {
    match panic {
        None => JobResult { name, code, timed_out: false, skipped: false, note: described },
        Some(reason) => {
            let code = code.filter(|code| *code != 0).or(Some(host_panic::PANIC_EXIT));
            JobResult { name, code, timed_out: false, skipped: false, note: format!("{reason} ({described})") }
        }
    }
}

/// Runs the jobs of one `when`, in the order of the file, and stops at the first that does not end with 0.
pub fn run_all(instance: &Arc<Instance>, which: &When, kill_after: Duration, cancelled: &dyn Fn() -> bool) -> Vec<JobResult> {
    let mut results = Vec::new();
    for job in instance.plan.run.jobs.iter().filter(|job| &job.when == which) {
        let result = run_job(instance, job, kill_after, cancelled);
        let failed = !result.ok();
        results.push(result);
        if failed {
            break;
        }
    }
    results
}

/// The clock of the jobs of a live version.
pub struct Schedule {
    stopped: Mutex<bool>,
    /// Until then another server of the network runs the jobs on a clock.
    held_until: Mutex<Option<Instant>>,
    /// Until then the site is paused: no job runs, on a clock or after the start.
    paused_until: Mutex<Option<Instant>>,
    wake: Condvar,
}

impl Schedule {
    /// Starts the thread that runs the `after-start` jobs once and the `every` jobs on their clock, until [`Schedule::stop`].
    #[must_use]
    pub fn start(instance: &Arc<Instance>, kill_after: Duration, paused_until: Option<Instant>) -> Arc<Schedule> {
        let schedule = Arc::new(Schedule { stopped: Mutex::new(false), held_until: Mutex::new(None), paused_until: Mutex::new(paused_until), wake: Condvar::new() });
        let (thread_schedule, thread_instance) = (Arc::clone(&schedule), Arc::clone(instance));
        if let Err(error) = thread::Builder::new().name(format!("azrun-jobs-v{}", instance.plan.version)).spawn(move || thread_schedule.run(&thread_instance, kill_after)) {
            let note = format!("the thread of the jobs cannot be started: {error}");
            instance.logs().line("job", &note);
            for job in instance.plan.run.jobs.iter().filter(|job| job.when != When::BeforeSwitch) {
                instance.job_stands(&job.name, LastRun::NoClock, &note);
            }
        }
        schedule
    }

    fn is_stopped(&self) -> bool {
        *self.stopped.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn stop(&self) {
        *self.stopped.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        self.wake.notify_all();
    }

    /// Leaves the jobs on a clock to another server for `how_long` from now; zero takes them back. The caller says it again before the
    /// time is over, so a server that hears nothing any more runs its jobs itself.
    pub fn hold(&self, how_long: Duration) {
        let until = (!how_long.is_zero()).then(|| Instant::now() + how_long);
        *self.held_until.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = until;
    }

    /// Whether another server runs the jobs now.
    #[must_use]
    pub fn is_held(&self) -> bool {
        self.held_until.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some_and(|until| Instant::now() < until)
    }

    /// Pauses every job until `until`; `None` lets them go on. Said again before the time is over, as [`Schedule::hold`] is.
    pub fn pause(&self, until: Option<Instant>) {
        *self.paused_until.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = until;
        self.wake.notify_all();
    }

    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused_until.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some_and(|until| Instant::now() < until)
    }

    fn run(&self, instance: &Arc<Instance>, kill_after: Duration) {
        let cancelled = || self.is_stopped();
        // the jobs after the start wait for the end of a pause: they run once, and are not left out
        while self.is_paused() {
            let stopped = self.stopped.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if *stopped {
                return;
            }
            drop(self.wake.wait_timeout(stopped, Duration::from_millis(500)));
        }
        let results = run_all(instance, &When::AfterStart, kill_after, &cancelled);
        if self.is_stopped() {
            // the version ends: a job that was cut off with it did not fail
            return;
        }
        for result in &results {
            instance.job_stands(&result.name, LastRun::of(result), &result.note);
        }
        if let Some(failed) = results.last().filter(|result| !result.ok()) {
            instance.logs().line("job", &format!("{}: the after-start jobs stop here", failed.name));
            for job in instance.plan.run.jobs.iter().filter(|job| job.when == When::AfterStart).skip(results.len()) {
                instance.job_stands(&job.name, LastRun::NotStarted, &format!("the job {} before it did not end with 0", failed.name));
            }
        }
        let mut next: Vec<(Instant, &Job)> = instance.plan.run.jobs.iter().filter_map(|job| if let When::Every(seconds) = job.when { Some((Instant::now() + Duration::from_secs(seconds), job)) } else { None }).collect();
        loop {
            let Some(at) = (0..next.len()).min_by_key(|at| next[*at].0) else { return };
            let due = next[at].0;
            {
                let mut stopped = self.stopped.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                while !*stopped {
                    let Some(left) = due.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { break };
                    stopped = self.wake.wait_timeout(stopped, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
                }
                if *stopped {
                    return;
                }
            }
            let job = next[at].1;
            if self.is_held() {
                instance.job_stands(&job.name, LastRun::Elsewhere, "");
            } else if instance.state() == State::Unset {
                // Its database is empty or half-made: a copy of it would take the place of a good one.
                instance.job_stands(&job.name, LastRun::NotStarted, "the site is closed until it is set up");
            } else if !self.is_paused() {
                let result = run_job(instance, job, kill_after, &cancelled);
                if self.is_stopped() {
                    return;
                }
                instance.job_stands(&job.name, LastRun::of(&result), &result.note);
            }
            if let When::Every(seconds) = job.when {
                next[at].0 = Instant::now() + Duration::from_secs(seconds);
            }
        }
    }
}

#[cfg(test)]
#[path = "jobs_test.rs"]
mod tests;
