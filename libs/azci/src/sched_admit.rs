//! Whether a job may start now, and how large the host's pool of tokens is. RAM is the hard ceiling and CPU is elastic.
//!
//! - The peak RSS of a step is predicted from keyed EWMA statistics ([`Stats`]): by the full key, else by the command and the
//!   toolchain, else by the phase's default. The p95 is the mean plus 1.645 standard deviations, never under the largest peak
//!   seen of the key.
//! - [`admit`]: the used memory plus the predicted p95 stays under the share of the memory set in `[sched] mem_percent`, at most
//!   `max_link_jobs` jobs link at once, and nothing starts while the memory stalls.
//! - [`Aimd`]: the pool grows by one token's worth when the CPU waits little and the host steals little, and shrinks by a quarter
//!   when the CPU or the I/O stall or the host steals.
//! - [`pick`]: among the jobs that may start, the one that fits the running mix: a short job first, an I/O job while the CPU
//!   is full, a parallel job while it is not.
//!
//! The statistics are of this node only and never leave it (rule R4).

use std::collections::BTreeMap;

use crate::{sched::Config, sched_psi::Pressure, sched_tag::Phase};

/// What a step is keyed by. Hashes, never text: the job of a repository, the command ([`crate::sched_tag::command_key`]), the
/// state of the caches (0 cold, 1 partly warm, 2 warm) and the toolchain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub repo_job: u64,
    pub step_cmd: u64,
    pub cache_bucket: u8,
    pub toolchain: u64,
}

/// An exponentially weighted mean and variance, and the largest value seen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ewma {
    pub n: u32,
    pub mean: f64,
    pub var: f64,
    pub max: f64,
}

impl Ewma {
    /// The weight of a new value.
    pub const ALPHA: f64 = 0.3;

    pub fn update(&mut self, x: f64) {
        if self.n == 0 {
            self.mean = x;
            self.var = 0.0;
        } else {
            // the incremental form of the weighted variance (Finch 2009)
            let diff = x - self.mean;
            let step = Self::ALPHA * diff;
            self.mean += step;
            self.var = (1.0 - Self::ALPHA) * (self.var + diff * step);
        }
        self.max = self.max.max(x);
        self.n = self.n.saturating_add(1);
    }

    /// The 95th percentile under a normal shape, not under the largest value seen.
    pub fn p95(&self) -> f64 {
        (self.mean + 1.645 * self.var.max(0.0).sqrt()).max(self.max)
    }
}

/// The peak RSS a step of a phase reaches when nothing is known of it, in KiB: what a rustc of a mid-sized crate and a link of
/// a mid-sized binary take (the knee replay replaces these numbers with measured ones).
pub fn default_rss_kb(phase: Phase) -> u64 {
    match phase {
        Phase::IoWait => 256 * 1024,
        Phase::SerialCpu => 768 * 1024,
        Phase::ParallelCpu => 1536 * 1024,
        Phase::LinkMemHeavy => 3 * 1024 * 1024,
    }
}

/// The statistics of a node: by the full key, and by the command and the toolchain for a key never seen.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    by_key: BTreeMap<Key, Ewma>,
    by_command: BTreeMap<(u64, u64), Ewma>,
}

/// How many values a statistic needs before it is trusted over the next one down.
const TRUSTED_AFTER: u32 = 3;

impl Stats {
    /// Records the peak RSS of a step that ended. `cpu_ms` and `steal_percent` are kept out on purpose: the wall time of a loaded
    /// host is no measure of the step; a later version learns CPU seconds less the steal share.
    pub fn record(&mut self, key: Key, peak_rss_kb: u64) {
        self.by_key.entry(key).or_default().update(peak_rss_kb as f64);
        self.by_command.entry((key.step_cmd, key.toolchain)).or_default().update(peak_rss_kb as f64);
    }

    /// The predicted p95 of the peak RSS of a step, in KiB.
    pub fn predict_rss_kb(&self, key: &Key, phase: Phase) -> u64 {
        let trusted = |e: &&Ewma| e.n >= TRUSTED_AFTER;
        let found = self
            .by_key
            .get(key)
            .filter(trusted)
            .or_else(|| self.by_command.get(&(key.step_cmd, key.toolchain)).filter(trusted))
            .or_else(|| self.by_key.get(key))
            .or_else(|| self.by_command.get(&(key.step_cmd, key.toolchain)));
        match found {
            // one or two values: not under the default of the phase
            Some(e) if e.n < TRUSTED_AFTER => (e.p95() as u64).max(default_rss_kb(phase)),
            Some(e) => e.p95() as u64,
            None => default_rss_kb(phase),
        }
    }
}

/// The state of the host the admission looks at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Host {
    pub mem_total_kb: u64,
    pub mem_used_kb: u64,
    pub links_running: u32,
    /// Memory pressure, `full avg10`, percent.
    pub mem_full_avg10: f32,
}

