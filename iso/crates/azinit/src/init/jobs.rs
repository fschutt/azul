//! The work init's main loop hands to the disk worker ([`super::worker`]), one job at a time, and
//! how the loop gets the answer back (REVIEW28 B7-16, X-AR4-26; ARCH28 RF33 stage 2).
//!
//! The main loop never opens a disk path itself. When something on a disk is to be done - a
//! release handed over by s3d, a node.toml change, s3d's requests for mounts and formats, the end of
//! a format, the rollback of a crash-looping release - it starts a [`Jobs`] method, which submits
//! the job to the worker, and at its next pass it [`Jobs::poll`]s for the [`Reply`]. A worker that
//! is busy refuses the next job at once; the loop asks again at its next pass, so a disk that hangs
//! stalls the disk work and nothing else: init goes on reaping, restarting, killing a hung s3d and
//! answering the power button.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::format::{Formats, Running};
use super::sys::{Power, Refusal};
use super::worker::{DiskWorker, Poll, Ticket};
use crate::contract::exit::{Bookkeeping, RollbackWhy};
use crate::initwarn;

/// What a job tells the main loop.
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    /// The release `version` s3d handed over: staged in the other slot and loaded for kexec, or why
    /// not.
    Handoff(String, Result<(), String>),
    /// The rollback of a crash-looping or never-healthy release: how to go down, or `None` to stay.
    Rollback(Option<Power>),
    /// The node.toml changes s3d asked for were answered.
    Changes,
    /// An order of the operator to the machine was looked at, or a change that waits for his yes.
    Orders(super::orders::Looked),
    /// s3d's requests for mounts, unmounts and formats were acted on.
    Requests,
    /// A format ended and its disk was mounted (or not).
    Formatted,
    /// A pass of the disk reconcilers was made.
    Reconciled,
    /// The upgrade's bookkeeping after the boot was done: the pending release this boot runs, if
    /// one is (the main loop watches its deadline), nothing pending, or not known because the ESP did
    /// not read (asked again; the node counts as pending meanwhile, X-DELTA-NODE3-5).
    AfterBoot(Bookkeeping),
}

/// How long a job may run before the loop says so, and how often it says so again while the job
/// runs: a worker parked by a disk that hangs is the node's state to tell, not one line at 300 s
/// (X-DELTA-NODE-INIT-9).
const SLOW: Duration = Duration::from_secs(300);
const SLOW_AGAIN: Duration = Duration::from_secs(60);

/// The jobs of the main loop: at most one at a time.
pub struct Jobs {
    worker: &'static DiskWorker,
    /// The job in flight and when its slowness was last said (none: not yet).
    inflight: Option<(Ticket<Reply>, Option<Instant>)>,
    /// How long a job may run before it is said to be slow, and how often it is said again.
    slow: (Duration, Duration),
    /// Formats that ended and still wait for their disk to be mounted and answered.
    formatted: VecDeque<(Running, bool)>,
    /// When the busy worker was last said to be busy.
    busy_said: Option<Instant>,
}

impl Jobs {
    /// The jobs of the loop, on `worker`.
    pub fn new(worker: &'static DiskWorker) -> Jobs {
        Jobs {
            worker,
            inflight: None,
            slow: (SLOW, SLOW_AGAIN),
            formatted: VecDeque::new(),
            busy_said: None,
        }
    }

    /// The jobs of the loop, saying a job slow after `slow` and again every `again` (a test's own).
    #[cfg(test)]
    fn saying_slow_after(worker: &'static DiskWorker, slow: Duration, again: Duration) -> Jobs {
        Jobs {
            slow: (slow, again),
            ..Jobs::new(worker)
        }
    }

    /// What to say about the job in flight if it has run too long and the last word on it is old
    /// enough (the first time it is also the boot status' newest error): the sentence, once per
    /// `again`.
    fn slow_said(&mut self) -> Option<String> {
        let (slow, again) = self.slow;
        let (ticket, said) = self.inflight.as_mut()?;
        if ticket.age() <= slow || said.is_some_and(|t| t.elapsed() < again) {
            return None;
        }
        let first = said.is_none();
        *said = Some(Instant::now());
        let line = format!(
            "disk work: {} has run for {} s (a disk that hangs?); init goes on without it, and the disk work waits for it",
            ticket.what(),
            ticket.age().as_secs()
        );
        if first {
            super::status::note_error(&line);
        }
        Some(line)
    }

    /// Whether no job is in flight: the loop may start one.
    pub fn idle(&self) -> bool {
        self.inflight.is_none()
    }

