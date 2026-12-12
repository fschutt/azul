//! What a node reads of the process it started: CPU, memory, threads, input and output, from `/proc` on
//! Linux. On macOS the process is read with `ps`, on other systems only the wall time is known. The
//! engine that runs the job is not changed for this.
//!
//! Every reader works on a folder that stands for `/proc`, so a test can give it a made-up one.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use crate::metrics::Sample;

/// The most processes of one step that are looked at.
pub const MOST_PROCESSES: usize = 4096;
/// The most threads whose state is read in one sample.
pub const MOST_TASKS: usize = 1024;
/// A mapping of this many kilobytes of address space or more is taken for the linear memory of an instance:
/// an instance reserves 4 GiB and more, other mappings of a process are smaller.
pub const BIG_MAPPING_KB: u64 = 4 * 1024 * 1024;
/// The mappings and the disk are read in every this many samples: they cost more than the rest.
pub const SLOW_EVERY: u64 = 5;

/// What `/proc/<pid>/stat` says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub state: char,
    pub ppid: u32,
    pub minflt: u64,
    pub majflt: u64,
    pub utime: u64,
    pub stime: u64,
    pub cutime: u64,
    pub cstime: u64,
    pub threads: u32,
}

/// `/proc/<pid>/stat`. The name of the program is in parentheses and may hold spaces and parentheses, so
/// the fields are counted from the last closing one.
pub fn parse_stat(text: &str) -> Option<Stat> {
    let end = text.rfind(')')?;
    let fields: Vec<&str> = text[end + 1..].split_whitespace().collect();
    let num = |i: usize| -> Option<u64> { fields.get(i)?.parse::<i64>().ok().map(|n| n.max(0) as u64) };
    Some(Stat {
        state: fields.first()?.chars().next()?,
        ppid: u32::try_from(num(1)?).ok()?,
        minflt: num(7)?,
        majflt: num(9)?,
        utime: num(11)?,
        stime: num(12)?,
        cutime: num(13)?,
        cstime: num(14)?,
        threads: u32::try_from(num(17)?).unwrap_or(u32::MAX),
    })
}

/// A value of `/proc/<pid>/status` in kilobytes or as a count: the number after `key:`.
fn status_value(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
}

/// The resident size and the largest it has been, in kilobytes, and the threads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub rss_kb: u64,
    pub peak_kb: u64,
    pub threads: u32,
}

pub fn parse_status(text: &str) -> Status {
    Status {
        rss_kb: status_value(text, "VmRSS").unwrap_or(0),
        peak_kb: status_value(text, "VmHWM").unwrap_or(0),
        threads: status_value(text, "Threads").map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
    }
}

/// What `/proc/<pid>/io` counts: the bytes of the calls (`rchar`, `wchar`) and the bytes that reached or
/// came from the storage (`read_bytes`, `write_bytes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Io {
    pub rchar: u64,
    pub wchar: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
}

pub fn parse_io(text: &str) -> Io {
    let value = |key: &str| status_value(text, key).unwrap_or(0);
    Io {
        rchar: value("rchar"),
        wchar: value("wchar"),
        read_bytes: value("read_bytes"),
        write_bytes: value("write_bytes"),
    }
}

/// The bytes received and sent by all interfaces but the loopback, from `/proc/net/dev`.
pub fn parse_net_dev(text: &str) -> (u64, u64) {
    let (mut received, mut sent) = (0u64, 0u64);
    for line in text.lines() {
        let Some((name, numbers)) = line.split_once(':') else { continue };
        if name.trim() == "lo" {
            continue;
        }
        let numbers: Vec<u64> = numbers.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        if numbers.len() >= 9 {
            received = received.saturating_add(numbers[0]);
            sent = sent.saturating_add(numbers[8]);
        }
    }
    (received, sent)
}

