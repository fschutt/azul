//! The disk worker: the one thread that does the work PID 1's main thread must not do (REVIEW28
//! B7-16, X-AR4-26; ARCH28 RF33 stage 2). A call into a dying disk can sleep in the kernel for
//! minutes. The probes, the mounts and the unmounts were bounded one by one, but the ESP's writes
//! (a remount, the files, a flush) ran on the main thread, and with them stopped reaping, the
//! restart of a crashed s3d, the kill of a hung one and the answer to the power button; 240 s
//! later the watchdog stopped being kicked and the node reset, 11 healthy disks and all.
//!
//! The main thread hands a job to the worker and goes on:
//!
//! - [`DiskWorker::submit`] returns a [`Ticket`] the main loop [`Ticket::poll`]s at every pass. The
//!   worker takes one job at a time; while it is busy the next `submit` is refused at once
//!   ([`Refusal::Busy`]) and the loop asks again at its next pass (the work is level-triggered).
//! - [`DiskWorker::ask`] is `submit` and a wait of at most `limit`, feeding the watchdog, for the
//!   steps of the boot, which follow one another. A wait that ends does not stop the job: the
//!   worker stays busy with it, and says what it is busy with ([`DiskWorker::busy_with`]).
//!
//! A job that panics is caught (`util::panics::guard_sync`: init's panic hook re-executes PID 1 for
//! any panic that is not a guarded request's) and its ticket is [`Poll::Lost`]; the worker goes on.
//! A worker that could not start is a worker that refuses every job ([`Refusal::NoThread`]): the
//! node runs without disk work and says so, never panics.
//!
//! The calls inside a job that can hang for good (a probe, a mount, the ESP's remount and flush)
//! are still `sys::run_bounded`'s, keyed by device and mount point: the worker is where the main
//! thread's disk work runs, not a replacement for the bound on each call. What is not bounded - the
//! writes of a file to the ESP's FAT - parks the worker for as long as the disk hangs; the loop says
//! so every minute ([`super::jobs`], X-DELTA-NODE-INIT-9).

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::sys::{Bounded, Refusal};
use crate::initwarn;

/// One job, as the worker thread runs it.
type Job = Box<dyn FnOnce() + Send + 'static>;

/// What the worker is busy with.
#[derive(Debug, Clone, Copy)]
struct Doing {
    what: &'static str,
    since: Instant,
}

/// The disk worker.
pub struct DiskWorker {
    /// The jobs' queue; none when the thread could not start.
    jobs: Option<mpsc::Sender<Job>>,
    /// Some while a job is handed over or running.
    doing: Arc<Mutex<Option<Doing>>>,
}

/// A job handed to the worker: how its answer comes back.
pub struct Ticket<T> {
    what: &'static str,
    since: Instant,
    answer: Receiver<T>,
}

/// Where a [`Ticket`] stands.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll<T> {
    /// The job runs (or waits for the worker).
    Pending,
    /// The job returned this.
    Ready(T),
    /// The job panicked, or the worker is gone: there will be no answer.
    Lost,
}

impl DiskWorker {
    /// Starts the worker thread. When it cannot start, the worker refuses every job and says so once.
    pub fn start() -> DiskWorker {
        let (jobs, queue) = mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new()
            .name("disk-worker".into())
            .spawn(move || {
                while let Ok(job) = queue.recv() {
                    job();
                }
            });
        let doing = Arc::new(Mutex::new(None));
        match spawned {
            Ok(_) => DiskWorker {
                jobs: Some(jobs),
                doing,
            },
            Err(e) => {
                initwarn!("disk worker: no thread ({e}): the node runs without disk work");
                DiskWorker { jobs: None, doing }
            }
        }
    }

    /// Whether the worker has a thread (false: it refuses every job).
    pub fn available(&self) -> bool {
        self.jobs.is_some()
    }

