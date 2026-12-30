//! The memory a job may use.
//!
//! The files that a guest writes outside `/work` are memory of this machine, and so is everything its programs hold: a job without a limit
//! (`yes > /tmp/x`, a shell function that calls itself) takes all there is. The supervisor adds up the processes of the job five times a second
//! and ends the job above its limit, with a line that says how to give it more.
//!
//! The limit is [`JOB_VARIABLE`] of the job (`env:` of a workflow, `azci run --var`), else [`MACHINE_VARIABLE`] of this machine, else
//! [`default_mb`]. A job cannot ask for more than three quarters of the machine, unless the machine names a larger limit itself.

use std::time::Duration;

use crate::end::Full;

/// The limit of one job, in its own variables: `8G`, `512M`.
pub const JOB_VARIABLE: &str = "AZCI_MEMORY";
/// The limit of every job on this machine that names none, in the environment of azci. `0` takes the limit away.
pub const MACHINE_VARIABLE: &str = "AZCI_JOB_MEMORY";
/// The default is not larger than this.
const LARGEST_DEFAULT_MB: u64 = 4096;
/// How often the supervisor looks.
pub const LOOK_EVERY: Duration = Duration::from_millis(200);

/// 4 GB or a quarter of the machine, the smaller one. `machine_mb` is 0 when it cannot be told.
pub fn default_mb(machine_mb: u64) -> u64 {
    if machine_mb == 0 {
        LARGEST_DEFAULT_MB
    } else {
        LARGEST_DEFAULT_MB.min(machine_mb / 4).max(256)
    }
}

/// `8G`, `8GB`, `512M`, `512` (megabytes) in megabytes.
pub fn parse(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (number, unit) = text.split_at(digits);
    let number: u64 = number.parse().ok()?;
    match unit.trim().to_ascii_lowercase().as_str() {
        "" | "m" | "mb" | "mib" => Some(number),
        "g" | "gb" | "gib" => number.checked_mul(1024),
        _ => None,
    }
}

fn read(name: &str, text: &str) -> Result<u64, String> {
    parse(text).ok_or_else(|| format!("{name}={}: a limit of memory is a number with M or G, such as 8G", crate::textfmt::one_line(text, 80)))
}

/// What these variables of a job ask for, in megabytes. The last one of the name counts, as in a shell.
pub fn asked_in(variables: &[(String, String)]) -> Result<Option<u64>, String> {
    variables.iter().rev().find(|(name, _)| name == JOB_VARIABLE).map(|(_, text)| read(JOB_VARIABLE, text)).transpose()
}

/// The same, and the variable goes: from here on the job has the number.
pub fn taken(variables: &mut Vec<(String, String)>) -> Result<Option<u64>, String> {
    let asked = asked_in(variables)?;
    variables.retain(|(name, _)| name != JOB_VARIABLE);
    Ok(asked)
}

/// The limit of a job in megabytes, `None` for no limit. `job`: what the job asks for.
pub fn limit_mb(job: Option<u64>, machine: Option<&str>, machine_mb: u64) -> Result<Option<u64>, String> {
    let of_machine = machine.map(|text| read(MACHINE_VARIABLE, text)).transpose()?;
    let Some(asked) = job else {
        return Ok(match of_machine {
            Some(0) => None,
            Some(mb) => Some(mb),
            None => Some(default_mb(machine_mb)),
        });
    };
    if of_machine == Some(0) {
        return Ok((asked > 0).then_some(asked));
    }
    let most = of_machine.unwrap_or(0).max(if machine_mb == 0 { LARGEST_DEFAULT_MB } else { machine_mb / 4 * 3 });
    Ok(Some(if asked == 0 { most } else { asked.min(most) }))
}

pub fn shown(mb: u64) -> String {
    if mb % 1024 == 0 { format!("{} GB", mb / 1024) } else { format!("{mb} MB") }
}

/// The line of the log of a job that was ended.
pub fn sentence(limit_mb: u64) -> String {
    format!(
        "AzCI: this job used more than {} of memory and was ended. Files that it writes outside /work count as well. Give it more with {JOB_VARIABLE}=8G in its env, or {MACHINE_VARIABLE} for every job of this machine.",
        shown(limit_mb)
    )
}

