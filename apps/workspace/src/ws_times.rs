//! The state of the Time screen of the runners (`ws_times_ui`): what the jobs cost in time, which got slower, and the time of each repository by
//! the week. The numbers are the sums azci keeps on this computer, which has those of every machine of its network ([`azci::stats`]).

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use azci::{job::Store, stats_cmd};
use azworkspace_core::{
    site_numbers::tally::{
        book::Book,
        cell::{day_of, hour_of, Cell, Key, ServerId, Span},
        jobs::{self, End, Ended, Jobs, Name, Which},
    },
    words::Words,
};

use crate::{
    screen::{self, Facts},
    ws_monitor::Export,
};

/// The times that can be chosen, in days.
pub(crate) static RANGES: [u32; 4] = [7, 30, 90, 365];
/// The sums are read again after this many seconds while the screen is open.
const LOOK_EVERY: u64 = 60;

pub(crate) trait TimesBackend: Send + Sync {
    /// Whether the numbers are invented.
    fn is_sample(&self) -> bool;
    /// The jobs of the last `days` days.
    fn jobs(&self, days: u32) -> Result<Jobs, Words>;
}

/// The store of azci on this computer; none without a home folder.
pub(crate) struct AzciTimes(pub(crate) Option<PathBuf>);

impl TimesBackend for AzciTimes {
    fn is_sample(&self) -> bool {
        false
    }

    fn jobs(&self, days: u32) -> Result<Jobs, Words> {
        let failed = |why: &str| Words::new("azworkspace-times-failed").arg("why", why);
        let root = self.0.clone().ok_or_else(|| failed("AZCI_HOME"))?;
        // The store is only read: opening it would make its folders.
        stats_cmd::jobs(&Store { root }, &Which::default(), days, azul_appkit::update::unix_now()).map_err(|why| failed(&why))
    }
}

/// Jobs that are made up.
pub(crate) struct SampleTimes(pub(crate) u64);

impl TimesBackend for SampleTimes {
    fn is_sample(&self) -> bool {
        true
    }

