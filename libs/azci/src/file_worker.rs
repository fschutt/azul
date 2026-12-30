//! azci handles the files of strangers in a process of its own, which the system locks to the folders of that one task.
//!
//! A repository, an archive and a job bring names of files that somebody else chose. The code that copies them follows no link and asks the disk about each
//! name (`step_read`, `step_place`, `disk_names`, `safe_tar`). When that code has a fault, a name can lead to `~/.ssh/config`. So azci starts itself once
//! more for the task, as `azci __files`, and that process closes the lock before it reads the first name:
//!
//! ```text
//! azci                                               azci __files
//!   makes the rules: read src and README.md,
//!   write the folder of the job
//!   starts it, with an empty environment       ->    closes the lock, tries to open the folder "/"
//!   waits at most 10 s                         <-    Locked
//!   sends the names (or the archive)           ->    copies
//!   prints the notes                           <-    Entries(120), Note("..."), Done
//! ```
//!
//! | Task | reads | writes |
//! |---|---|---|
//! | [`Worker::copy_in`] | the entries of the checkout that git knows, never `.git` | the folder of the job |
//! | [`Worker::unpack`] | the archive, which azci opens | one folder |
//! | [`Worker::copy_back`] | the folder of the job | the folders of the person that the results name |
//! | [`Worker::pack`], [`Worker::pack_known`] | the folder of the job, or the checkout as above | the stream, which azci opens |
//!
//! In that process there is no network, no key, no other program and no signal to another process. What it says is read as the word of a stranger: each line
//! and all lines together have a limit, and the texts are cleaned when they are printed.
//!
//! # What the lock does not hold
//!
//! - The names of the files in `.git`, and of those that git does not know, can be listed on Linux where the folder above them is opened entry by entry.
//!   What is in them stays closed.
//! - A repository inside of an output folder of the person: Linux cannot close a folder in an open one. `step_place` refuses its `.git`.
//! - A file that comes into an open folder after azci asked git.
//! - Without the lock (`engine_lock = "off"`, or Windows, where azci has none yet) the same code runs in azci itself. The state of the machine says so.

use std::{
    ffi::OsString,
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{
    engine_lock::{Lock, Setting},
    job::Store,
    known_files::{Known, Opens},
    mesh::settings,
    safe_tar::{self, Limits, NotPacked, Odd, Rule, Unpacked},
    step_read::{self, Stands},
};

#[cfg(target_os = "linux")]
#[path = "file_worker_linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "file_worker_mac.rs"]
mod system;
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "file_worker_start.rs"]
mod start;

/// The word that starts the process.
pub const WORD: &str = "__files";

/// What the code that copies tells while it works.
pub(crate) enum Tell {
    /// It begins with the next entry.
    Entry,
    /// A line for the person, for example that a link was left out.
    Note(String),
}

/// Prints the notes, for code that runs in azci itself.
pub(crate) fn aloud(tell: Tell) {
    match tell {
        Tell::Entry => {}
        Tell::Note(line) => crate::say(&line),
    }
}

/// An open file, pipe or stream as a file of its own, for the process that reads or writes it.
#[cfg(unix)]
pub(crate) fn handle(of: &impl std::os::fd::AsFd) -> Result<File, String> {
    of.as_fd().try_clone_to_owned().map(File::from).map_err(|e| format!("the stream of the files: {e}"))
}

#[cfg(windows)]
pub(crate) fn handle(of: &impl std::os::windows::io::AsHandle) -> Result<File, String> {
    of.as_handle().try_clone_to_owned().map(File::from).map_err(|e| format!("the stream of the files: {e}"))
}

/// What is to be done. The folders stand beside it, because a path can be no text.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum Order {
    CopyIn,
    Unpack { mask: u32, limits: Limits, rule: Rule },
    CopyBack,
    Pack { odd: Odd },
}

