//! What one box may take of the machine, and what all boxes take together.
//!
//! A native job is expected to be hostile or broken: it may eat the memory, start processes without end or fill the disk, and the machine goes on.
//! One box gets little ([`Limits::small`]). A job that needs more has a line in azci.json (`"native": {"cpus": 6, "memory": 7}`), which counts once
//! the owner of the machine has approved exactly that line, and never above what the machine gives (`AZCI_NATIVE_MOST`). All boxes stand in one
//! slice of the user's systemd (`azci.slice`), which has half of the memory and three quarters of the processors, and gives way to everything
//! else. A job whose box does not fit beside the others waits.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// What a box may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Limits {
    pub cpus: u64,
    /// In MB. There is no swap.
    pub memory: u64,
    /// In MB: everything that the box writes, with the build folder that it found.
    pub disk: u64,
    pub files: u64,
    pub processes: u64,
    /// Files that one program has open.
    pub open: u64,
    /// In MB.
    pub log: u64,
    pub minutes: u64,
}

/// The names in a setting, in the order of the fields.
static NAMES: [&str; 8] = ["cpus", "memory", "disk", "files", "processes", "open", "log", "minutes"];
/// What stays free beside the most that a box may take, and below which a running one ends, in MB.
pub const FLOOR_MB: u64 = 5 * 1024;
/// The slice that all boxes stand in.
pub const SLICE: &str = "azci.slice";

impl Limits {
    /// What a box gets.
    pub fn small() -> Limits {
        Limits { cpus: 2, memory: 4096, disk: 10 * 1024, files: 500_000, processes: 512, open: 1024, log: 50, minutes: 60 }
    }

    /// The most that this machine gives one box.
    fn most(cpus: u64, memory_mb: u64) -> Limits {
        Limits { cpus: (cpus * 3 / 4).max(1), memory: memory_mb / 2, disk: 40 * 1024, files: 3_000_000, processes: 4096, open: 65_536, log: 1024, minutes: 6 * 60 }
    }

    fn fields(&mut self) -> [&mut u64; 8] {
        [&mut self.cpus, &mut self.memory, &mut self.disk, &mut self.files, &mut self.processes, &mut self.open, &mut self.log, &mut self.minutes]
    }

    /// `cpus=6 memory=7168`: the named ones instead of those of `self`.
    pub fn with(mut self, text: &str) -> Result<Limits, String> {
        for word in text.split([' ', ',']).filter(|word| !word.is_empty()) {
            let (name, value) = word.split_once('=').ok_or_else(|| format!("{word:?}: a limit is NAME=NUMBER"))?;
            let at = NAMES.iter().position(|there| *there == name).ok_or_else(|| format!("{name:?} is no limit: {}", NAMES.join(", ")))?;
            *self.fields()[at] = value.parse().ok().filter(|number| (1..=1 << 40).contains(number)).ok_or_else(|| format!("{word:?}: a number above 0 is needed"))?;
        }
        Ok(self)
    }

    fn within(mut self, mut most: Limits) -> Limits {
        for (own, most) in self.fields().into_iter().zip(most.fields()) {
            *own = (*own).min(*most);
        }
        self
    }

    /// The limits of a job on this machine: the small ones, or those of an approved line, within what the machine gives.
    pub fn here(line: Option<Limits>) -> Result<Limits, String> {
        let set = |name: &str| std::env::var(name).unwrap_or_default();
        let memory = memory_mb().ok_or("the memory of this machine is not known, so a native job gets no limit and does not start")?;
        let most = Limits::most(std::thread::available_parallelism().map_or(1, |n| n.get() as u64), memory).with(&set("AZCI_NATIVE_MOST")).map_err(|why| format!("AZCI_NATIVE_MOST: {why}"))?;
        let small = Limits::small().with(&set("AZCI_NATIVE_LIMITS")).map_err(|why| format!("AZCI_NATIVE_LIMITS: {why}"))?;
        Ok(line.map_or(small, |line| line.at_least(small)).within(most))
    }

    fn at_least(mut self, mut small: Limits) -> Limits {
        for (own, small) in self.fields().into_iter().zip(small.fields()) {
            *own = (*own).max(*small);
        }
        self
    }

