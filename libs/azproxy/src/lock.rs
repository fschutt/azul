//! One writer at a time in the folder of azproxy. AzWorkspace and the command line write the same folder (the networks, the
//! records of the proxies, the servers, the host keys), so a write takes the lock of the file `<home>/lock` first and lets it go after.
//!
//! The lock is the lock of the operating system on that file (`File::try_lock`): exactly one open handle holds it, and the system lets
//! it go when the handle is closed or the process ends, however it ends. A program that was killed leaves no lock behind, so no program
//! has to judge whether a holder is alive, and no lock is ever taken over. The file stays in the folder and holds one thing for a
//! person to read, the holder:
//!
//! ```text
//! azproxy-lock 2
//! pid 4711
//! program azproxy 0.1.0
//! ```
//!
//! A lock file of the first format (`azproxy-lock 1`, which an older azproxy keeps: the file is the lock) is read, not taken over. When the
//! process it names is gone, the file becomes one of format 2 and one line on the standard error says so; when that process lives, the
//! program stops with the line `the folder is in use by PROGRAM (process N), an older azproxy that locks by file; try again when it has
//! ended`, and exit code 75.
//!
//! A lock that a living process holds is waited on for [`WAIT`] (5 seconds); then the program stops with one line, `the folder is in
//! use by PROGRAM (process N); try again`, and exit code 75. The lock is held for one write and is not re-entrant: a program that
//! takes it while it holds it waits for itself and then stops with that line.

use std::{
    fs::{self, File, TryLockError},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    time::{Duration, Instant},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};

use crate::strict::Lines;

/// The first line of the lock file.
pub const LOCK_HEADER: &str = "azproxy-lock 2";
/// The first line of the lock file of the older format, where the file itself was the lock.
pub const OLD_LOCK_HEADER: &str = "azproxy-lock 1";
/// The name of the lock file in the folder.
pub const LOCK_FILE: &str = "lock";
/// How long a program waits for a lock that a living process holds.
pub const WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(50);
/// The most bytes of a lock file that are read: the file names one holder in a few lines.
const MAX_LOCK_BYTES: u64 = 4096;
/// The start of a process on a system that cannot say.
const UNKNOWN: &str = "unknown";

/// Who holds the lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    /// The program, as it names itself (`azproxy 0.1.0`, `AzWorkspace 0.1.0`).
    pub program: String,
}

impl Holder {
    fn to_text(&self) -> String {
        format!("{LOCK_HEADER}\npid {}\nprogram {}\n", self.pid, self.program)
    }

    /// The holder named by the text of a lock file; `None` for a file that does not name one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Holder> {
        let mut lines = Lines::new("a lock file", text, LOCK_HEADER).ok()?;
        let pid = lines.line("pid").ok()?.parse().ok()?;
        let program = lines.line("program").ok()?.to_string();
        lines.end().ok()?;
        Some(Holder { pid, program })
    }
}

/// What a lock file of the older format says.
enum Older {
    /// The file is none of the older format.
    No,
    /// The file is of the older format and its process is gone (or the pid belongs to another process now), or it is damaged.
    Stale(String),
    /// The file is of the older format and its process may be alive: it holds the folder.
    Alive(Holder),
}

/// Reads the text of a lock file as one of the older format: `azproxy-lock 1`, `pid N`, `start TOKEN`, `program NAME`.
fn older(text: &str) -> Older {
    if text.lines().next() != Some(OLD_LOCK_HEADER) {
        return Older::No;
    }
    let read = || -> Option<(Holder, String)> {
        let mut lines = Lines::new("a lock file", text, OLD_LOCK_HEADER).ok()?;
        let pid = lines.line("pid").ok()?.parse().ok()?;
        let start = lines.line("start").ok()?.to_string();
        let program = lines.line("program").ok()?.to_string();
        lines.end().ok()?;
        Some((Holder { pid, program: clean(&program) }, start))
    };
    let Some((holder, start)) = read() else {
        return Older::Stale("it is damaged".to_string());
    };
    if holder.pid == std::process::id() {
        return Older::Stale(format!("process {} is this one", holder.pid));
    }
    match process(holder.pid) {
        Process::Gone => Older::Stale(format!("{} (process {}) has ended", holder.program, holder.pid)),
        Process::Running(now) if now == start || now == UNKNOWN || start == UNKNOWN => Older::Alive(holder),
        Process::Running(_) => Older::Stale(format!("{} (process {}) has ended and its number belongs to another process", holder.program, holder.pid)),
    }
}

/// What can be told about a process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Process {
    /// There is no such process.
    Gone,
    /// There is one, and this is what tells it from a later process with the same pid (`unknown` when the system cannot say).
    Running(String),
}

/// The process `pid`.
#[cfg(target_os = "linux")]
#[must_use]
pub fn process(pid: u32) -> Process {
    if !Path::new("/proc/self/stat").exists() {
        return Process::Running(UNKNOWN.to_string());
    }
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        // The name of the program is in parentheses and may hold any character; the start is the 20th word after it.
        Ok(text) => Process::Running(text.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(19)).unwrap_or(UNKNOWN).to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Process::Gone,
        Err(_) => Process::Running(UNKNOWN.to_string()),
    }
}

/// The program that tells when a process started, by its full path: a name that the shell looks up in `PATH` could be another program
/// (every system this runs on has `ps` in `/bin`).
#[cfg(all(unix, not(target_os = "linux")))]
const PS_PROGRAM: &str = "/bin/ps";

