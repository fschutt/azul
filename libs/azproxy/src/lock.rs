//! One writer at a time in the folder of azproxy. AzWorkspace and the command line write the same folder (the networks, the
//! records of the proxies, the servers, the host keys), so a write takes the file `<home>/lock` first and puts it back after.
//!
//! ```text
//! azproxy-lock 1
//! pid 4711
//! start 83647212
//! program azproxy 0.1.0
//! ```
//!
//! The file is made with `create_new`, so exactly one program holds it. It names the process and the moment that process
//! started (a pid alone is reused): a lock whose process is gone, or whose pid now belongs to another process, is taken over
//! and the write goes on. A lock whose process is alive is waited on for [`WAIT`] (5 seconds); then the program stops with
//! one line, `the folder is in use by PROGRAM (process N); try again`, and exit code 75.
//!
//! The lock is held for one write and is not re-entrant: a program that takes it while it holds it waits for itself and
//! then stops with that line. How the start of a process is read: `/proc/PID/stat` on Linux, `ps -o lstart=` on the other
//! Unix systems, `tasklist` on Windows (which cannot say when a process started, so only the pid is compared there). Where it
//! cannot be read the lock is treated as held by a living process: a lock is never taken over on a guess, and the
//! sentence names the file for a person to remove.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};

use crate::strict::Lines;

/// The first line of the lock file.
pub const LOCK_HEADER: &str = "azproxy-lock 1";
/// The name of the lock file in the folder.
pub const LOCK_FILE: &str = "lock";
/// How long a program waits for a lock that a living process holds.
pub const WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(50);
/// A lock file that names nobody (it is empty or damaged) is taken over when it is this old. A file that is younger may be one
/// that its writer has made and not yet filled.
const UNREADABLE_AFTER: Duration = Duration::from_secs(60);
/// The start of a process on a system that cannot say.
const UNKNOWN: &str = "unknown";

/// Who holds the lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    /// What tells this process from another that gets the same pid later.
    pub start: String,
    /// The program, as it names itself (`azproxy 0.1.0`, `AzWorkspace 0.1.0`).
    pub program: String,
}

impl Holder {
    fn to_text(&self) -> String {
        format!("{LOCK_HEADER}\npid {}\nstart {}\nprogram {}\n", self.pid, self.start, self.program)
    }

    /// The holder named by the text of a lock file; `None` for a file that does not name one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Holder> {
        let mut lines = Lines::new("a lock file", text, LOCK_HEADER).ok()?;
        let pid = lines.line("pid").ok()?.parse().ok()?;
        let start = lines.line("start").ok()?.to_string();
        let program = lines.line("program").ok()?.to_string();
        lines.end().ok()?;
        Some(Holder { pid, start, program })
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

/// The process `pid`.
#[cfg(all(unix, not(target_os = "linux")))]
#[must_use]
pub fn process(pid: u32) -> Process {
    match std::process::Command::new("ps").args(["-o", "lstart=", "-p", &pid.to_string()]).output() {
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

/// Whether the process that `holder` names is no longer the one that took the lock.
fn holder_is_gone(holder: &Holder) -> bool {
    match process(holder.pid) {
        Process::Gone => true,
        Process::Running(start) => !(start == holder.start || start == UNKNOWN || holder.start == UNKNOWN),
    }
}

/// The lock, held until it is dropped.
#[derive(Debug)]
pub struct HomeLock {
    path: PathBuf,
    text: String,
}

impl Drop for HomeLock {
    fn drop(&mut self) {
        // Only a lock that is still this one: a lock that was taken over is not the business of the one that lost it.
        if fs::read_to_string(&self.path).is_ok_and(|now| now == self.text) {
            let _ = fs::remove_file(&self.path);
        }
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

fn is_old(path: &Path) -> bool {
    fs::metadata(path).and_then(|meta| meta.modified()).ok().and_then(|time| SystemTime::now().duration_since(time).ok()).is_some_and(|age| age >= UNREADABLE_AFTER)
}

/// Takes a lock over whose holder is gone: removed only when it still says what it said when it was judged, so a lock that
/// another program has just taken over is not removed again.
fn take_over(path: &Path, judged: &str) -> Result<(), Failure> {
    match fs::read_to_string(path) {
        Ok(now) if now == judged => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(Failure::io(&path.display().to_string(), &error)),
        },
        _ => Ok(()),
    }
}

/// Takes the lock of the folder `dir`, as `program` (the name it shows to the program that finds the lock held).
///
/// # Errors
///
/// A failure (75, `home-in-use`) with the line above when a living process holds the lock for longer than `wait`; (74) when the
/// folder or the file cannot be made.
pub fn acquire(dir: &Path, program: &str, wait: Duration) -> Result<HomeLock, Failure> {
    perm::make_private_dir(dir)?;
    let pid = std::process::id();
    let start = match process(pid) {
        Process::Running(start) => start,
        Process::Gone => UNKNOWN.to_string(),
    };
    let text = Holder { pid, start, program: clean(program) }.to_text();
    let path = dir.join(LOCK_FILE);
    let began = Instant::now();
    loop {
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(text.as_bytes()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(Failure::io(&path.display().to_string(), &error));
                }
                return Ok(HomeLock { path, text });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        }
        let held = match fs::read_to_string(&path) {
            Ok(held) => held,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        };
        let holder = Holder::parse(&held);
        let stale = match &holder {
            Some(holder) => holder_is_gone(holder),
            None => is_old(&path),
        };
        if stale {
            take_over(&path, &held)?;
            continue;
        }
        if began.elapsed() >= wait {
            return Err(in_use(holder.as_ref()));
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
#[path = "lock_test.rs"]
mod tests;