    pub fn text(mut self) -> String {
        NAMES.iter().zip(self.fields()).map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join(" ")
    }
}

/// The memory of this machine in MB.
pub fn memory_mb() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    text.lines().find_map(|line| line.strip_prefix("MemTotal:"))?.split_whitespace().next()?.parse::<u64>().ok().map(|kilobytes| kilobytes / 1024)
}

/// The unit of the slice on a machine with so much memory and so many processors.
fn slice_text(memory_mb: u64, cpus: u64) -> String {
    format!(
        "# written by azci: what all native jobs together may take of this machine\n[Unit]\nDescription=The native jobs of azci\n\n[Slice]\nMemoryMax={}M\nMemorySwapMax=0\nCPUQuota={}%\nCPUWeight=20\nIOWeight=20\nTasksMax=8192\n",
        memory_mb / 2,
        (cpus * 75).max(75)
    )
}

/// Makes the slice when it is not there as azci writes it.
pub fn slice() -> Result<(), String> {
    let memory = memory_mb().ok_or("the memory of this machine is not known")?;
    let text = slice_text(memory, std::thread::available_parallelism().map_or(1, |n| n.get() as u64));
    let folder = crate::nodehome::home_folder().ok_or("no home folder")?.join(".config/systemd/user");
    let file = folder.join(SLICE);
    if fs::read_to_string(&file).is_ok_and(|there| there == text) {
        return Ok(());
    }
    fs::create_dir_all(&folder).map_err(|e| crate::fsio::io_error(&folder, &e))?;
    crate::fsio::write_whole(&file, text)?;
    let mut command = Command::new("systemctl");
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        command.env("XDG_RUNTIME_DIR", format!("/run/user/{}", crate::native_linux::current_uid()));
    }
    let done = command.args(["--user", "daemon-reload"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    done.ok().filter(|status| status.success()).map(drop).ok_or_else(|| "the systemd of this user does not answer, and the limits of all jobs together are its".to_string())
}

/// Room for a box beside the others. The one that asks holds the file behind it while its box stands; what a job wants stands in the file.
pub struct Room {
    file: PathBuf,
    _held: fs::File,
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
    }
}

/// Waits until the memory of the slice has room for `limits` beside the boxes that stand.
pub fn room(folder: &Path, name: &str, limits: Limits, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<Room, String> {
    room_in(memory_mb().unwrap_or(0) / 2, folder, name, limits.memory, std::time::Duration::from_secs(3), stop, say)
}

/// The same for `wants` of `all` megabytes. One alone always has room.
pub fn room_in(all: u64, folder: &Path, name: &str, wants: u64, again: std::time::Duration, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<Room, String> {
    crate::private::make_folder(folder).map_err(|e| crate::fsio::io_error(folder, &e))?;
    let file = folder.join(format!("{name}.wants"));
    let mut told = false;
    loop {
        let taken = crate::fsio::locked(&folder.join("room"), || {
            let mut sum = 0;
            for entry in fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|end| end == "wants") && *path != file) {
                match crate::fsio::lock_file(&entry)? {
                    // nobody holds it: its azci is gone
                    Some(_) => drop(fs::remove_file(&entry)),
                    None => sum += fs::read_to_string(&entry).ok().and_then(|text| text.trim().parse::<u64>().ok()).unwrap_or(all),
                }
            }
            if sum > 0 && sum + wants > all {
                return Ok(None);
            }
            let held = crate::fsio::lock_file(&file)?.ok_or("the job has a box already")?;
            fs::write(&file, wants.to_string()).map_err(|e| crate::fsio::io_error(&file, &e))?;
            Ok(Some(held))
        })?;
        if let Some(held) = taken {
            return Ok(Room { file, _held: held });
        }
        if stop() {
            return Err("the job was cancelled while it waited for room on this machine".to_string());
        }
        if !std::mem::replace(&mut told, true) {
            say(&format!("the native jobs that run have the {all} MB of memory that all together may take: this one waits"));
        }
        std::thread::sleep(again);
    }
}

