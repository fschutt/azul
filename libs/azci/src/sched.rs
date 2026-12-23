//! The research scheduler of a node: CPU as an elastic pool, RAM as the hard ceiling. Off by default.
//!
//! Four parts, each a module of its own and each without state outside the value that owns it:
//! - [`crate::sched_jobserver`]: one GNU make jobserver for the whole host (a named FIFO). Cargo and rustc of every job draw their
//!   tokens from it, so a token one job gives back serves another job at once. The pool grows and shrinks while jobs run.
//! - [`crate::sched_tag`]: the phase of a process from its program and flags at the moment it is spawned (the WASIX spawn
//!   boundary, the rustc wrapper), and an EMA of the runnable threads of a guest for the processes the tag cannot place.
//! - [`crate::sched_psi`]: the pressure of the host: `/proc/pressure/{cpu,io,memory}`, the steal time of `/proc/stat`, the free
//!   memory of `/proc/meminfo`.
//! - [`crate::sched_admit`]: keyed EWMA statistics of the peak RSS of a step, the admission rule and the AIMD controller of the
//!   size of the pool.
//!
//! Everything is behind one switch, `[sched] on`, in the `ci.toml` of the machine's AzCI folder. A repository cannot switch it
//! on: how a host shares its cores is the decision of the person at the host. With the switch off nothing of this runs and the
//! node keeps its fixed slots (`plan::slots_here`). The statistics stay on the node (rule R4: nothing leaves the machine).
//! Research of 2026-12-19, see DESIGN.md of the session.

use std::{fs, path::Path};

use crate::{
    sched_admit::{Aimd, Move},
    sched_jobserver::{tokens_for, HostJobserver},
    sched_psi::{HostSampler, Source},
};

/// The variable through which `ci run` hands the host's pool to the `azci job` processes it starts: `fifo:PATH`. A job reads it
/// only when the machine's `[sched] on` is set ([`jobserver_for_job`]).
pub const JOBSERVER_VARIABLE: &str = "AZCI_JOBSERVER";

/// The settings of `[sched]`. Every number is an integer, so that the TOML stays plain; a value out of range is brought into
/// it and told on stderr.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// The one switch. Off by default.
    pub on: bool,
    /// The size of the token pool as thousandths of the logical cores: where it starts, its floor and its ceiling.
    pub cap_start_milli: u32,
    pub cap_min_milli: u32,
    pub cap_max_milli: u32,
    /// The share of the memory that the used RSS plus the predicted p95 of a new job may reach, in percent.
    pub mem_percent: u32,
    /// How many jobs in the link phase may run at once; 0: one up to 16 GiB of memory, else two.
    pub max_link_jobs: u32,
    /// The time constant of the EMA of the runnable threads, in milliseconds.
    pub ema_ms: u32,
    /// How often the host is sampled, in milliseconds.
    pub sample_ms: u32,
    /// CPU pressure (`some avg10`, percent) under which the pool grows, and over which it shrinks.
    pub cpu_grow_below: u32,
    pub cpu_shrink_above: u32,
    /// I/O pressure (`some avg10`, percent) over which the pool shrinks.
    pub io_shrink_above: u32,
    /// Steal time of the virtual machine (percent of all CPU time) over which the pool shrinks.
    pub steal_shrink_above: u32,
    /// Memory pressure (`full avg10`, tenths of a percent) over which no job is admitted, and over which the newest job is
    /// suspended (to swap, by the kernel).
    pub mem_full_stop_tenths: u32,
    pub mem_full_suspend_tenths: u32,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            on: false,
            cap_start_milli: 1000,
            cap_min_milli: 1000,
            cap_max_milli: 2000,
            mem_percent: 80,
            max_link_jobs: 0,
            ema_ms: 300,
            sample_ms: 500,
            cpu_grow_below: 20,
            cpu_shrink_above: 60,
            io_shrink_above: 40,
            steal_shrink_above: 10,
            mem_full_stop_tenths: 10,
            mem_full_suspend_tenths: 50,
        }
    }
}

impl Config {
    /// Applies the `[sched]` table of a file over what is set. A file that is no TOML is told and left alone.
    pub fn apply(&mut self, text: &str, name: &str) {
        let table: toml::Table = match text.parse() {
            Ok(table) => table,
            Err(why) => {
                eprintln!("AzCI: {name}: {why}");
                return;
            }
        };
        let Some(sched) = table.get("sched").and_then(toml::Value::as_table) else { return };
        if let Some(on) = sched.get("on").and_then(toml::Value::as_bool) {
            self.on = on;
        }
        let number = |key: &str, least: u32, most: u32, into: &mut u32| {
            let Some(value) = sched.get(key).and_then(toml::Value::as_integer) else { return };
            let wanted = u32::try_from(value.max(0)).unwrap_or(u32::MAX);
            let capped = wanted.clamp(least, most);
            if capped != wanted || value < 0 {
                eprintln!("AzCI: {name}: [sched] {key} = {value} is out of range, using {capped}");
            }
            *into = capped;
        };
        number("cap_start_milli", 250, 8000, &mut self.cap_start_milli);
        number("cap_min_milli", 250, 8000, &mut self.cap_min_milli);
        number("cap_max_milli", 250, 8000, &mut self.cap_max_milli);
        number("mem_percent", 50, 95, &mut self.mem_percent);
        number("max_link_jobs", 0, 16, &mut self.max_link_jobs);
        number("ema_ms", 50, 10_000, &mut self.ema_ms);
        number("sample_ms", 100, 10_000, &mut self.sample_ms);
        number("cpu_grow_below", 0, 100, &mut self.cpu_grow_below);
        number("cpu_shrink_above", 0, 100, &mut self.cpu_shrink_above);
        number("io_shrink_above", 0, 100, &mut self.io_shrink_above);
        number("steal_shrink_above", 0, 100, &mut self.steal_shrink_above);
        number("mem_full_stop_tenths", 0, 1000, &mut self.mem_full_stop_tenths);
        number("mem_full_suspend_tenths", 0, 1000, &mut self.mem_full_suspend_tenths);
        // the floor and the ceiling stay in order, and the start between them
        if self.cap_min_milli > self.cap_max_milli {
            eprintln!("AzCI: {name}: [sched] cap_min_milli is above cap_max_milli, using {} for both", self.cap_max_milli);
            self.cap_min_milli = self.cap_max_milli;
        }
        self.cap_start_milli = self.cap_start_milli.clamp(self.cap_min_milli, self.cap_max_milli);
    }