/// The resident kilobytes of the mappings of `/proc/<pid>/smaps` that are at least `min_kb` large.
pub fn big_mappings_kb(smaps: &str, min_kb: u64) -> u64 {
    let (mut size, mut total) = (0u64, 0u64);
    for line in smaps.lines() {
        if let Some(rest) = line.strip_prefix("Size:") {
            size = rest.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("Rss:") {
            if size >= min_kb {
                total += rest.split_whitespace().next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
            }
        }
    }
    total
}

/// A file system as `df -P` tells it: the three numbers before the percentage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Use {
    pub total: u64,
    pub used: u64,
    pub free: u64,
}

/// The counts of every process a step started, also those that are gone: the numbers of a process that
/// ended stay in the sum, as a parent keeps the times of its waited children on Linux. At most
/// `MOST_PROCESSES` processes are kept.
#[derive(Clone, Debug, Default)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct Seen {
    counts: BTreeMap<u32, [u64; 4]>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl Seen {
    /// What a process counts now: user time, system time, minor and major faults. A count never goes down.
    pub fn add(&mut self, pid: u32, now: [u64; 4]) {
        if self.counts.len() >= MOST_PROCESSES && !self.counts.contains_key(&pid) {
            return;
        }
        let kept = self.counts.entry(pid).or_default();
        for (old, new) in kept.iter_mut().zip(now) {
            *old = (*old).max(new);
        }
    }

    /// The four counts added over all processes.
    pub fn total(&self) -> [u64; 4] {
        let mut sum = [0u64; 4];
        for counts in self.counts.values() {
            for (all, one) in sum.iter_mut().zip(counts) {
                *all = all.saturating_add(*one);
            }
        }
        sum
    }
}

/// The last line of `df -Pk <folder>` (blocks of 1024 bytes) or of `df -Pi <folder>` (inodes). On macOS
/// `df -i` has two more columns after the percentage: the inodes used and free.
pub fn parse_df(text: &str, inodes: bool) -> Option<Use> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header = lines.next()?;
    let line = lines.last()?;
    let words: Vec<&str> = line.split_whitespace().collect();
    let percent = words.iter().position(|w| w.ends_with('%'))?;
    let number = |i: usize| words.get(i)?.parse::<u64>().ok();
    if inodes && header.contains("iused") {
        // macOS: `512-blocks Used Avail Capacity iused ifree %iused`
        let (used, free) = (number(percent + 1)?, number(percent + 2)?);
        return Some(Use { total: used.saturating_add(free), used, free });
    }
    let start = percent.checked_sub(3)?;
    Some(Use { total: number(start)?, used: number(start + 1)?, free: number(start + 2)? })
}

/// `[[H:]M:]S[.cc]` as `ps` writes a time, in milliseconds.
pub fn parse_ps_time(text: &str) -> Option<u64> {
    let mut seconds = 0.0f64;
    for part in text.trim().split(':') {
        seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
    }
    (seconds >= 0.0).then(|| (seconds * 1000.0).round() as u64)
}

/// One line of `ps -o rss=,utime=,stime=,minflt=,majflt=`. macOS writes `-` for a count it does not know: that is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PsLine {
    pub rss_kb: u64,
    pub user_ms: u64,
    pub system_ms: u64,
    pub minflt: u64,
    pub majflt: u64,
}

fn count_or_dash(word: &str) -> Option<u64> {
    if word == "-" {
        return Some(0);
    }
    word.parse().ok()
}