    /// The answer of the job in flight if it is there. A job that panicked is said and gone.
    pub fn poll(&mut self) -> Option<Reply> {
        let (ticket, _) = self.inflight.as_mut()?;
        match ticket.poll() {
            Poll::Ready(reply) => {
                self.inflight = None;
                Some(reply)
            }
            Poll::Lost => {
                initwarn!("disk work: {} ended without an answer", ticket.what());
                self.inflight = None;
                None
            }
            Poll::Pending => {
                if let Some(line) = self.slow_said() {
                    initwarn!("{line}");
                }
                None
            }
        }
    }

    /// Hands `job` to the worker as `what`; whether it was taken. A refusal is said at most once a
    /// minute (the loop asks again at its next pass).
    fn submit(&mut self, what: &'static str, job: impl FnOnce() -> Reply + Send + 'static) -> bool {
        if self.inflight.is_some() {
            return false;
        }
        match self.worker.submit(what, job) {
            Ok(ticket) => {
                self.inflight = Some((ticket, None));
                true
            }
            Err(why) => {
                if self
                    .busy_said
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
                {
                    self.busy_said = Some(Instant::now());
                    match (why, self.worker.busy_with()) {
                        (Refusal::Busy, Some((doing, for_how_long))) => initwarn!(
                            "disk work: {what} waits, the worker is busy with {doing} for {} s",
                            for_how_long.as_secs()
                        ),
                        (why, _) => initwarn!("disk work: {what} was not started: {why}"),
                    }
                }
                false
            }
        }
    }

    /// The release s3d handed over: check it again, stage it in the other slot and load it for
    /// kexec (`stage_and_load`).
    pub fn handoff(&mut self, version: String, keys: Vec<String>) -> bool {
        self.submit("the hand-over of a release", move || {
            let done = super::upgrade::stage_and_load(&version, &keys);
            Reply::Handoff(version, done)
        })
    }

    /// The rollback of a release that crash-loops or that, pending, never served for its soak.
    pub fn rollback(&mut self, reason: RollbackWhy) -> bool {
        self.submit("the rollback of a release", move || {
            Reply::Rollback(super::upgrade::crash_loop_rollback(reason))
        })
    }

    /// The node.toml changes s3d asked for, answered.
    pub fn changes(&mut self, source: Option<super::config::Source>) -> bool {
        self.submit("node.toml changes", move || {
            super::config::answer_node_toml_changes(source);
            Reply::Changes
        })
    }

    /// The next order of the operator to the machine, or a change that waits for his yes ([`super::orders`]).
    pub fn orders(&mut self, source: Option<super::config::Source>) -> bool {
        self.submit("the operator's orders", move || {
            Reply::Orders(super::orders::look_after(source))
        })
    }

    /// s3d's requests for mounts, unmounts and formats.
    pub fn requests(&mut self, uid: u32, formats: Formats) -> bool {
        self.submit("s3d's disk requests", move || {
            super::disks::handle_requests(uid, &formats);
            Reply::Requests
        })
    }

    /// The upgrade's bookkeeping, asked for at the loop's first pass
    /// ([`crate::contract::exit::Upgrade`]): the other slot's `pending` promotion or the rollback it
    /// shows, the leftovers of the last hand-over ([`super::upgrade::after_boot`]).
    pub fn after_boot(&mut self) -> bool {
        self.submit("the upgrade's bookkeeping", move || {
            Reply::AfterBoot(super::upgrade::after_boot())
        })
    }

    /// A pass of the disk reconcilers (a metadata SSD or a data disk that enumerated late, the log
    /// ring back on a disk): they say when one is due ([`super::disk_reconcile::DiskReconcilers::due`]).
    pub fn reconcile(&mut self, recs: super::disk_reconcile::DiskReconcilers) -> bool {
        self.submit("the disk reconcilers", move || {
            recs.pass(Instant::now());
            Reply::Reconciled
        })
    }

    /// A format ended (`success`: mkfs exited 0): its disk is to be mounted and answered.
    pub fn format_ended(&mut self, format: Running, success: bool) {
        self.formatted.push_back((format, success));
    }

    /// Starts the mount and the answer of the oldest format that ended and waits for them. A busy
    /// worker leaves it waiting for the next pass.
    pub fn format_done(&mut self, uid: u32) -> bool {
        if self.inflight.is_some() || self.worker.busy_with().is_some() {
            return false;
        }
        let Some((format, success)) = self.formatted.pop_front() else {
            return false;
        };
        self.submit("the end of a format", move || {
            Formats::finish(format, success, uid);
            Reply::Formatted
        })
    }