/// The line of the log of a job that was ended because something of this machine was used up.
pub fn line(full: Full) -> String {
    match full {
        Full::Memory(limit_mb) => sentence(limit_mb),
        Full::MemoryTogether(_) | Full::MemoryOfMachine | Full::Disk => format!("AzCI: {}", full.text()),
    }
}

/// What one process holds, in kilobytes. A compiled module that is read from a file is not counted: the system takes it back when it needs the room.
#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    /// Its own memory, also what lies in the swap file.
    pub own_kb: u64,
    /// The files in memory that it has mapped.
    pub mapped_kb: u64,
}

/// Reads the `/proc/<pid>/status` of a process.
#[cfg(any(target_os = "linux", test))]
pub fn held(status: &str) -> Held {
    let kb = |key: &str| {
        let line = status.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(':'));
        line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0)
    };
    Held { own_kb: kb("RssAnon") + kb("VmSwap"), mapped_kb: kb("RssShmem") }
}

/// What the processes of a job hold together, with the files in memory that they have open. A file that is open and mapped stands in both numbers, and
/// Linux does not say which part of `mapped_kb` it is, so the larger of the two counts.
#[cfg(any(target_os = "linux", test))]
pub fn together_kb(processes: Held, open_files_kb: u64) -> u64 {
    processes.own_kb + processes.mapped_kb.max(open_files_kb)
}

/// The files in memory that a process has open (`memfd_create`): which file, by its device and number, and its kilobytes. They are memory of the machine
/// also while nobody has mapped them, and then no number of a process shows them. A file that several processes have open is one entry.
///
/// Not seen: a file that a process has sent into a socket and closed. With cgroups the kernel counts that one too.
#[cfg(target_os = "linux")]
fn files_in_memory(process: &str, found: &mut std::collections::BTreeMap<(u64, u64), u64>) {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    for open in std::fs::read_dir(format!("{process}/fd")).into_iter().flatten().flatten().map(|entry| entry.path()) {
        // the system shows such a file as `/memfd:its-name (deleted)`
        if !std::fs::read_link(&open).is_ok_and(|to| to.as_os_str().as_bytes().starts_with(b"/memfd:")) {
            continue;
        }
        if let Ok(is) = std::fs::metadata(&open) {
            // a block has 512 bytes here on every disk
            found.insert((is.dev(), is.ino()), is.blocks() / 2);
        }
    }
}

/// What the process and everything it started hold, in megabytes. 0 on a system that is not read here.
#[cfg(target_os = "linux")]
pub fn used_mb(root: u32) -> u64 {
    let mut all = Held::default();
    let mut files = std::collections::BTreeMap::new();
    let mut found = vec![root];
    let mut at = 0;
    while at < found.len() && found.len() < 4096 {
        let folder = format!("/proc/{}", found[at]);
        at += 1;
        let one = std::fs::read_to_string(format!("{folder}/status")).map_or_else(|_| Held::default(), |text| held(&text));
        all = Held { own_kb: all.own_kb + one.own_kb, mapped_kb: all.mapped_kb + one.mapped_kb };
        files_in_memory(&folder, &mut files);
        // a child is listed by the thread that started it
        let threads = std::fs::read_dir(format!("{folder}/task")).into_iter().flatten().flatten().map(|entry| entry.path().join("children"));
        for children in threads.filter_map(|file| std::fs::read_to_string(file).ok()) {
            for child in children.split_whitespace().filter_map(|pid| pid.parse().ok()) {
                if !found.contains(&child) {
                    found.push(child);
                }
            }
        }
    }
    together_kb(all, files.values().sum()) >> 10
}

#[cfg(target_os = "macos")]
pub fn used_mb(root: u32) -> u64 {
    use crate::metrics_mac;
    let clock = metrics_mac::Clock::SAME;
    metrics_mac::tree(root).into_iter().filter_map(|pid| metrics_mac::task(pid, &clock)).map(|task| task.rss_kb).sum::<u64>() >> 10
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn used_mb(_: u32) -> u64 {
    0
}

#[cfg(test)]
#[path = "job_memory_test.rs"]
mod tests;