pub fn parse_ps_line(text: &str) -> Option<PsLine> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 5 {
        return None;
    }
    Some(PsLine {
        rss_kb: words[0].parse().ok()?,
        user_ms: parse_ps_time(words[1])?,
        system_ms: parse_ps_time(words[2])?,
        minflt: count_or_dash(words[3])?,
        majflt: count_or_dash(words[4])?,
    })
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn ask(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Reads one process and the ones it started.
pub struct Reader {
    proc_root: PathBuf,
    pid: u32,
    work: PathBuf,
    started: Instant,
    started_ms: u64,
    clk_tck: u64,
    taken: u64,
    net_base: Option<(u64, u64)>,
    own_base_ms: Option<u64>,
    peak_kb: u64,
    wasm_kb: Option<u64>,
    inodes: Option<Use>,
    blocks: Option<Use>,
    last: Sample,
    #[cfg(target_os = "macos")]
    seen: Seen,
    #[cfg(target_os = "macos")]
    clock: crate::metrics_mac::Clock,
}

impl Reader {
    pub fn new(pid: u32, work: &Path, now_ms: u64) -> Reader {
        // macOS does not read /proc, and a spawn costs 4 ms there
        let clk_tck = if cfg!(target_os = "macos") {
            100
        } else {
            ask("getconf", &["CLK_TCK"]).and_then(|t| t.trim().parse().ok()).filter(|n| *n > 0).unwrap_or(100)
        };
        Reader::with_root(Path::new("/proc"), pid, work, clk_tck, now_ms)
    }

    pub fn with_root(proc_root: &Path, pid: u32, work: &Path, clk_tck: u64, now_ms: u64) -> Reader {
        Reader {
            proc_root: proc_root.to_path_buf(),
            pid,
            work: work.to_path_buf(),
            started: Instant::now(),
            started_ms: now_ms,
            clk_tck: clk_tck.max(1),
            taken: 0,
            net_base: None,
            own_base_ms: None,
            peak_kb: 0,
            wasm_kb: None,
            inodes: None,
            blocks: None,
            last: Sample::default(),
            #[cfg(target_os = "macos")]
            seen: Seen::default(),
            #[cfg(target_os = "macos")]
            clock: crate::metrics_mac::Clock::read(),
        }
    }

    /// How long this reader has existed.
    pub fn wall_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The processes of the step: the one that was started and what it started, found by the parent
    /// numbers in `/proc`.
    fn tree(&self) -> Vec<u32> {
        let mut children: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for entry in fs::read_dir(&self.proc_root).into_iter().flatten().flatten().take(MOST_PROCESSES * 8) {
            let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            if let Some(stat) = read(&entry.path().join("stat")).and_then(|t| parse_stat(&t)) {
                children.entry(stat.ppid).or_default().push(pid);
            }
        }
        let mut found = vec![self.pid];
        let mut at = 0;
        let mut seen = BTreeSet::from([self.pid]);
        while at < found.len() && found.len() < MOST_PROCESSES {
            let parent = found[at];
            at += 1;
            for child in children.get(&parent).into_iter().flatten() {
                if seen.insert(*child) {
                    found.push(*child);
                }
            }
        }
        found
    }

    /// The sample for now, or `None` when the process is gone.
    pub fn read(&mut self, now_ms: u64) -> Option<Sample> {
        if cfg!(target_os = "macos") && self.proc_root == Path::new("/proc") {
            return self.read_native(now_ms).or_else(|| self.read_ps(now_ms));
        }
        let root_stat = read(&self.proc_root.join(self.pid.to_string()).join("stat")).and_then(|t| parse_stat(&t))?;
        let tree = self.tree();
        let mut sample = Sample { t_ms: now_ms, wall_ms: now_ms.saturating_sub(self.started_ms), ..Sample::default() };
        let (mut user, mut system) = (0u64, 0u64);
        let (mut peak_sum, mut tasks_seen) = (0u64, 0usize);
        let mut count = 0u32;
        for pid in &tree {
            let folder = self.proc_root.join(pid.to_string());
            let stat = if *pid == self.pid { Some(root_stat) } else { read(&folder.join("stat")).and_then(|t| parse_stat(&t)) };
            let Some(stat) = stat else { continue };
            count += 1;
            user += stat.utime + stat.cutime;
            system += stat.stime + stat.cstime;
            sample.minflt += stat.minflt;
            sample.majflt += stat.majflt;
            sample.threads += stat.threads.max(1);
            let status = read(&folder.join("status")).map(|t| parse_status(&t)).unwrap_or_default();
            sample.rss_kb += status.rss_kb;
            peak_sum += status.peak_kb.max(status.rss_kb);
            if let Some(io) = read(&folder.join("io")).map(|t| parse_io(&t)) {
                sample.rchar += io.rchar;
                sample.wchar += io.wchar;
                sample.rd_bytes += io.read_bytes;
                sample.wr_bytes += io.write_bytes;
            }
            sample.open_fds += u32::try_from(fs::read_dir(folder.join("fd")).map_or(0, |d| d.count())).unwrap_or(u32::MAX);
            // the threads that can run now
            let mut runnable = 0;
            let mut counted_tasks = false;
            for task in fs::read_dir(folder.join("task")).into_iter().flatten().flatten() {
                counted_tasks = true;
                if tasks_seen >= MOST_TASKS {
                    break;
                }
                tasks_seen += 1;
                if read(&task.path().join("stat")).and_then(|t| parse_stat(&t)).is_some_and(|s| s.state == 'R') {
                    runnable += 1;
                }
            }
            if !counted_tasks && stat.state == 'R' {
                runnable += 1;
            }
            sample.runnable += runnable;
        }
        sample.procs = count;
        sample.cpu_user_ms = user * 1000 / self.clk_tck;
        sample.cpu_sys_ms = system * 1000 / self.clk_tck;
        self.peak_kb = self.peak_kb.max(sample.rss_kb).max(peak_sum);
        sample.rss_peak_kb = self.peak_kb;
        // the machine's network, since the first sample
        if let Some((received, sent)) = read(&self.proc_root.join("net/dev")).map(|t| parse_net_dev(&t)) {
            let (base_in, base_out) = *self.net_base.get_or_insert((received, sent));
            sample.net_in = received.saturating_sub(base_in);
            sample.net_out = sent.saturating_sub(base_out);
        }
        // what this program itself costs
        if let Some(own) = read(&self.proc_root.join("self/stat")).and_then(|t| parse_stat(&t)) {
            let ms = (own.utime + own.stime) * 1000 / self.clk_tck;
            sample.sampler_cpu_ms = ms.saturating_sub(*self.own_base_ms.get_or_insert(ms));
        }
        if self.taken % SLOW_EVERY == 0 {
            let smaps = read(&self.proc_root.join(self.pid.to_string()).join("smaps"));
            self.wasm_kb = smaps.map(|t| big_mappings_kb(&t, BIG_MAPPING_KB)).filter(|kb| *kb > 0);
            self.read_disk();
        }
        sample.wasm_kb = self.wasm_kb;
        sample.inodes_used = self.inodes.map(|u| u.used);
        sample.inodes_free = self.inodes.map(|u| u.free);
        sample.disk_free_kb = self.blocks.map(|u| u.free);
        self.taken += 1;
        self.last = sample.clone();
        Some(sample)
    }

    fn read_disk(&mut self) {
        let folder = self.work.display().to_string();
        self.blocks = ask("df", &["-Pk", &folder]).and_then(|t| parse_df(&t, false));
        self.inodes = ask("df", &["-Pi", &folder]).and_then(|t| parse_df(&t, true));
    }

    /// Not macOS: nothing to read here.
    #[cfg(not(target_os = "macos"))]
    fn read_native(&mut self, _now_ms: u64) -> Option<Sample> {
        None
    }

    /// macOS: libproc for the process and everything it started, `statvfs` for the disk. `None` when the
    /// process cannot be read, then `ps` is asked once.
    #[cfg(target_os = "macos")]
    fn read_native(&mut self, now_ms: u64) -> Option<Sample> {
        use crate::metrics_mac::{space, task, tree};
        let clock = self.clock;
        let root = task(self.pid, &clock)?;
        let mut sample = Sample { t_ms: now_ms, wall_ms: now_ms.saturating_sub(self.started_ms), ..Sample::default() };
        let mut count = 0u32;
        for pid in tree(self.pid) {
            let found = if pid == self.pid { Some(root) } else { task(pid, &clock) };
            let Some(task) = found else { continue };
            count += 1;
            self.seen.add(pid, [task.user_ms, task.system_ms, task.faults, task.pageins]);
            sample.rss_kb += task.rss_kb;
            sample.threads += task.threads.max(1);
            sample.runnable += task.running;
        }
        let [user, system, minflt, majflt] = self.seen.total();
        sample.procs = count;
        sample.cpu_user_ms = user;
        sample.cpu_sys_ms = system;
        sample.minflt = minflt;
        sample.majflt = majflt;
        self.peak_kb = self.peak_kb.max(sample.rss_kb);
        sample.rss_peak_kb = self.peak_kb;
        // what this program itself costs
        if let Some(own) = task(std::process::id(), &clock) {
            let ms = own.user_ms + own.system_ms;
            sample.sampler_cpu_ms = ms.saturating_sub(*self.own_base_ms.get_or_insert(ms));
        }
        if let Some((blocks, inodes)) = space(&self.work) {
            self.blocks = Some(blocks);
            self.inodes = Some(inodes);
        }
        sample.inodes_used = self.inodes.map(|u| u.used);
        sample.inodes_free = self.inodes.map(|u| u.free);
        sample.disk_free_kb = self.blocks.map(|u| u.free);
        self.taken += 1;
        self.last = sample.clone();
        Some(sample)
    }

    /// macOS, when libproc says nothing: `ps` for the process, and every few samples for its threads and children.
    fn read_ps(&mut self, now_ms: u64) -> Option<Sample> {
        let pid = self.pid.to_string();
        let line = ask("ps", &["-o", "rss=,utime=,stime=,minflt=,majflt=", "-p", &pid]).and_then(|t| parse_ps_line(&t))?;
        let mut sample = Sample { t_ms: now_ms, wall_ms: now_ms.saturating_sub(self.started_ms), ..Sample::default() };
        sample.rss_kb = line.rss_kb;
        self.peak_kb = self.peak_kb.max(line.rss_kb);
        sample.rss_peak_kb = self.peak_kb;
        sample.cpu_user_ms = line.user_ms;
        sample.cpu_sys_ms = line.system_ms;
        sample.minflt = line.minflt;
        sample.majflt = line.majflt;
        sample.procs = self.last.procs.max(1);
        sample.threads = self.last.threads.max(1);
        if self.taken % SLOW_EVERY == 0 {
            if let Some(threads) = ask("ps", &["-M", "-p", &pid]) {
                sample.threads = u32::try_from(threads.lines().count().saturating_sub(1)).unwrap_or(u32::MAX).max(1);
            }
            if let Some(all) = ask("ps", &["-axo", "pid=,ppid="]) {
                let mut children: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
                for l in all.lines() {
                    let mut words = l.split_whitespace().filter_map(|w| w.parse::<u32>().ok());
                    if let (Some(child), Some(parent)) = (words.next(), words.next()) {
                        children.entry(parent).or_default().push(child);
                    }
                }
                let mut found = vec![self.pid];
                let mut at = 0;
                while at < found.len() && found.len() < MOST_PROCESSES {
                    let parent = found[at];
                    at += 1;
                    found.extend(children.get(&parent).cloned().unwrap_or_default());
                }
                sample.procs = u32::try_from(found.len()).unwrap_or(u32::MAX);
            }
            self.read_disk();
        }
        sample.inodes_used = self.inodes.map(|u| u.used);
        sample.inodes_free = self.inodes.map(|u| u.free);
        sample.disk_free_kb = self.blocks.map(|u| u.free);
        self.taken += 1;
        self.last = sample.clone();
        Some(sample)
    }
}

#[cfg(test)]
#[path = "metrics_proc_test.rs"]
mod tests;