/// The free room of a disk: megabytes, and the share of its files that are free, in percent.
fn free(folder: &Path) -> Option<(u64, u64)> {
    let megabytes = crate::system::disk_kb(folder)?.1 / 1024;
    #[cfg(unix)]
    let files = crate::system::inodes(folder).map_or(100, |(all, free)| (free * 100).checked_div(all).unwrap_or(100));
    #[cfg(not(unix))]
    let files = 100;
    Some((megabytes, files))
}

/// Whether the disk has room for a box: the most that it may take, less what its folder `own` has already, and what stays free beside it.
pub fn disk_has_room(folder: &Path, limits: Limits, own: &Path) -> Result<(), String> {
    let (megabytes, files) = free(folder).ok_or("the free room of the disk is not known")?;
    if megabytes < limits.disk + FLOOR_MB {
        let more = limits.disk.saturating_sub(taken(&[own.to_path_buf()]).0);
        if megabytes < more + FLOOR_MB {
            return Err(format!("the disk has {megabytes} MB free, and a native job needs {} MB: the {more} MB that it may still take and {FLOOR_MB} MB beside them", more + FLOOR_MB));
        }
    }
    if files < 10 {
        return Err(format!("the disk has room for only {files} percent of its files, and a native job starts at 10"));
    }
    Ok(())
}

/// The bytes and the number of the files below some folders. What cannot be read counts nothing.
fn taken(folders: &[PathBuf]) -> (u64, u64) {
    let (mut bytes, mut files, mut todo) = (0u64, 0u64, folders.to_vec());
    while let Some(at) = todo.pop() {
        for entry in fs::read_dir(&at).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            files += 1;
            if meta.is_dir() {
                todo.push(entry.path());
            } else {
                bytes += on_disk(&meta);
            }
        }
    }
    (bytes >> 20, files)
}

#[cfg(unix)]
fn on_disk(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    // a file with two names counts once for each of them in part
    meta.blocks() * 512 / meta.nlink().max(1)
}

#[cfg(not(unix))]
fn on_disk(meta: &fs::Metadata) -> u64 {
    meta.len()
}

/// Looks while a box runs whether it is over its limits of disk, files and log.
pub struct Watch {
    pub limits: Limits,
    folders: Vec<PathBuf>,
    log: PathBuf,
    /// The free megabytes at the last count of its files.
    free: u64,
    counted: std::time::Instant,
    looked: std::time::Instant,
}

/// How often the free room is asked, and how often the files are counted without a sign that they grew.
const LOOK_S: u64 = 2;
const COUNT_S: u64 = 120;

impl Watch {
    pub fn new(limits: Limits, folders: Vec<PathBuf>, log: PathBuf) -> Watch {
        let free = folders.first().and_then(|folder| free(folder)).map_or(0, |(megabytes, _)| megabytes);
        let now = std::time::Instant::now();
        Watch { limits, folders, log, free, counted: now, looked: now }
    }

    /// Why the job has to end.
    pub fn over(&mut self) -> Option<String> {
        if self.looked.elapsed().as_secs() < LOOK_S {
            return None;
        }
        self.looked = std::time::Instant::now();
        let (megabytes, files) = free(self.folders.first()?)?;
        if megabytes < FLOOR_MB || files < 5 {
            return Some(format!("the disk is nearly full ({megabytes} MB free): the job was ended before the files of the others broke"));
        }
        if fs::metadata(&self.log).is_ok_and(|meta| meta.len() >> 20 >= self.limits.log) {
            return Some(format!("its log is over the {} MB that a native job may print", self.limits.log));
        }
        // counting costs: when the disk has lost a tenth of what the box may take, and every two minutes
        if self.free.saturating_sub(megabytes) <= self.limits.disk / 10 && self.counted.elapsed().as_secs() < COUNT_S {
            return None;
        }
        (self.free, self.counted) = (megabytes, std::time::Instant::now());
        let (bytes, files) = taken(&self.folders);
        if bytes > self.limits.disk {
            return Some(format!("its files take {bytes} MB, over the {} MB that it may take", self.limits.disk));
        }
        (files > self.limits.files).then(|| format!("it has {files} files, over the {} that it may have", self.limits.files))
    }
}

#[cfg(test)]
#[path = "own_limits_test.rs"]
mod tests;