/// Does the order. `names` are the ones to copy or to pack, `stream` is the archive, `out` takes the archive that is made.
fn act(order: Order, folders: &[PathBuf], names: &[String], stream: Option<File>, out: Option<File>, tell: &mut dyn FnMut(Tell)) -> Result<Unpacked, NotPacked> {
    let nothing = Unpacked::default();
    let missing = || NotPacked::File("the order for the files is not whole".to_string());
    match (order, folders, stream, out) {
        (Order::CopyIn, [from, to], _, _) => crate::runner::copy_files(from, to, names, tell).map(|()| nothing).map_err(NotPacked::File),
        (Order::CopyBack, [from, to], _, _) => crate::runner::copy_made(from, to, names, tell).map(|()| nothing).map_err(NotPacked::File),
        (Order::Unpack { mask, limits, rule }, [to], Some(stream), _) => {
            safe_tar::unpack_told(BufReader::with_capacity(1 << 16, stream), to, mask, limits, rule, tell).map_err(NotPacked::File)
        }
        (Order::Pack { odd }, [from], _, Some(out)) => safe_tar::pack_told(from, names, odd, out, tell).map(|()| nothing),
        (Order::CopyIn | Order::CopyBack | Order::Unpack { .. } | Order::Pack { .. }, _, _, _) => Err(missing()),
    }
}

/// What the process may do in a folder.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code, reason = "a system without the lock runs the order in azci itself"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum May {
    Read,
    Write,
}

/// A folder that the process gets.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code, reason = "a system without the lock runs the order in azci itself"))]
#[derive(Debug)]
struct Place<'a> {
    folder: &'a Path,
    may: May,
    /// The entries below it that are open; `None` is the whole folder.
    only: Option<Opens>,
}

impl<'a> Place<'a> {
    fn whole(folder: &'a Path, may: May) -> Place<'a> {
        Place { folder, may, only: None }
    }
}

/// How this machine handles the files of strangers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Worker {
    lock: Lock,
}

/// How long the process may be silent.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code, reason = "a system without the lock runs the order in azci itself"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Patience {
    /// The files lie on a disk of this machine.
    AtMost(Duration),
    /// The other end of the stream can be a slow connection.
    AsLongAsTheStream,
}

/// The largest file of a task fits into it on a disk that writes 50 MB a second.
const ON_A_DISK: Patience = Patience::AtMost(Duration::from_secs(600));

impl Worker {
    /// The one of this machine. Where the system has no lock, no file of a stranger is touched, unless the owner of the machine switched the lock off.
    pub fn of(store: &Store) -> Result<Worker, String> {
        Worker::with(settings::load(store).jobs_engine_lock.unwrap_or_default())
    }

    fn with(setting: Setting) -> Result<Worker, String> {
        Lock::with(setting).map(|lock| Worker { lock }).map_err(|why| format!("azci copies and unpacks files only in a process that the system locks to their folders. {why}"))
    }

    /// The one of a machine with the lock.
    #[cfg(test)]
    pub fn locked() -> Worker {
        Worker::with(Setting::On).expect("this system has the lock")
    }

    /// Copies the files of a checkout into the folder `to` of a job.
    pub fn copy_in(self, known: &Known, to: &Path) -> Result<(), String> {
        let only = known.opens();
        told_open(known.top(), &only);
        let places = [Place { folder: known.top(), may: May::Read, only: Some(only) }, Place::whole(to, May::Write)];
        self.run(Order::CopyIn, &places, known.files(), None, None, ON_A_DISK).map(drop).map_err(file)
    }

    /// Unpacks the tar stream `stream` into the folder `to`.
    pub(crate) fn unpack(self, stream: File, to: &Path, mask: u32, limits: Limits, rule: Rule) -> Result<Unpacked, String> {
        self.run(Order::Unpack { mask, limits, rule }, &[Place::whole(to, May::Write)], &[], Some(stream), None, Patience::AsLongAsTheStream).map_err(file)
    }

    /// Copies what a job made at `names` below `work` into the folder `to` of the person.
    ///
    /// The lock opens folders, so a file at the top of `to` would need all of it, `.git` too. azci copies such a file itself: its name has one part, and
    /// what is read is the open file.
    pub fn copy_back(self, work: &Path, to: &Path, names: &[String]) -> Result<(), String> {
        let (deep, at_the_top): (Vec<String>, Vec<String>) = names.iter().cloned().partition(|name| name.contains('/'));
        crate::runner::copy_made(work, to, &at_the_top, &mut aloud)?;
        if deep.is_empty() {
            return Ok(());
        }
        let mut open: Vec<String> = deep.iter().filter_map(|name| name.split('/').next()).filter(|first| !matches!(*first, "" | "." | "..")).map(str::to_string).collect();
        open.sort_unstable();
        open.dedup();
        for folder in &open {
            // where the job has no folder of that name, the copy ends with the reason
            if matches!(step_read::below(work, folder)?, Stands::Folder(_)) && std::fs::symlink_metadata(to.join(folder)).is_err() {
                crate::step_place::make_below(to, folder, crate::step_place::Whose::Person)?;
            }
        }
        let only = Opens { open, listed: vec![String::new()], too_many: Vec::new() };
        let places = [Place::whole(work, May::Read), Place { folder: to, may: May::Write, only: Some(only) }];
        self.run(Order::CopyBack, &places, &deep, None, None, ON_A_DISK).map(drop).map_err(file)
    }