    /// The settings of the machine: the `[sched]` table of `ci.toml` in the machine's AzCI folder, else the defaults (off). The
    /// `.azlin/ci.toml` of a repository is not read.
    pub fn load(root: &Path) -> Config {
        let mut config = Config::default();
        match crate::mesh::settings::text_in(root) {
            Ok(None) => {}
            Ok(Some(text)) => config.apply(&text, "ci.toml"),
            Err(why) => eprintln!("AzCI: {why}: [sched] does not count"),
        }
        config
    }

    /// How many link-phase jobs may run at once on a host with this much memory.
    pub fn link_jobs(&self, mem_total_kb: u64) -> u32 {
        match self.max_link_jobs {
            0 if mem_total_kb <= 16 * 1024 * 1024 => 1,
            0 => 2,
            n => n,
        }
    }
}

/// The pool a job gives its native steps: the value of [`JOBSERVER_VARIABLE`], taken only when the machine switched `[sched]` on
/// and when it names a FIFO by an absolute path. Anything else is `None`: a variable left in an environment changes nothing.
pub fn jobserver_for_job(config: &Config, value: Option<&str>) -> Option<String> {
    if !config.on {
        return None;
    }
    let path = value?.strip_prefix("fifo:")?;
    (path.starts_with('/') && !path.contains('\n')).then(|| format!("fifo:{path}"))
}

/// The scheduler of `ci run` on this host while `[sched] on`: the pool, the look at the pressure and the controller of the size of
/// the pool. Owned by the run; the FIFO goes with it.
pub struct HostSched<S: Source> {
    jobserver: HostJobserver,
    sampler: HostSampler<S>,
    aimd: Aimd,
    cores: u32,
    last_ms: Option<u64>,
    told_suspend: bool,
}

impl<S: Source> HostSched<S> {
    /// Makes the pool in `dir` for `cores` logical cores. An error when the host shows no pressure (macOS, a kernel without PSI)
    /// or the FIFO cannot be made: the run then keeps its fixed slots.
    pub fn start(dir: &Path, cores: u32, source: S, config: &Config) -> Result<HostSched<S>, String> {
        let mut sampler = HostSampler::new(source);
        if !sampler.sample().usable() {
            return Err("this host shows no /proc/pressure/cpu or /proc/meminfo".to_string());
        }
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let aimd = Aimd::new(config);
        let jobserver = HostJobserver::create(dir, tokens_for(cores, aimd.cap_milli, 0)).map_err(|e| format!("the jobserver in {}: {e}", dir.display()))?;
        Ok(HostSched { jobserver, sampler, aimd, cores: cores.max(1), last_ms: None, told_suspend: false })
    }

    /// The text of `--jobserver-auth` for the jobs.
    pub fn auth(&self) -> String {
        crate::sched_jobserver::auth_of(self.jobserver.path())
    }

    pub fn cap_milli(&self) -> u32 {
        self.aimd.cap_milli
    }

    pub fn in_pool(&self) -> u32 {
        self.jobserver.in_pool()
    }

    /// One look, at most every `sample_ms`: the controller sets the size of the pool for `running` jobs; with no job running the
    /// pool is filled anew (tokens lost with a killed process come back). A hard memory stall is told once; suspending a job is
    /// the next step of the research (DESIGN.md, S-12).
    pub fn tick(&mut self, running: usize, now_ms: u64, config: &Config) {
        if self.last_ms.is_some_and(|last| now_ms.saturating_sub(last) < u64::from(config.sample_ms)) {
            return;
        }
        self.last_ms = Some(now_ms);
        let pressure = self.sampler.sample();
        let running = u32::try_from(running).unwrap_or(u32::MAX);
        if running == 0 {
            let _ = self.jobserver.refill(tokens_for(self.cores, self.aimd.cap_milli, 0));
            return;
        }
        let decision = self.aimd.step(&pressure, self.cores, config);
        if decision == Move::Suspend && !self.told_suspend {
            eprintln!("AzCI: [sched] the memory stalls hard: the pool shrinks; no job is suspended yet");
            self.told_suspend = true;
        }
        if let Err(why) = self.jobserver.resize(tokens_for(self.cores, self.aimd.cap_milli, running)) {
            eprintln!("AzCI: [sched] the jobserver: {why}");
        }
    }
}

#[cfg(test)]
#[path = "sched_test.rs"]
mod tests;
