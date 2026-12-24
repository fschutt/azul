//! The threads that answer connections: a thread that has answered one waits a while for the next, so a new connection does not
//! start a thread of its own each time. There are as many threads as connections at the same moment (a connection that is kept open
//! holds its thread), and the cap of connections bounds them; a thread that waited `idle` for nothing ends.

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use azlin_contain::Wall;

/// The work of one connection.
pub type Job = Box<dyn FnOnce() + Send + 'static>;

/// The seconds a thread waits for the next connection before it ends.
pub const IDLE_SECONDS: u64 = 10;

/// A pool of threads that grows with the connections and shrinks when they stop.
#[derive(Debug)]
pub struct Pool {
    state: Mutex<State>,
    ready: Condvar,
    idle: Duration,
    name: String,
}

#[derive(Default)]
struct State {
    jobs: VecDeque<Job>,
    /// The threads that wait for a job.
    waiting: usize,
    /// The threads that live.
    threads: usize,
}

impl std::fmt::Debug for State {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("State").field("jobs", &self.jobs.len()).field("waiting", &self.waiting).field("threads", &self.threads).finish()
    }
}

impl Pool {
    /// A pool whose threads are called `name` and end after `idle` without a job.
    #[must_use]
    pub fn new(name: &str, idle: Duration) -> Arc<Pool> {
        Arc::new(Pool { state: Mutex::new(State::default()), ready: Condvar::new(), idle, name: name.to_string() })
    }

    /// Runs `job` on a thread that waits for one, or on a new thread when none waits.
    ///
    /// # Errors
    ///
    /// The error of the system when a new thread cannot be started (the job is dropped).
    pub fn run(self: &Arc<Self>, job: Job) -> std::io::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        // A job is queued only when a waiting thread is there for it: every queued job has its own waiting thread.
        if state.waiting > state.jobs.len() {
            state.jobs.push_back(job);
            drop(state);
            self.ready.notify_one();
            return Ok(());
        }
        state.threads += 1;
        drop(state);
        let pool = Arc::clone(self);
        thread::Builder::new().name(self.name.clone()).spawn(move || pool.work(job)).map(drop).inspect_err(|_| {
            self.state.lock().unwrap_or_else(PoisonError::into_inner).threads -= 1;
        })
    }

    /// The threads that live, and those of them that wait.
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (state.threads, state.waiting)
    }

    /// A job that panics is lost, and its thread does the next one.
    fn work(&self, first: Job) {
        let wall = Wall::new();
        let hold = |job: Job| crate::fault::hold(&wall, format_args!("one work of {}", self.name), job);
        hold(first);
        loop {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.waiting += 1;
            let deadline = Instant::now() + self.idle;
            // A thread ends only when no job is queued: a queued job always finds the thread it was queued for.
            let job = loop {
                if let Some(job) = state.jobs.pop_front() {
                    break Some(job);
                }
                let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { break None };
                state = self.ready.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
            };
            state.waiting -= 1;
            if job.is_none() {
                state.threads -= 1;
            }
            drop(state);
            match job {
                Some(job) => hold(job),
                None => return,
            }
        }
    }
}

#[cfg(test)]
#[path = "pool_test.rs"]
mod tests;