    fn doing(&self) -> std::sync::MutexGuard<'_, Option<Doing>> {
        self.doing.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What the worker is busy with and since when; none when it is free.
    pub fn busy_with(&self) -> Option<(&'static str, Duration)> {
        (*self.doing()).map(|d| (d.what, d.since.elapsed()))
    }

    /// Hands `f` to the worker; `what` names it in the logs. Refused at once when the worker is busy
    /// with an earlier job or has no thread.
    pub fn submit<T: Send + 'static>(
        &self,
        what: &'static str,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Ticket<T>, Refusal> {
        let Some(jobs) = self.jobs.as_ref() else {
            return Err(Refusal::NoThread("the disk worker did not start".into()));
        };
        let since = Instant::now();
        {
            let mut doing = self.doing();
            if doing.is_some() {
                return Err(Refusal::Busy);
            }
            *doing = Some(Doing { what, since });
        }
        let (tx, answer) = mpsc::channel();
        let doing = self.doing.clone();
        let job: Job = Box::new(move || {
            let ran = crate::util::panics::guard_sync(f);
            // free before the answer is sent: whoever reads it may ask for the next job at once
            *doing.lock().unwrap_or_else(|p| p.into_inner()) = None;
            match ran {
                Ok(v) => {
                    let _ = tx.send(v); // the asker may have stopped waiting
                }
                Err(p) => initwarn!("disk worker: {what} panicked: {}", p.0),
            }
        });
        if jobs.send(job).is_err() {
            *self.doing() = None;
            return Err(Refusal::Lost);
        }
        Ok(Ticket {
            what,
            since,
            answer,
        })
    }

    /// [`DiskWorker::submit`] and a wait of at most `limit` for the answer (the watchdog is fed
    /// while the main thread waits). The job goes on when the wait ends.
    pub fn ask<T: Send + 'static>(
        &self,
        what: &'static str,
        limit: Duration,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Bounded<T> {
        match self.submit(what, f) {
            Ok(ticket) => ticket.wait(limit),
            Err(why) => Bounded::Refused(why),
        }
    }
}

impl<T> Ticket<T> {
    /// What the job was named.
    pub fn what(&self) -> &'static str {
        self.what
    }

    /// How long ago the job was handed over.
    pub fn age(&self) -> Duration {
        self.since.elapsed()
    }

    /// The answer if it is there; never waits.
    pub fn poll(&self) -> Poll<T> {
        match self.answer.try_recv() {
            Ok(v) => Poll::Ready(v),
            Err(TryRecvError::Empty) => Poll::Pending,
            Err(TryRecvError::Disconnected) => Poll::Lost,
        }
    }

    /// Waits at most `limit` for the answer, feeding the watchdog about every second.
    pub fn wait(self, limit: Duration) -> Bounded<T> {
        let deadline = Instant::now() + limit;
        loop {
            super::watchdog::alive();
            let left = deadline.saturating_duration_since(Instant::now());
            match self.answer.recv_timeout(left.min(Duration::from_secs(1))) {
                Ok(v) => return Bounded::Done(v),
                Err(RecvTimeoutError::Timeout) if left.is_zero() => return Bounded::TimedOut,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Bounded::Refused(Refusal::Lost),
            }
        }
    }
}