    /// Whether a format that ended still waits for its disk.
    pub fn formats_waiting(&self) -> bool {
        !self.formatted.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worker() -> &'static DiskWorker {
        // a worker of the test's own, leaked: Jobs holds it for the life of the loop
        Box::leak(Box::new(DiskWorker::start()))
    }

    fn until<T>(mut f: impl FnMut() -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(v) = f() {
                return v;
            }
            assert!(Instant::now() < end, "no answer");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// One job at a time: while one is in flight a second is not started, and when its answer has
    /// been read the loop may start the next.
    #[test]
    fn one_job_at_a_time_and_the_next_when_the_answer_is_read() {
        let mut jobs = Jobs::new(worker());
        assert!(jobs.idle());
        assert!(jobs.submit("first", || Reply::Changes));
        assert!(!jobs.idle());
        assert!(!jobs.submit("second", || Reply::Requests), "one in flight");
        assert_eq!(until(|| jobs.poll()), Reply::Changes);
        assert!(jobs.idle());
        assert!(jobs.submit("second", || Reply::Requests));
        assert_eq!(until(|| jobs.poll()), Reply::Requests);
    }

    /// A job that hangs does not stall the loop: `poll` answers at once with nothing, and the next
    /// job is refused at once, however often the loop asks. When the job returns, its answer comes.
    #[test]
    fn a_job_that_hangs_costs_the_loop_nothing() {
        let w = worker();
        let mut jobs = Jobs::new(w);
        let (release, hang) = std::sync::mpsc::channel::<()>();
        assert!(jobs.submit("hangs", move || {
            let _ = hang.recv();
            Reply::Changes
        }));
        let began = Instant::now();
        for _ in 0..50 {
            assert_eq!(jobs.poll(), None);
            assert!(!jobs.submit("never", || Reply::Requests));
        }
        assert!(began.elapsed() < Duration::from_secs(1), "the loop waited");
        release.send(()).unwrap();
        assert_eq!(until(|| jobs.poll()), Reply::Changes);
    }

    /// X-DELTA-NODE-INIT-9: a worker parked by a disk that hangs said so once, at 300 s, and then
    /// never again - nothing in the boot status or the log said the rollback, the hand-over and the
    /// reconcilers were waiting. The loop says it when the job has run too long, puts it in the boot
    /// status the first time, and says it again at every interval while the job runs; a job that
    /// ends stops it. (The times are the test's own; the loop's are 300 s and 60 s.)
    #[test]
    fn x_delta_node_init_9_a_parked_worker_is_said_again_at_every_interval() {
        let mut jobs = Jobs::saying_slow_after(
            worker(),
            Duration::from_millis(60),
            Duration::from_millis(80),
        );
        assert_eq!(jobs.slow_said(), None, "no job, nothing to say");
        let (release, hang) = std::sync::mpsc::channel::<()>();
        assert!(jobs.submit("the ESP's remount", move || {
            let _ = hang.recv();
            Reply::Changes
        }));
        assert_eq!(jobs.slow_said(), None, "not yet slow");
        std::thread::sleep(Duration::from_millis(100));
        let first = jobs.slow_said().expect("slow: said");
        assert!(
            first.contains("the ESP's remount") && first.contains("has run for"),
            "{first}"
        );
        assert_eq!(jobs.slow_said(), None, "once per interval");
        std::thread::sleep(Duration::from_millis(100));
        let again = jobs.slow_said().expect("the job still runs: said again");
        assert!(again.contains("the ESP's remount"), "{again}");
        std::thread::sleep(Duration::from_millis(100));
        assert!(jobs.slow_said().is_some(), "and again");
        // the job ends: nothing more to say, and the next job starts its own count
        release.send(()).unwrap();
        assert_eq!(until(|| jobs.poll()), Reply::Changes);
        assert_eq!(jobs.slow_said(), None);
    }

    /// A job that panics is said and gone: the loop is idle again.
    #[test]
    fn a_job_that_panics_leaves_the_loop_idle() {
        let mut jobs = Jobs::new(worker());
        assert!(jobs.submit("boom", || -> Reply { panic!("a job went wrong") }));
        until(|| {
            jobs.poll();
            jobs.idle().then_some(())
        });
        let w = jobs.worker;
        let end = Instant::now() + Duration::from_secs(5);
        while w.busy_with().is_some() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(jobs.submit("after", || Reply::Changes));
    }
}
