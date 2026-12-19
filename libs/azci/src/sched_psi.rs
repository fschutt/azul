//! The pressure of the host, read from `/proc`: pressure stall information (PSI) of the CPU, the I/O and the memory, the steal
//! time of a virtual machine and the free memory. A VPS often hides the performance counters; these files it shows.
//!
//! The parsers take text and the sampler takes a [`Source`], so that a test gives it the text of a file. The sampler keeps the
//! counters of `/proc/stat` of its last look itself: the steal time is the share of the time between two looks.

/// One line pair of a file of `/proc/pressure`: `some` and, for I/O and memory, `full`. The averages are percent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Psi {
    pub some_avg10: f32,
    pub some_avg60: f32,
    pub some_total_us: u64,
    /// `None` for the CPU on kernels before 5.13, which write no `full` line for it.
    pub full_avg10: Option<f32>,
}

/// Reads the text of a file of `/proc/pressure`: `some avg10=1.00 avg60=0.50 avg300=0.10 total=12345`.
pub fn parse_psi(text: &str) -> Option<Psi> {
    let mut psi = Psi::default();
    let mut some = false;
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(kind) = words.next() else { continue };
        let mut avg10 = None;
        let mut avg60 = None;
        let mut total = None;
        for word in words {
            let (key, value) = word.split_once('=')?;
            match key {
                "avg10" => avg10 = value.parse::<f32>().ok(),
                "avg60" => avg60 = value.parse::<f32>().ok(),
                "total" => total = value.parse::<u64>().ok(),
                _ => {}
            }
        }
        match kind {
            "some" => {
                psi.some_avg10 = avg10?;
                psi.some_avg60 = avg60?;
                psi.some_total_us = total?;
                some = true;
            }
            "full" => psi.full_avg10 = avg10,
            _ => {}
        }
    }
    some.then_some(psi)
}

/// The counters of the first line of `/proc/stat` (all CPUs), in clock ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
    pub steal: u64,
}

/// Reads the `cpu ` line of `/proc/stat`: user nice system idle iowait irq softirq steal guest guest_nice. Guest time is in
/// user already and is not counted twice.
pub fn parse_cpu(stat: &str) -> Option<CpuTimes> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let numbers: Vec<u64> = line.split_whitespace().skip(1).map(|w| w.parse::<u64>().ok()).collect::<Option<_>>()?;
    if numbers.len() < 4 {
        return None;
    }
    let at = |i: usize| numbers.get(i).copied().unwrap_or(0);
    let total = (0..8).map(at).sum();
    Some(CpuTimes { total, idle: at(3) + at(4), steal: at(7) })
}

/// The steal time between two looks, in percent of all the time of the CPUs; `None` when no time passed.
pub fn steal_percent(before: CpuTimes, now: CpuTimes) -> Option<f32> {
    let total = now.total.checked_sub(before.total)?;
    if total == 0 {
        return None;
    }
    let steal = now.steal.saturating_sub(before.steal);
    Some(steal as f32 * 100.0 / total as f32)
}

/// What `/proc/meminfo` says of the memory, in KiB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mem {
    pub total_kb: u64,
    pub available_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
}

impl Mem {
    /// The memory in use: all of it less what the kernel could give out now.
    pub fn used_kb(&self) -> u64 {
        self.total_kb.saturating_sub(self.available_kb)
    }
}

pub fn parse_meminfo(text: &str) -> Option<Mem> {
    let value = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key).and_then(|rest| rest.strip_prefix(':')))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok())
    };
    Some(Mem {
        total_kb: value("MemTotal")?,
        available_kb: value("MemAvailable")?,
        swap_total_kb: value("SwapTotal").unwrap_or(0),
        swap_free_kb: value("SwapFree").unwrap_or(0),
    })
}

/// One look at the host. A part that cannot be read is `None` (macOS, a kernel without PSI, the first look for the steal).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pressure {
    pub cpu: Option<Psi>,
    pub io: Option<Psi>,
    pub memory: Option<Psi>,
    pub steal_percent: Option<f32>,
    pub mem: Option<Mem>,
}

impl Pressure {
    /// Whether the controller has what it needs: the CPU pressure and the memory. Without them the node keeps its fixed slots.
    pub fn usable(&self) -> bool {
        self.cpu.is_some() && self.mem.is_some()
    }
}

/// Where the sampler reads its files: `/proc` of this machine, or the text a test gives.
pub trait Source {
    fn read(&self, path: &str) -> Option<String>;
}

/// The `/proc` of this machine.
pub struct Proc;

impl Source for Proc {
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }
}

/// Looks at the host; one value per node, owned by the loop that drives the jobs.
pub struct HostSampler<S: Source> {
    source: S,
    last: Option<CpuTimes>,
}

impl<S: Source> HostSampler<S> {
    pub fn new(source: S) -> HostSampler<S> {
        HostSampler { source, last: None }
    }

    pub fn sample(&mut self) -> Pressure {
        let psi = |name: &str| self.source.read(&format!("/proc/pressure/{name}")).as_deref().and_then(parse_psi);
        let (cpu, io, memory) = (psi("cpu"), psi("io"), psi("memory"));
        let now = self.source.read("/proc/stat").as_deref().and_then(parse_cpu);
        let steal = match (self.last, now) {
            (Some(before), Some(now)) => steal_percent(before, now),
            _ => None,
        };
        if now.is_some() {
            self.last = now;
        }
        let mem = self.source.read("/proc/meminfo").as_deref().and_then(parse_meminfo);
        Pressure { cpu, io, memory, steal_percent: steal, mem }
    }
}

#[cfg(test)]
#[path = "sched_psi_test.rs"]
mod tests;