    /// Packs `names` of the folder `from` as a tar stream into `out`.
    pub(crate) fn pack(self, from: &Path, names: &[String], odd: Odd, out: &File) -> Result<(), NotPacked> {
        self.pack_in(Place::whole(from, May::Read), names, odd, out)
    }

    /// Packs files of a checkout: all that git knows, or the ones that the line of a step names (`@send=App.app`).
    pub(crate) fn pack_known(self, known: &Known, names: &[String], odd: Odd, out: &File) -> Result<(), NotPacked> {
        let only = known.opens_for(names);
        told_open(known.top(), &only);
        self.pack_in(Place { folder: known.top(), may: May::Read, only: Some(only) }, names, odd, out)
    }

    fn pack_in(self, from: Place<'_>, names: &[String], odd: Odd, out: &File) -> Result<(), NotPacked> {
        let out = out.try_clone().map_err(|e| NotPacked::Stream(e.to_string()))?;
        self.run(Order::Pack { odd }, &[from], names, None, Some(out), Patience::AsLongAsTheStream).map(drop)
    }

    /// The folders of `places` are those of the order, in its sequence.
    fn run(self, order: Order, places: &[Place<'_>], names: &[String], stream: Option<File>, out: Option<File>, patience: Patience) -> Result<Unpacked, NotPacked> {
        match self.lock {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Lock::Linux { .. } | Lock::Mac => start::run(self.lock, order, places, names, stream, out, patience),
            // no such lock is made there
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            Lock::Linux { .. } | Lock::Mac => Err(NotPacked::File("this system has no lock for the files".to_string())),
            Lock::Off | Lock::NotBuilt => {
                let _ = patience;
                let folders: Vec<PathBuf> = places.iter().map(|place| place.folder.to_path_buf()).collect();
                act(order, &folders, names, stream, out, &mut aloud)
            }
        }
    }
}

/// The text of an error where nobody else reads the stream.
fn file(why: NotPacked) -> String {
    let (NotPacked::File(why) | NotPacked::Stream(why)) = why;
    why
}

/// Says which folders of a large project are open as a whole, although git does not know all of their files.
fn told_open(top: &Path, only: &Opens) {
    const SHOWN: usize = 5;
    if only.too_many.is_empty() {
        return;
    }
    let first: Vec<String> = only.too_many.iter().take(SHOWN).map(|folder| top.join(folder).display().to_string()).collect();
    let rest = only.too_many.len().saturating_sub(SHOWN);
    let more = if rest == 0 { String::new() } else { format!(" and {rest} more") };
    crate::say(&format!("the process that copies the files can also read those that git does not know in {}{more}: the project has too many entries for a rule each. It copies only what git knows", first.join(", ")));
}

/// Whether azci was started as the process that handles files. The first look of the program, before it opens anything.
#[must_use]
pub fn is_call(first: Option<&std::ffi::OsStr>) -> bool {
    first == Some(std::ffi::OsStr::new(WORD))
}

/// The process itself. `words` stand behind [`WORD`].
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[must_use]
pub fn serve(words: &[OsString]) -> ExitCode {
    // the lock holds the thread that closes it, so there must be no other
    #[cfg(target_os = "linux")]
    if std::fs::read_dir("/proc/self/task").map_or(0, Iterator::count) != 1 {
        eprintln!("AzCI: the process for the files has more than one thread");
        return ExitCode::FAILURE;
    }
    start::inside(words)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
#[must_use]
pub fn serve(_words: &[OsString]) -> ExitCode {
    eprintln!("AzCI: this system has no lock for the process that handles files");
    ExitCode::FAILURE
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "file_worker_test.rs"]
mod tests;