    fn jobs(&self, days: u32) -> Result<Jobs, Words> {
        Ok(sample(days, self.0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimesAct {
    /// Shows the last days, this many.
    Range(u32),
    Look,
    Export,
}

#[derive(Clone, Debug)]
pub(crate) struct TimesUi {
    pub(crate) days: u32,
    seen: BTreeMap<u32, Jobs>,
    asked: BTreeMap<u32, u64>,
    pub(crate) problem: Option<Words>,
}

impl Default for TimesUi {
    fn default() -> TimesUi {
        TimesUi { days: 30, seen: BTreeMap::new(), asked: BTreeMap::new(), problem: None }
    }
}

/// What the screen asks of the window beyond the commands every screen has.
pub(crate) enum Out {
    Job { busy: &'static str, job: Job },
}

pub(crate) type Cmd = screen::Cmd<(), Out>;

/// Reading the sums on a worker.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn TimesBackend>,
    days: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct Answer {
    days: u32,
    result: Result<Jobs, Words>,
}

pub(crate) fn run(job: Job) -> Answer {
    Answer { days: job.days, result: job.backend.jobs(job.days) }
}

impl TimesUi {
    pub(crate) fn shown(&self) -> Option<&Jobs> {
        self.seen.get(&self.days)
    }

    fn is_due(&self, now: u64) -> bool {
        self.asked.get(&self.days).is_none_or(|at| now.saturating_sub(*at) >= LOOK_EVERY)
    }

    /// The jobs as a file.
    pub(crate) fn export(&self) -> Option<Export> {
        Some(Export { title: "azworkspace-graphs-export-csv", text: self.shown()?.csv(), file: format!("jobs-{}d.csv", self.days), note: None })
    }
}

/// Whether the sums that are shown are old, and nothing else is going on.
pub(crate) fn due(st: &TimesUi, f: &Facts<'_>) -> bool {
    f.shown && f.calm && st.is_due(f.now)
}

pub(crate) fn update(st: &mut TimesUi, f: &Facts<'_>, act: TimesAct) -> Vec<Cmd> {
    if let TimesAct::Range(days) = act {
        if RANGES.contains(&days) {
            st.days = days;
        }
    }
    let is_asked = act == TimesAct::Look || matches!(act, TimesAct::Range(_)) && st.is_due(f.now);
    if !is_asked {
        return Vec::new();
    }
    st.asked.insert(st.days, f.now);
    vec![Cmd::Out(Out::Job { busy: "azworkspace-busy-times", job: Job { backend: f.backends.times.clone(), days: st.days } })]
}

/// Takes an answer. A failure leaves the last numbers, with the reason over them.
pub(crate) fn apply(st: &mut TimesUi, answer: Answer) {
    match answer.result {
        Ok(jobs) => {
            st.problem = None;
            st.seen.insert(answer.days, jobs);
        }
        Err(words) => st.problem = Some(words),
    }
}

/// Two repositories on three machines, for the pictures and the tests. The tests of the shop got slower six days ago.
pub(crate) fn sample(days: u32, now: u64) -> Jobs {
    let now = hour_of(now);
    let mut book = Book::default();
    let machines = [ServerId([1; 8]), ServerId([2; 8]), ServerId([3; 8])];
    for (at, (id, name)) in machines.iter().zip(["build-1", "build-2", "mac-mini"]).enumerate() {
        book.name(*id, 1 + at as u64, name);
    }
    // Repository, file, job, machine, runs of a working day, minutes, processors.
    let jobs: [(&str, &str, &str, usize, u64, u64, u64); 7] = [
        ("acme/shop", "ci.yml", "test", 0, 9, 11, 6),
        ("acme/shop", "ci.yml", "build", 1, 9, 7, 7),
        ("acme/shop", "ci.yml", "lint", 0, 9, 1, 1),
        ("acme/shop", "nightly.yml", "e2e", 1, 1, 48, 3),
        ("acme/shop", "release.yml", "sign-mac", 2, 1, 6, 1),
        ("acme/site", "ci.yml", "build", 1, 4, 3, 4),
        ("acme/site", "ci.yml", "links", 0, 4, 2, 1),
    ];
    for back in 0..days.max(jobs::NEW_DAYS + jobs::OLD_DAYS) {
        let day = day_of(now).saturating_sub(back * 24);
        // 1 January 1970 was a Thursday: 2 and 3 are the days without work.
        let is_free = matches!((day / 24) % 7, 2 | 3);
        for (at, (repository, file, job, machine, runs, minutes, cores)) in jobs.iter().enumerate() {
            let runs = if is_free { u64::from(*file == "nightly.yml") } else { *runs };
            let mut cell = Cell::default();
            for run in 0..runs {
                let chance = (u64::from(day) / 24 * 31 + run * 17 + at as u64 * 7) % 23;
                let slow = if *job == "test" && back < 6 { 13 } else { 10 };
                let run_ms = minutes * 6_000 * slow * (89 + chance) / 100;
                let end = if chance == 5 { End::Failed } else { End::Passed };
                jobs::begin(&mut cell);
                jobs::end(&mut cell, &Ended { end, run_ms, wait_ms: Some(chance * chance * 120), cpu_ms: Some(run_ms * cores * 8 / 10), peak_bytes: Some((minutes + 3) << 28), cache_hits: 6 + chance % 3, cache_asks: 8 });
            }
            if runs > 0 {
                let subject = Name { repository: (*repository).to_string(), file: (*file).to_string(), job: (*job).to_string() }.subject();
                book.join(&Key { start: day, span: Span::Day, server: machines[*machine], subject }, &cell, 1);
            }
        }
    }
    Jobs::of(&book, &Which::default(), days, now)
}

#[cfg(test)]
#[path = "ws_times_test.rs"]
mod ws_times_test;
