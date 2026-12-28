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

use crate::own_end::{Limit, NoBox};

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
    /// Files that one program has open. The kernel counts the handles that are on their way through sockets for each user of the machine, up to this
    /// number and one message (253) more: with less than 1,024 of both, programs of the person that may have 1,024 open still send theirs.
    pub open: u64,
    /// In MB.
    pub log: u64,
    pub minutes: u64,
}

/// The names in a setting, in the order of the fields.
static NAMES: [&str; 8] = ["cpus", "memory", "disk", "files", "processes", "open", "log", "minutes"];
/// What stays free beside the most that a box may take, and below which a running one ends, in MB.
pub const FLOOR_MB: u64 = 5 * 1024;
/// The hundredths of the files that a disk can have which are free before a box starts.
pub const FILES_FREE: u64 = 10;
/// The slice that all boxes stand in.
pub const SLICE: &str = "azci.slice";

impl Limits {
    /// What a box gets.
    pub fn small() -> Limits {
        Limits { cpus: 2, memory: 4096, disk: 10 * 1024, files: 500_000, processes: 512, open: 768, log: 50, minutes: 60 }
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

    /// The limits of a job on this machine: those of the approved line, at least the small ones, within what the machine gives.
    pub fn here(line: Limits) -> Result<Limits, String> {
        let set = |name: &str| std::env::var(name).unwrap_or_default();
        let memory = memory_mb().ok_or("the memory of this machine is not known, so a native job gets no limit and does not start")?;
        let most = Limits::most(std::thread::available_parallelism().map_or(1, |n| n.get() as u64), memory).with(&set("AZCI_NATIVE_MOST")).map_err(|why| format!("AZCI_NATIVE_MOST: {why}"))?;
        let small = Limits::small().with(&set("AZCI_NATIVE_LIMITS")).map_err(|why| format!("AZCI_NATIVE_LIMITS: {why}"))?;
        Ok(line.at_least(small).within(most))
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

/// The line that a job begins with when this machine gives it less than the approved line asks for, and `None` when it gives all of it. The job starts with
/// what there is: it does not wait for a larger machine.
pub fn less_text(mut asked: Limits, mut given: Limits) -> Option<String> {
    let less: Vec<String> = NAMES
        .iter()
        .zip(asked.fields().into_iter().zip(given.fields()))
        .filter(|(_, (asked, given))| given < asked)
        .map(|(name, (asked, given))| format!("{name} {given} instead of {asked}{}", if matches!(*name, "memory" | "disk" | "log") { " MB" } else { "" }))
        .collect();
    (!less.is_empty()).then(|| format!("this machine is smaller than azci.json asks for: the job gets {}", less.join(", ")))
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

/// For whom a box asks for memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// The person at this machine: such a job waits as long as it takes, and one alone always has room.
    Person,
    /// Another member of the network. It waits this long, and what a small box needs stays free beside it: the last place is the person's.
    Member { wait: std::time::Duration },
}

impl For {
    /// What stays free beside a box, in MB.
    fn keeps_free(self) -> u64 {
        match self {
            For::Person => 0,
            For::Member { .. } => Limits::small().memory,
        }
    }
}

/// Whether this machine can ever give a box with these limits to a job of another member.
pub fn fits_a_member(limits: Limits) -> Result<(), NoBox> {
    fits_in(memory_mb().unwrap_or(0) / 2, limits.memory)
}

fn fits_in(all: u64, wants: u64) -> Result<(), NoBox> {
    let needs = wants.saturating_add(Limits::small().memory);
    if needs > all { Err(NoBox::LastIsThePersons { all, needs }) } else { Ok(()) }
}

/// Waits until the memory of the slice has room for `limits` beside the boxes that stand.
pub fn room(folder: &Path, name: &str, limits: Limits, whom: For, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<Room, NoBox> {
    room_in(memory_mb().unwrap_or(0) / 2, folder, name, limits.memory, whom, std::time::Duration::from_secs(3), stop, say)
}

/// The same for `wants` of `all` megabytes.
#[allow(clippy::too_many_arguments)]
pub fn room_in(all: u64, folder: &Path, name: &str, wants: u64, whom: For, again: std::time::Duration, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<Room, NoBox> {
    let most = match whom {
        For::Person => None,
        For::Member { wait } => {
            fits_in(all, wants)?;
            Some(wait)
        }
    };
    let began = std::time::Instant::now();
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
                    None => sum = fs::read_to_string(&entry).ok().and_then(|text| text.trim().parse::<u64>().ok()).unwrap_or(all).saturating_add(sum),
                }
            }
            if sum > 0 && wants.saturating_add(sum).saturating_add(whom.keeps_free()) > all {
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
            return Err(NoBox::Cancelled);
        }
        if let Some(wait) = most.filter(|wait| began.elapsed() >= *wait) {
            return Err(NoBox::NoMemoryFor { minutes: wait.as_secs() / 60 });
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

/// Whether the disk has room for a box: the most that it may take, less what its folder `own` has already, and what stays free beside it. `folder`
/// is the one of the boxes.
pub fn disk_has_room(folder: &Path, limits: Limits, own: &Path) -> Result<(), NoBox> {
    let (megabytes, files) = free(folder).ok_or("the free room of the disk is not known")?;
    if megabytes < limits.disk + FLOOR_MB {
        let more = limits.disk.saturating_sub(taken(&[own.to_path_buf()], u64::MAX).map_or(0, |(there, _)| there));
        if megabytes < more + FLOOR_MB {
            return Err(NoBox::Disk { free: megabytes, needs: more + FLOOR_MB });
        }
    }
    if files < FILES_FREE {
        return Err(NoBox::FewFiles { percent: files });
    }
    Ok(())
}

/// The megabytes and the number of the files below some folders, counted until there are more files than `most`. In a box there is one user, this one: a
/// folder that a job closed against it opens for the look. What cannot be read then is an error, never nothing.
pub fn taken(folders: &[PathBuf], most: u64) -> Result<(u64, u64), String> {
    let (mut bytes, mut files, mut todo) = (0u64, 0u64, folders.to_vec());
    while let Some(at) = todo.pop() {
        let _opened = Opened::new(&at)?;
        let entries = match fs::read_dir(&at) {
            // what went while it was counted takes nothing
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => continue,
            other => other.map_err(|e| crate::fsio::io_error(&at, &e))?,
        };
        for entry in entries.flatten() {
            files += 1;
            match entry.metadata() {
                Ok(meta) if meta.is_dir() => todo.push(entry.path()),
                // a file with two names counts for each of them in part
                Ok(meta) => bytes += on_disk(&meta) / names(&meta),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(crate::fsio::io_error(&entry.path(), &e)),
            }
        }
        if files > most {
            break;
        }
    }
    Ok((bytes >> 20, files))
}

/// A folder that nobody may read is open while this lives, and has its mode again after it. A link is not followed.
struct Opened {
    #[cfg(unix)]
    closed: Option<(fs::File, u32)>,
}

impl Opened {
    #[cfg(not(target_os = "linux"))]
    fn new(_: &Path) -> Result<Opened, String> {
        Ok(Opened {
            #[cfg(unix)]
            closed: None,
        })
    }

    #[cfg(target_os = "linux")]
    fn new(at: &Path) -> Result<Opened, String> {
        use std::os::{fd::AsRawFd, unix::fs::{MetadataExt, PermissionsExt}};
        let Ok(folder) = crate::system::place_of(at, 0) else { return Ok(Opened { closed: None }) };
        let mode = folder.metadata().map_err(|e| crate::fsio::io_error(at, &e))?.mode() & 0o7777;
        if mode & 0o500 == 0o500 {
            return Ok(Opened { closed: None });
        }
        fs::set_permissions(format!("/proc/self/fd/{}", folder.as_raw_fd()), fs::Permissions::from_mode(mode | 0o500)).map_err(|e| crate::fsio::io_error(at, &e))?;
        Ok(Opened { closed: Some((folder, mode)) })
    }
}

#[cfg(target_os = "linux")]
impl Drop for Opened {
    fn drop(&mut self) {
        use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
        if let Some((folder, mode)) = &self.closed {
            // drop: the folder of a job stays open for this user, and only the job had closed it
            let _ = fs::set_permissions(format!("/proc/self/fd/{}", folder.as_raw_fd()), fs::Permissions::from_mode(*mode));
        }
    }
}

/// Where a box writes.
#[derive(Clone, Default)]
pub struct Writes {
    /// The folder of the boxes.
    pub boxes: PathBuf,
    /// Its own folders: all that is in them counts.
    pub own: Vec<PathBuf>,
    /// The folders that it shares with other jobs, and what they had when it began: only more counts.
    pub shared: Vec<PathBuf>,
    pub begun: (u64, u64),
}

/// The name of the file in the folder of a box that says which shared folders it writes to.
pub const WRITER: &str = "writes-to";

impl Writes {
    /// What is in its own folders, and by how much the shared ones have grown.
    fn count(&self, most: u64) -> Result<[(u64, u64); 2], String> {
        let own = taken(&self.own, most)?;
        let (shared, files) = taken(&self.shared, most.saturating_add(self.begun.1))?;
        Ok([own, (shared.saturating_sub(self.begun.0), files.saturating_sub(self.begun.1))])
    }

    /// How many boxes write to the same shared folders now, this one among them.
    fn writers(&self) -> u64 {
        let same = |entry: &fs::DirEntry| fs::read_to_string(entry.path().join(WRITER)).is_ok_and(|text| text == self.name());
        (fs::read_dir(self.boxes.join("run")).into_iter().flatten().flatten().filter(same).count() as u64).max(1)
    }

    /// The word for the shared folders, for the file [`WRITER`].
    pub fn name(&self) -> String {
        self.shared.iter().map(|folder| folder.display().to_string()).collect::<Vec<_>>().join("\n")
    }
}

/// Whether so much is over a limit. One box answers for what grows in the shared folders; when `writers` have written there side by side, nobody knows who
/// did, and all of them may let it grow by as much as they may take together.
fn is_over(own: u64, shared: u64, writers: u64, most: u64) -> Option<u64> {
    let together = if writers > 1 { shared > most.saturating_mul(writers) } else { own.saturating_add(shared) > most };
    (own > most || together).then_some(own.saturating_add(shared))
}

/// The bytes that a file takes on the disk: one with holes is longer than that.
#[cfg(unix)]
pub fn on_disk(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
pub fn on_disk(meta: &fs::Metadata) -> u64 {
    meta.len()
}

/// How many names a file has.
#[cfg(unix)]
fn names(meta: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::nlink(meta).max(1)
}

#[cfg(not(unix))]
fn names(_meta: &fs::Metadata) -> u64 {
    1
}

/// Looks while a box runs whether it is over its limits of disk, files and log.
pub struct Watch {
    pub limits: Limits,
    writes: Writes,
    log: PathBuf,
    /// The count of its files that goes on, beside the looks at the free room and at the log.
    count: Option<std::thread::JoinHandle<Result<[(u64, u64); 2], String>>>,
    /// The most boxes that wrote to the shared folders at a time.
    writers: u64,
    /// What it is over: that stays, so that no step runs after it.
    over: Option<Limit>,
    /// The free megabytes at the last count of its files.
    free: u64,
    counted: std::time::Instant,
    looked: std::time::Instant,
}

/// How often the free room is asked, and how often the files are counted without a sign that they grew.
const LOOK_S: u64 = 2;
const COUNT_S: u64 = 120;

impl Watch {
    pub fn new(limits: Limits, writes: Writes, log: PathBuf) -> Watch {
        let free = free(&writes.boxes).map_or(0, |(megabytes, _)| megabytes);
        let now = std::time::Instant::now();
        Watch { limits, writes, log, count: None, writers: 1, over: None, free, counted: now, looked: now }
    }

    /// The limit that the job is over, when it is over one.
    pub fn over(&mut self) -> Option<Limit> {
        if self.over.is_none() {
            self.over = self.look();
        }
        self.over.clone()
    }

    fn look(&mut self) -> Option<Limit> {
        if self.looked.elapsed().as_secs() < LOOK_S {
            return None;
        }
        self.looked = std::time::Instant::now();
        let Some((megabytes, files)) = free(&self.writes.boxes) else { return Some(Limit::NotCounted("the free room of the disk is not known".to_string())) };
        self.writers = self.writers.max(self.writes.writers());
        if megabytes < FLOOR_MB || files < 5 {
            return Some(Limit::MachineFull { megabytes, percent_of_files: files });
        }
        if fs::metadata(&self.log).is_ok_and(|meta| meta.len() >> 20 >= self.limits.log) {
            return Some(Limit::Log { megabytes: self.limits.log });
        }
        // counting costs: when the disk has lost a tenth of what the box may take, and every two minutes
        let due = self.free.saturating_sub(megabytes) > self.limits.disk / 10 || self.counted.elapsed().as_secs() >= COUNT_S;
        if self.count.is_none() && due {
            let (writes, most) = (self.writes.clone(), self.limits.files);
            match std::thread::Builder::new().name("azci-count".to_string()).spawn(move || writes.count(most)) {
                Ok(count) => (self.count, self.free) = (Some(count), megabytes),
                Err(e) => return Some(Limit::NotCounted(e.to_string())),
            }
        }
        let count = self.count.take_if(|count| count.is_finished())?;
        self.counted = std::time::Instant::now();
        let [own, shared] = match count.join().unwrap_or_else(|_| Err("the count ended".to_string())) {
            Ok(found) => found,
            Err(why) => return Some(Limit::NotCounted(why)),
        };
        if let Some(takes) = is_over(own.0, shared.0, self.writers, self.limits.disk) {
            return Some(Limit::Disk { takes, most: self.limits.disk });
        }
        is_over(own.1, shared.1, self.writers, self.limits.files).map(|has| Limit::Files { has, most: self.limits.files })
    }
}

#[cfg(test)]
#[path = "own_limits_test.rs"]
mod tests;
