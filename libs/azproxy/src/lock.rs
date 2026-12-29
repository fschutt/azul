//! One writer at a time in the folder of azproxy. AzWorkspace and the command line write the same folder (the networks, the
//! records of the proxies, the servers, the host keys), so a write takes the lock of the file `<home>/lock` first and lets it go after.
//!
//! The lock is the lock of the operating system on that file (`File::try_lock`): exactly one open handle holds it, and the system lets
//! it go when the handle is closed or the process ends, however it ends. A program that was killed leaves no lock behind, so no program
//! has to judge whether a holder is alive, and no lock is ever taken over. The file stays in the folder and holds one thing for a
//! person to read, the holder:
//!
//! ```text
//! azproxy-lock 1
//! pid 4711
//! program azproxy 0.1.0
//! ```
//!
//! A lock that a living process holds is waited on for [`WAIT`] (5 seconds); then the program stops with one line, `the folder is in
//! use by PROGRAM (process N); try again`, and exit code 75. The lock is held for one write and is not re-entrant: a program that
//! takes it while it holds it waits for itself and then stops with that line.
//!
//! What is read, changed and written back needs more than the lock of one write: two programs that read the same text write one after the other,
//! and the second one takes back what the first one did. Such a change holds its [`turn`] from before the reading until after the writing.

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
pub const LOCK_HEADER: &str = "azproxy-lock 1";
/// The name of the lock file in the folder.
pub const LOCK_FILE: &str = "lock";
/// How long a program waits for a lock that a living process holds.
pub const WAIT: Duration = Duration::from_secs(5);
/// How this program names itself in a lock.
pub const OWN_NAME: &str = concat!("azproxy ", env!("CARGO_PKG_VERSION"));
const POLL: Duration = Duration::from_millis(50);
/// The most bytes of a lock file that are read: the file names one holder in a few lines.
const MAX_LOCK_BYTES: u64 = 4096;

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

/// What can be told about a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Process {
    Gone,
    /// It is there, or the system cannot say.
    Running,
}

/// The process `pid`.
#[cfg(target_os = "linux")]
#[must_use]
pub fn process(pid: u32) -> Process {
    if Path::new("/proc/self/stat").exists() && !Path::new(&format!("/proc/{pid}/stat")).exists() { Process::Gone } else { Process::Running }
}

/// The program that knows the processes, by its full path: a name that the shell looks up in `PATH` could be another program
/// (every system this runs on has `ps` in `/bin`).
#[cfg(all(unix, not(target_os = "linux")))]
const PS_PROGRAM: &str = "/bin/ps";

/// The process `pid`.
#[cfg(all(unix, not(target_os = "linux")))]
#[must_use]
pub fn process(pid: u32) -> Process {
    match std::process::Command::new(PS_PROGRAM).args(["-o", "pid=", "-p", &pid.to_string()]).output() {
        Ok(output) if String::from_utf8_lossy(&output.stdout).trim().is_empty() => Process::Gone,
        Ok(_) | Err(_) => Process::Running,
    }
}

/// The process `pid`.
#[cfg(windows)]
#[must_use]
pub fn process(pid: u32) -> Process {
    match azlin_start_mode::no_console_window(&mut std::process::Command::new("tasklist")).args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]).output() {
        Ok(output) if !String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\"")) => Process::Gone,
        Ok(_) | Err(_) => Process::Running,
    }
}

/// The process `pid`.
#[cfg(not(any(unix, windows)))]
#[must_use]
pub fn process(_pid: u32) -> Process {
    Process::Running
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
    file.seek(SeekFrom::Start(0)).map_err(|error| io(&error))?;
    let text = Holder { pid: std::process::id(), program: clean(program) }.to_text();
    file.set_len(0).map_err(|error| io(&error))?;
    file.write_all(text.as_bytes()).map_err(|error| io(&error))?;
    Ok(HomeLock { file })
}

/// What one program changes at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing<'a> {
    /// The network of this name and its signed list, in the folder of the owner.
    Network(&'a str),
    /// The mail server of a site, in the folder of the site.
    MailServer,
    /// The count of the mails of the previews that went to nobody, in the folder of the site.
    HeldMails,
}

impl Thing<'_> {
    /// The folder of its lock. No network has a name with an `@`.
    fn folder(self) -> String {
        match self {
            Thing::Network(name) => name.to_string(),
            Thing::MailServer => "@mail-server".to_string(),
            Thing::HeldMails => "@held-mails".to_string(),
        }
    }

    fn words(self) -> String {
        match self {
            Thing::Network(name) => format!("the network {name} is being changed"),
            Thing::MailServer => "the mail server of the site is being changed".to_string(),
            Thing::HeldMails => "the mails of the previews are being counted".to_string(),
        }
    }
}

/// Whose turn it is to change `thing`, which lies in the folder `root`. It is taken before the reading and held until what was changed is written.
///
/// # Errors
///
/// As [`acquire`], with what is being changed in the sentence.
pub fn turn(root: &Path, thing: Thing<'_>, program: &str, wait: Duration) -> Result<HomeLock, Failure> {
    acquire(&root.join("turns").join(thing.folder()), program, wait).map_err(|failure| match failure.code.as_str() {
        "home-in-use" => Failure { message: format!("{}: {}", thing.words(), failure.message), ..failure },
        _ => failure,
    })
}

#[cfg(test)]
#[path = "lock_test.rs"]
mod tests;
