//! The threads for what has to wait: a statement at the database, a name that is looked up, a call, a mail. There are at most so many for the
//! proxy and for one site, and a queue with an end for each site; the sites take turns, so one that floods the line slows itself.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use crate::pool::{Job, Pool, IDLE_SECONDS};

/// How much runs and waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Most {
    /// The jobs that run at the same moment.
    pub running: usize,
    /// The ones of one site among them.
    pub of_site: usize,
    /// The ones of a site that wait.
    pub waiting: usize,
}

impl Default for Most {
    fn default() -> Most {
        Most { running: 128, of_site: 48, waiting: 512 }
    }
}

#[derive(Default)]
struct OfSite {
    running: usize,
    waiting: VecDeque<Job>,
}

#[derive(Default)]
struct State {
    running: usize,
    sites: BTreeMap<Arc<str>, OfSite>,
    /// The site that started a waiting job last.
    turn: Option<Arc<str>>,
}

/// The threads of one proxy.
pub struct Jobs {
    state: Mutex<State>,
    pool: Arc<Pool>,
    most: Most,
}

/// One job that runs; its place is free when it is dropped, also when the job panics.
struct Running {
    jobs: Arc<Jobs>,
    site: Arc<str>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut state = self.jobs.state();
        state.running = state.running.saturating_sub(1);
        if let Some(site) = state.sites.get_mut(&self.site) {
            site.running = site.running.saturating_sub(1);
            if site.running == 0 && site.waiting.is_empty() {
                state.sites.remove(&self.site);
            }
        }
        let next = self.jobs.next(&mut state);
        drop(state);
        for (site, job) in next {
            self.jobs.start(site, job);
        }
    }
}

impl Jobs {
    #[must_use]
    pub fn new(most: Most) -> Arc<Jobs> {
        Arc::new(Jobs { state: Mutex::default(), pool: Pool::new("azl-line-job", Duration::from_secs(IDLE_SECONDS)), most })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `job` when there is a place, or later. `false`: too many of this site wait, and the job was dropped.
    pub fn run(self: &Arc<Self>, site: &Arc<str>, job: Job) -> bool {
        let mut state = self.state();
        let free = state.running < self.most.running;
        let of_site = state.sites.entry(Arc::clone(site)).or_default();
        if !free || of_site.running >= self.most.of_site {
            if of_site.waiting.len() >= self.most.waiting {
                return false;
            }
            of_site.waiting.push_back(job);
            return true;
        }
        of_site.running += 1;
        state.running += 1;
        drop(state);
        self.start(Arc::clone(site), job);
        true
    }

    /// The jobs that have a place now, taken out of the queues, one site after the other.
    fn next(&self, state: &mut State) -> Vec<(Arc<str>, Job)> {
        use std::ops::Bound::{Excluded, Unbounded};
        let mut out = Vec::new();
        while state.running < self.most.running {
            let can = |(_, site): &(&Arc<str>, &OfSite)| !site.waiting.is_empty() && site.running < self.most.of_site;
            let after = state.turn.as_ref().and_then(|turn| state.sites.range::<Arc<str>, _>((Excluded(turn), Unbounded)).find(can));
            let Some(name) = after.or_else(|| state.sites.iter().find(can)).map(|(name, _)| Arc::clone(name)) else { break };
            let Some(job) = state.sites.get_mut(&name).and_then(|site| {
                site.running += 1;
                site.waiting.pop_front()
            }) else {
                break;
            };
            state.running += 1;
            state.turn = Some(Arc::clone(&name));
            out.push((name, job));
        }
        out
    }

    fn start(self: &Arc<Self>, site: Arc<str>, job: Job) {
        let running = Running { jobs: Arc::clone(self), site };
        // Without a thread the job is dropped, and with it its place and whoever waits for its answer is told.
        let _ = self.pool.run(Box::new(move || {
            let _running = running;
            job();
        }));
    }

    /// The jobs that run now.
    #[must_use]
    pub fn running(&self) -> usize {
        self.state().running
    }
}

#[cfg(test)]
#[path = "jobs_test.rs"]
mod tests;