/// The process `pid`.
#[cfg(all(unix, not(target_os = "linux")))]
#[must_use]
pub fn process(pid: u32) -> Process {
    match std::process::Command::new(PS_PROGRAM).args(["-o", "lstart=", "-p", &pid.to_string()]).output() {
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if text.is_empty() {
                Process::Gone
            } else {
                Process::Running(text.chars().filter(|c| !c.is_control()).collect())
            }
        }
        Err(_) => Process::Running(UNKNOWN.to_string()),
    }
}

/// The process `pid`.
#[cfg(windows)]
#[must_use]
pub fn process(pid: u32) -> Process {
    match std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]).output() {
        Ok(output) if String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\"")) => Process::Running(UNKNOWN.to_string()),
        Ok(_) => Process::Gone,
        Err(_) => Process::Running(UNKNOWN.to_string()),
    }
}

/// The process `pid`.
#[cfg(not(any(unix, windows)))]
#[must_use]
pub fn process(_pid: u32) -> Process {
    Process::Running(UNKNOWN.to_string())
}

/// The lock, held until it is dropped.
#[derive(Debug)]
pub struct HomeLock {
    file: File,
}

impl Drop for HomeLock {
    fn drop(&mut self) {
        // The name of the holder goes first and the lock with the handle: a reader that finds the lock free finds no name beside it.
        let _ = self.file.set_len(0);
        let _ = self.file.unlock();
    }
}

fn clean(program: &str) -> String {
    let text: String = program.chars().filter(|c| !c.is_control()).take(80).collect();
    if text.is_empty() {
        "a program".to_string()
    } else {
        text
    }
}

fn in_use(holder: Option<&Holder>) -> Failure {
    let by = match holder {
        Some(holder) => format!("{} (process {})", holder.program, holder.pid),
        None => "another program".to_string(),
    };
    Failure::new(exit::TRY_LATER, "home-in-use", format!("the folder is in use by {by}; try again"))
}

fn open(path: &Path) -> Result<File, Failure> {
    if fs::symlink_metadata(path).is_ok_and(|named| named.file_type().is_symlink()) {
        return Err(link_failure(path, "is a link"));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
    check_not_a_link(path, &file)?;
    Ok(file)
}

/// The lock file is the file that the folder names, not a link to another one: the folder is private, and a link in it would make
/// the program lock and write a file of someone else's. The check is made on the file that was opened (the same device and file number
/// as what the path names now), so a link that is put there between the two steps is found as well.
fn link_failure(path: &Path, why: &str) -> Failure {
    Failure::new(exit::REFUSED, "lock-link", format!("{} {why}: the lock file of a folder is a plain file that the program made", path.display()))
}

fn check_not_a_link(path: &Path, file: &File) -> Result<(), Failure> {
    let refuse = |why: &str| link_failure(path, why);
    let named = fs::symlink_metadata(path).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
    if named.file_type().is_symlink() || !named.file_type().is_file() {
        return Err(refuse("is a link or not a file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata().map_err(|error| Failure::io(&path.display().to_string(), &error))?;
        if (opened.dev(), opened.ino()) != (named.dev(), named.ino()) {
            return Err(refuse("changed while it was opened"));
        }
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

/// Whether a program holds the lock of the folder `dir` now. A folder with no lock file is not held.
#[must_use]
pub fn held(dir: &Path) -> bool {
    let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(dir.join(LOCK_FILE)) else { return false };
    !matches!(file.try_lock(), Ok(()))
}

/// Takes the lock of the folder `dir`, as `program` (the name it shows to the program that finds the lock held).
///
/// # Errors
///
/// A failure (75, `home-in-use`) with the line above when a living process holds the lock for longer than `wait`; (74) when the
/// folder or the file cannot be made.
pub fn acquire(dir: &Path, program: &str, wait: Duration) -> Result<HomeLock, Failure> {
    perm::make_private_dir(dir)?;
    let path = dir.join(LOCK_FILE);
    let io = |error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    let mut file = open(&path)?;
    let began = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(io(&error)),
        }
        if began.elapsed() >= wait {
            let mut held = String::new();
            let _ = (&mut file).take(MAX_LOCK_BYTES).read_to_string(&mut held);
            return Err(in_use(Holder::parse(&held).as_ref()));
        }
        std::thread::sleep(POLL);
    }
    let mut before = String::new();
    let _ = (&mut file).take(MAX_LOCK_BYTES).read_to_string(&mut before);
    match older(&before) {
        Older::No => {}
        Older::Stale(why) => {
            let _ = writeln!(std::io::stderr(), "azproxy: the lock file {} of an older azproxy ({why}) is replaced by one of format 2", path.display());
        }
        Older::Alive(holder) => {
            return Err(Failure::new(exit::TRY_LATER, "home-in-use", format!("the folder is in use by {} (process {}), an older azproxy that locks by file; try again when it has ended", holder.program, holder.pid)));
        }
    }
    file.seek(SeekFrom::Start(0)).map_err(|error| io(&error))?;
    let text = Holder { pid: std::process::id(), program: clean(program) }.to_text();
    file.set_len(0).map_err(|error| io(&error))?;
    file.write_all(text.as_bytes()).map_err(|error| io(&error))?;
    Ok(HomeLock { file })
}

#[cfg(test)]
#[path = "lock_test.rs"]
mod tests;