/// init's worker: started on first use.
pub fn worker() -> &'static DiskWorker {
    static WORKER: OnceLock<DiskWorker> = OnceLock::new();
    WORKER.get_or_init(DiskWorker::start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    /// A job that parks until it is released.
    fn parked() -> (mpsc::Sender<()>, impl FnOnce() -> u8 + Send + 'static) {
        let (release, wait) = channel::<()>();
        (release, move || {
            let _ = wait.recv();
            7
        })
    }

    fn within(secs: u64, ticket: &Ticket<u8>) -> Poll<u8> {
        let until = Instant::now() + Duration::from_secs(secs);
        loop {
            match ticket.poll() {
                Poll::Pending if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                other => return other,
            }
        }
    }

    /// The job runs on the worker's thread, not the caller's, and its answer comes back through the
    /// ticket.
    #[test]
    fn a_job_runs_on_the_worker_and_answers() {
        let w = DiskWorker::start();
        let me = std::thread::current().id();
        let t = w
            .submit("whose thread", move || std::thread::current().id() != me)
            .expect("a free worker takes a job");
        assert_eq!(t.what(), "whose thread");
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            match t.poll() {
                Poll::Ready(other_thread) => {
                    assert!(other_thread, "ran on the caller's thread");
                    assert!(w.busy_with().is_none(), "free once its answer is read");
                    return;
                }
                Poll::Pending => std::thread::sleep(Duration::from_millis(5)),
                Poll::Lost => panic!("lost"),
            }
        }
        panic!("no answer");
    }

    /// REVIEW28 X-AR4-26: while one job runs (a hung disk), the next is refused at once - the main
    /// thread never waits behind it - and the first still answers when it returns; then the worker
    /// takes the next. Mutation check, written down and run by hand: queue the second job instead
    /// of refusing it and `submit` blocks no more, but the second answers only after the first.
    #[test]
    fn a_busy_worker_refuses_the_next_job_at_once_and_takes_it_when_free() {
        let w = DiskWorker::start();
        let (release, hang) = parked();
        let first = w.submit("hangs", hang).expect("free");
        let asked = Instant::now();
        for _ in 0..10 {
            assert!(
                matches!(w.submit("another", || 1u8), Err(Refusal::Busy)),
                "refused at once"
            );
        }
        assert!(asked.elapsed() < Duration::from_secs(1), "a refusal waits");
        let (what, _) = w.busy_with().expect("busy");
        assert_eq!(what, "hangs");
        assert_eq!(first.poll(), Poll::Pending);
        release.send(()).unwrap();
        assert_eq!(within(5, &first), Poll::Ready(7));
        let second = w.submit("next", || 9u8).expect("free again");
        assert_eq!(within(5, &second), Poll::Ready(9));
    }

    /// `ask` gives up at its limit and the job goes on: the worker stays busy with it, so a later
    /// ask is refused until the job returns.
    #[test]
    fn ask_gives_up_at_its_limit_and_the_worker_stays_busy_until_the_job_returns() {
        let w = DiskWorker::start();
        let (release, hang) = parked();
        let began = Instant::now();
        assert_eq!(
            w.ask("hangs", Duration::from_millis(100), hang),
            Bounded::TimedOut
        );
        assert!(began.elapsed() < Duration::from_secs(5));
        assert!(matches!(
            w.ask("later", Duration::from_secs(1), || 1u8),
            Bounded::Refused(Refusal::Busy)
        ));
        release.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while w.busy_with().is_some() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            w.ask("after", Duration::from_secs(5), || 3u8),
            Bounded::Done(3)
        );
    }

    /// A job that panics is lost, not fatal: the worker answers the next one.
    #[test]
    fn a_job_that_panics_is_lost_and_the_worker_goes_on() {
        let w = DiskWorker::start();
        let t = w
            .submit("boom", || -> u8 { panic!("a disk job went wrong") })
            .expect("free");
        assert_eq!(within(5, &t), Poll::Lost);
        let until = Instant::now() + Duration::from_secs(5);
        while w.busy_with().is_some() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            w.ask("after", Duration::from_secs(5), || 4u8),
            Bounded::Done(4)
        );
    }

    /// A worker without a thread refuses every job and never panics.
    #[test]
    fn a_worker_without_a_thread_refuses_every_job() {
        let w = DiskWorker {
            jobs: None,
            doing: Arc::default(),
        };
        assert!(matches!(w.submit("x", || 1u8), Err(Refusal::NoThread(_))));
        assert!(matches!(
            w.ask("x", Duration::from_secs(1), || 1u8),
            Bounded::Refused(Refusal::NoThread(_))
        ));
        assert!(w.busy_with().is_none());
        // the main loop does not wait for a first look at the disks that cannot come
        assert!(!w.available());
        assert!(DiskWorker::start().available());
    }
}