impl Host {
    pub fn of(pressure: &Pressure, links_running: u32) -> Option<Host> {
        let mem = pressure.mem?;
        Some(Host {
            mem_total_kb: mem.total_kb,
            mem_used_kb: mem.used_kb(),
            links_running,
            mem_full_avg10: pressure.memory.and_then(|m| m.full_avg10).unwrap_or(0.0),
        })
    }
}

/// The answer of the admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    Yes,
    /// The memory would pass the ceiling: what the job needs and the room left, in KiB.
    NoMemory { need_kb: u64, room_kb: u64 },
    /// Enough jobs link already.
    NoLinkSlot,
    /// The memory stalls: nothing starts until it eases.
    MemoryStalls,
}

/// Whether a job whose predicted peak is `need_kb` and whose first phase is `phase` may start on `host`.
pub fn admit(host: &Host, need_kb: u64, phase: Phase, config: &Config) -> Admit {
    if host.mem_full_avg10 * 10.0 > config.mem_full_stop_tenths as f32 {
        return Admit::MemoryStalls;
    }
    if phase == Phase::LinkMemHeavy && host.links_running >= config.link_jobs(host.mem_total_kb) {
        return Admit::NoLinkSlot;
    }
    let ceiling = host.mem_total_kb / 100 * u64::from(config.mem_percent);
    let room = ceiling.saturating_sub(host.mem_used_kb);
    if need_kb > room {
        return Admit::NoMemory { need_kb, room_kb: room };
    }
    Admit::Yes
}

/// What the controller decided for the next period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Grow,
    Hold,
    Shrink,
    /// The memory stalls hard: the newest job is suspended (its pages go to swap), the pool shrinks.
    Suspend,
}

/// Additive increase, multiplicative decrease of the pool, in thousandths of the cores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aimd {
    pub cap_milli: u32,
}

impl Aimd {
    pub fn new(config: &Config) -> Aimd {
        Aimd { cap_milli: config.cap_start_milli }
    }

    /// One period. `cores`: the logical cores, so that a step is one token's worth. Without PSI the pool stays where it is.
    pub fn step(&mut self, pressure: &Pressure, cores: u32, config: &Config) -> Move {
        let Some(cpu) = pressure.cpu else { return Move::Hold };
        let steal = pressure.steal_percent.unwrap_or(0.0);
        let io = pressure.io.map_or(0.0, |p| p.some_avg10);
        let mem_full = pressure.memory.and_then(|m| m.full_avg10).unwrap_or(0.0);
        let one_token = (1000 / cores.max(1)).max(1);
        let decision = if mem_full * 10.0 > config.mem_full_suspend_tenths as f32 {
            Move::Suspend
        } else if cpu.some_avg10 > config.cpu_shrink_above as f32
            || io > config.io_shrink_above as f32
            || steal > config.steal_shrink_above as f32
            || mem_full * 10.0 > config.mem_full_stop_tenths as f32
        {
            Move::Shrink
        } else if cpu.some_avg10 < config.cpu_grow_below as f32 && steal <= config.steal_shrink_above as f32 / 2.0 {
            Move::Grow
        } else {
            Move::Hold
        };
        self.cap_milli = match decision {
            Move::Grow => self.cap_milli.saturating_add(one_token),
            Move::Shrink | Move::Suspend => self.cap_milli / 4 * 3,
            Move::Hold => self.cap_milli,
        }
        .clamp(config.cap_min_milli, config.cap_max_milli);
        decision
    }
}

/// A job that waits, as the picker sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub phase: Phase,
    /// The predicted wall time p50, in seconds.
    pub wall_p50_s: u64,
    pub need_kb: u64,
}

/// A job under this many seconds goes first: the fast lane.
pub const SHORT_S: u64 = 60;

/// The job to start among those that `admit` let through: the shortest of the fast lane, else the one whose phase fits the CPU
/// pressure (I/O while the CPU waits, parallel while it does not), the shorter on a tie.
pub fn pick(candidates: &[Candidate], cpu_some_avg10: f32, config: &Config) -> Option<usize> {
    let short = candidates.iter().enumerate().filter(|(_, c)| c.wall_p50_s < SHORT_S).min_by_key(|(_, c)| c.wall_p50_s);
    if let Some((at, _)) = short {
        return Some(at);
    }
    let busy = cpu_some_avg10 >= config.cpu_grow_below as f32;
    let score = |c: &Candidate| -> u8 {
        match (busy, c.phase) {
            (true, Phase::IoWait) | (false, Phase::ParallelCpu) => 0,
            (_, Phase::SerialCpu) => 1,
            (true, Phase::ParallelCpu) | (false, Phase::IoWait) => 2,
            (_, Phase::LinkMemHeavy) => 3,
        }
    };
    candidates.iter().enumerate().min_by_key(|(_, c)| (score(*c), c.wall_p50_s)).map(|(at, _)| at)
}

#[cfg(test)]
#[path = "sched_admit_test.rs"]
mod tests;
