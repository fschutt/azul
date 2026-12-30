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
//! | [`Worker::copy_back`], [`Worker::copy_results`] | the folder of the job | the folders of the person that the results name |
//! | [`Worker::pack`], [`Worker::pack_known`] | the folder of the job, or the checkout as above | the stream, which azci opens |
//! | [`Worker::take`] | the folder of the job | the folder of one artifact |
//! | [`Worker::move_into`] | the folder of one artifact | its folder among the artifacts that are kept |
//! | [`Worker::give`] | the folder of one artifact | the folder of the job |
//! | [`Worker::hand_over`] | the files of a run | the folders of its jobs in the folder that the person named |
//! | [`Worker::keep`], [`Worker::bring`] | the paths of the job that the cache keeps | the entry of the cache, and the other way |
//! | [`Worker::archive`] | the outputs of a step | the stream, which azci opens |
//! | [`Worker::unarchive`] | that archive | one new folder |
//! | [`Worker::tree`] | the stream, which azci makes | the folder of the job |
//! | [`Worker::look`], [`Worker::walk`], [`Worker::first_with`], [`Worker::names`], [`Worker::hash_files`] | the folder of the job, or the outputs in it | nothing: azci gets names and digests |
//! | [`Worker::texts`] | the folder of the job | the stream, which azci opens |
//!
//! That process has no network, starts no other program and signals no other process. Its environment is empty. Only [`Worker::first_with`] sends it
//! secrets: those of the job whose files it searches. They come over its stdin, as every list of names, so no list of processes shows them. What it says is
//! read as the word of a stranger: each line and all lines together have a limit, and the texts are cleaned when they are printed.
//!
//! # What the lock does not hold
//!
//! - The names of the files in `.git`, and of those that git does not know, can be listed on Linux where the folder above them is opened entry by entry.
//!   What is in them stays closed.
//! - A repository inside of an output folder of the person: Linux cannot close a folder in an open one. `step_place` refuses its `.git`.
//! - A file that comes into an open folder after azci asked git.
//! - Without the lock (`engine_lock = "off"`, or Windows, where azci has none yet) the same code runs in azci itself. The state of the machine says so.
//!   On Windows the engine is refused meanwhile, so only native jobs and jobs for other machines get their files this way.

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
    artifact_files::{self, Handed, Taken},
    cache_step::{self, FileInfo, StepEntry},
    dircache,
    engine_lock::{Lock, Refusal, Setting},
    job::Store,
    job_run::plain_relative,
    known_files::{Known, Opens},
    mesh::settings,
    safe_tar::{self, Limits, NotPacked, Odd, Rule, Unpacked},
    step_look::{self, Digest, Found, What},
    step_place::{self, Other, Whose},
    step_read::{self, Stands},
    tree_stream::{self, NotSent, Row},
    upload_paths::{Hidden, Seen},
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
    /// A file that could not be copied, and why ([`AtFault::GoesOn`]).
    Missing(String),
    /// What stands at one name. azci keeps it and prints nothing.
    Found(Found),
    /// The path of a file.
    Name(String),
}

/// Prints the notes, for code that runs in azci itself.
pub(crate) fn aloud(tell: Tell) {
    match tell {
        Tell::Entry | Tell::Found(_) | Tell::Name(_) => {}
        Tell::Note(line) | Tell::Missing(line) => crate::say(&line),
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

/// How the files of a job are laid into a folder that was there before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Lay {
    pub whose: Whose,
    /// What becomes of a link where the job made a folder, for example.
    pub other: Other,
    pub at_fault: AtFault,
}

/// What a file does that cannot be copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum AtFault {
    /// The copy ends with the reason.
    Ends,
    /// The others are copied, and [`Tell::Missing`] names this one.
    GoesOn,
}

/// What is to be done. The folders stand beside it, because a path can be no text.
#[derive(Clone, Debug, Serialize, Deserialize)]
enum Order {
    CopyIn,
    Unpack { mask: u32, limits: Limits, rule: Rule },
    CopyBack(Lay),
    Pack { odd: Odd },
    Take { hidden: Hidden, seen: Seen },
    MoveInto { whose: Whose },
    Give,
    HandOver,
    /// At most so many bytes.
    Keep { most: u64 },
    Bring { most: u64 },
    Archive,
    Unarchive,
    Tree,
    /// What stands at each name. The files have at most so many bytes together.
    Look { digest: Digest, most: u64 },
    /// Everything below the names, at most so many files, and so many bytes in all of them.
    Walk { digest: Digest, most: usize, bytes: u64 },
    /// Whether one of the first `files` names is a file with one of the texts that follow them.
    Holds { files: usize },
    Names,
    /// The digest of the files that match the patterns.
    HashFiles,
    /// Each text has at most so many bytes.
    Texts { most: u64 },
}

/// What came of an order.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Made {
    Files(Unpacked),
    Artifact(Taken),
    /// The number of the file that holds one of the texts.
    Holds(Option<usize>),
    Digest(String),
}

impl Made {
    fn files(self) -> Result<Unpacked, NotPacked> {
        match self {
            Made::Files(files) => Ok(files),
            Made::Artifact(_) | Made::Holds(_) | Made::Digest(_) => Err(not_whole()),
        }
    }
}

fn not_whole() -> NotPacked {
    NotPacked::File("the order for the files, or the answer to it, is not whole".to_string())
}

/// Does the order. `names` are the ones to copy or to pack, and for an artifact its lines or its place; `stream` is the archive, `out` takes the archive
/// that is made.
fn act(order: Order, folders: &[PathBuf], names: &[String], stream: Option<File>, out: Option<File>, tell: &mut dyn FnMut(Tell)) -> Result<Made, NotPacked> {
    let copied = |done: Result<(), String>| done.map(|()| Made::Files(Unpacked::default())).map_err(NotPacked::File);
    let of_bytes = |bytes: u64| Made::Files(Unpacked { bytes, ..Unpacked::default() });
    match (order, folders, names, stream, out) {
        (Order::CopyIn, [from, to], _, _, _) => copied(crate::runner::copy_files(from, to, names, tell)),
        (Order::CopyBack(lay), [from, to], _, _, _) => copied(crate::runner::copy_made(from, to, names, lay, tell)),
        (Order::Unpack { mask, limits, rule }, [to], _, Some(stream), _) => {
            safe_tar::unpack_told(BufReader::with_capacity(1 << 16, stream), to, mask, limits, rule, tell).map(Made::Files).map_err(NotPacked::File)
        }
        (Order::Pack { odd }, [from], _, _, Some(out)) => safe_tar::pack_told(from, names, odd, out, tell).map(|()| Made::Files(Unpacked::default())),
        (Order::Take { hidden, seen }, [work, into], _, _, _) => artifact_files::take(work, into, names, hidden, seen, tell).map(Made::Artifact).map_err(NotPacked::File),
        (Order::MoveInto { whose }, [from, into], [name], _, _) => {
            artifact_files::move_into(from, into, name, whose, tell).map(|of_git| Made::Files(Unpacked { of_git, ..Unpacked::default() })).map_err(NotPacked::File)
        }
        (Order::Give, [from, work], [to], _, _) => copied(artifact_files::give(from, work, to, tell)),
        (Order::HandOver, [from, to], _, _, _) => copied(artifact_files::hand_over(from, to, names, tell)),
        (Order::Keep { most }, [work, data], _, _, _) => dircache::keep(work, data, names, most, tell).map(of_bytes).map_err(NotPacked::File),
        (Order::Bring { most }, [data, work], _, _, _) => dircache::bring(data, work, names, most, tell).map(of_bytes).map_err(NotPacked::File),
        (Order::Archive, [root], [files], _, Some(out)) => copied(serde_json::from_str::<Vec<FileInfo>>(files).map_err(|e| e.to_string()).and_then(|files| cache_step::write_archive(root, &files, &out, tell))),
        (Order::Unarchive, [archive, into], [entry], _, _) => copied(StepEntry::parse(entry).and_then(|entry| cache_step::unpack(archive, into, &entry, tell))),
        (Order::Tree, [to], _, Some(stream), _) => copied(tree_stream::receive(BufReader::with_capacity(1 << 16, stream), to, tell)),
        (Order::Look { digest, most }, [root], _, _, _) => copied(step_look::look(root, names, digest, most, tell)),
        (Order::Walk { digest, most, bytes }, [root], _, _, _) => copied(step_look::walk(root, names, digest, most, bytes, tell)),
        (Order::Holds { files }, [root], _, _, _) if files <= names.len() => {
            let (files, values) = names.split_at(files);
            step_look::holds(root, files, values, tell).map(Made::Holds).map_err(NotPacked::File)
        }
        (Order::Names, [root], _, _, _) => copied(cache_step::names_below(root, tell)),
        (Order::HashFiles, [root], _, _, _) => dircache::digest_below(root, names, tell).map(Made::Digest).map_err(NotPacked::File),
        (Order::Texts { most }, [root], _, _, Some(out)) => copied(tree_stream::send_texts(root, names, most, out)),
        (
            Order::CopyIn | Order::CopyBack(_) | Order::Unpack { .. } | Order::Pack { .. } | Order::Take { .. } | Order::MoveInto { .. } | Order::Give | Order::Keep { .. } | Order::Bring { .. } | Order::Archive | Order::Unarchive | Order::Tree
            | Order::HandOver | Order::Look { .. } | Order::Walk { .. } | Order::Holds { .. } | Order::Names | Order::HashFiles | Order::Texts { .. },
            _, _, _, _,
        ) => Err(not_whole()),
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

    /// These entries of it, for example `out/web`, and the names in the folders above each. An empty one is the whole folder.
    fn entries(folder: &'a Path, may: May, open: Vec<String>) -> Place<'a> {
        if open.iter().any(String::is_empty) {
            return Place::whole(folder, may);
        }
        let mut listed: Vec<String> = open.iter().flat_map(|name| name.match_indices('/').map(|(at, _)| name[..at].to_string())).chain([String::new()]).collect();
        listed.sort_unstable();
        listed.dedup();
        Place { folder, may, only: Some(Opens { open, listed, too_many: Vec::new() }) }
    }
}

/// How this machine handles the files of strangers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Worker {
    held: Held,
}

/// What holds the process that handles them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    By(Lock),
    /// By nothing: azci has no lock for this system, for example Windows. Native jobs and jobs for other machines need their files there, so azci copies
    /// them itself, and [`Worker::warning`] says so. An engine is refused there ([`Refusal::NoneForThisSystem`]).
    NoLockForThisSystem,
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
    /// The one of this machine. A Linux without Landlock and a Mac without `sandbox-exec` touch no file of a stranger, unless the owner of the machine
    /// switched the lock off.
    pub fn of(store: &Store) -> Result<Worker, String> {
        Worker::with(settings::load(store).jobs_engine_lock.unwrap_or_default())
    }

    fn with(setting: Setting) -> Result<Worker, String> {
        Worker::held_by(Lock::with(setting))
    }

    fn held_by(lock: Result<Lock, Refusal>) -> Result<Worker, String> {
        match lock {
            Ok(lock) => Ok(Worker { held: Held::By(lock) }),
            Err(Refusal::NoneForThisSystem) => Ok(Worker { held: Held::NoLockForThisSystem }),
            Err(why @ (Refusal::NoLandlock | Refusal::NoSandboxExec)) => Err(format!("azci copies and unpacks files only in a process that the system locks to their folders. {why}")),
        }
    }

    /// The line for the state of a machine that has no lock for the copying of files. With `engine_lock = "off"` the line of the engine says it.
    pub fn warning(self) -> Option<&'static str> {
        match self.held {
            Held::By(_) => None,
            Held::NoLockForThisSystem => Some("The copying of files runs WITHOUT a lock: AzCI has none for this system"),
        }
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
        self.run(Order::CopyIn, &places, known.files(), None, None, ON_A_DISK, &mut aloud).map(drop).map_err(file)
    }

    /// Unpacks the tar stream `stream` into the folder `to`.
    pub(crate) fn unpack(self, stream: File, to: &Path, mask: u32, limits: Limits, rule: Rule) -> Result<Unpacked, String> {
        let order = Order::Unpack { mask, limits, rule };
        self.run(order, &[Place::whole(to, May::Write)], &[], Some(stream), None, Patience::AsLongAsTheStream, &mut aloud).and_then(Made::files).map_err(file)
    }

    /// Copies what a job made at `names` below `work` into the folder `to` of the person. A folder of the job takes the place of a link.
    pub fn copy_back(self, work: &Path, to: &Path, names: &[String]) -> Result<(), String> {
        self.copy_results(work, to, names, Lay { whose: Whose::Person, other: Other::Goes, at_fault: AtFault::Ends }, &mut aloud)
    }

    /// The same with the rules of `lay`.
    ///
    /// The lock opens folders, so a file at the top of a folder of the person would need all of it, `.git` too. azci copies such a file itself: its name has
    /// one part, and what is read is the open file.
    pub(crate) fn copy_results(self, work: &Path, to: &Path, names: &[String], lay: Lay, tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
        if lay.whose == Whose::Azci {
            return self.run(Order::CopyBack(lay), &[Place::whole(work, May::Read), Place::whole(to, May::Write)], names, None, None, ON_A_DISK, tell).map(drop).map_err(file);
        }
        let (deep, at_the_top): (Vec<String>, Vec<String>) = names.iter().cloned().partition(|name| name.contains('/'));
        crate::runner::copy_made(work, to, &at_the_top, lay, tell)?;
        if deep.is_empty() {
            return Ok(());
        }
        let mut open: Vec<String> = deep.iter().filter_map(|name| name.split('/').next()).filter(|first| !matches!(*first, "" | "." | "..")).map(str::to_string).collect();
        open.sort_unstable();
        open.dedup();
        for folder in &open {
            // where the job has no folder of that name, the copy ends with the reason
            if matches!(step_read::below(work, folder)?, Stands::Folder(_)) && std::fs::symlink_metadata(to.join(folder)).is_err() {
                step_place::make_below(to, folder, Whose::Person)?;
            }
        }
        let places = [Place::whole(work, May::Read), Place::entries(to, May::Write, open)];
        self.run(Order::CopyBack(lay), &places, &deep, None, None, ON_A_DISK, tell).map(drop).map_err(file)
    }

    /// Copies the files that the lines of an `upload-artifact` take into the new folder `into`.
    pub(crate) fn take(self, work: &Path, into: &Path, lines: &[String], hidden: Hidden, seen: Seen) -> Result<Taken, String> {
        let places = [Place::whole(work, May::Read), Place::whole(into, May::Write)];
        match self.run(Order::Take { hidden, seen }, &places, lines, None, None, ON_A_DISK, &mut aloud).map_err(file)? {
            Made::Artifact(taken) => Ok(taken),
            Made::Files(_) | Made::Holds(_) | Made::Digest(_) => Err(file(not_whole())),
        }
    }

    /// Moves everything in the folder `from` of azci to `name` in the folder `into`, or into that folder itself where `name` is empty. The answer is how many
    /// files of a `.git` stayed out of a folder of the person.
    pub(crate) fn move_into(self, from: &Path, into: &Path, name: &str, whose: Whose) -> Result<usize, String> {
        make_named(into)?;
        let to = if name.is_empty() {
            // a file at the top would need the whole folder open, so azci moves it itself
            let mut folders = Vec::new();
            for (path, kind) in artifact_files::all_in(from)?.into_iter().filter(|(path, _)| !path.contains('/')) {
                match kind {
                    artifact_files::Kind::File => step_place::place_below(into, &path, &from.join(&path), whose)?,
                    artifact_files::Kind::Folder => {
                        step_place::make_below(into, &path, whose)?;
                        folders.push(path);
                    }
                }
            }
            if folders.is_empty() {
                return Ok(0);
            }
            Place::entries(into, May::Write, folders)
        } else {
            // refuses a link of that name
            step_place::make_below(into, name, whose)?;
            match whose {
                Whose::Azci => Place::whole(into, May::Write),
                Whose::Person => Place::entries(into, May::Write, vec![name.to_string()]),
            }
        };
        let done = self.run(Order::MoveInto { whose }, &[Place::whole(from, May::Write), to], &[name.to_string()], None, None, ON_A_DISK, &mut aloud);
        done.and_then(Made::files).map(|files| files.of_git).map_err(file)
    }

    /// Copies the files of an artifact into the folder `to` below the folder `work` of a job. An empty `to` is that folder itself.
    pub(crate) fn give(self, from: &Path, work: &Path, to: &str) -> Result<(), String> {
        // `--assume` can name a link to the folder
        let from = from.canonicalize().map_err(|e| crate::fsio::io_error(from, &e))?;
        let places = [Place::whole(&from, May::Read), Place::whole(work, May::Write)];
        self.run(Order::Give, &places, &[to.to_string()], None, None, ON_A_DISK, &mut aloud).map(drop).map_err(file)
    }

    /// Copies `files` of the folder `from` below the folder `to` that the person named, each into a folder there. The answer is with the names of the ones that
    /// are in their place, also when one of the others failed.
    pub(crate) fn hand_over(self, from: &Path, to: &Path, files: &[Handed]) -> (Vec<String>, Result<(), String>) {
        let mut placed = Vec::new();
        let done = (|| {
            let folders: std::collections::BTreeSet<&str> = files.iter().filter_map(|file| file.to.split_once('/')).map(|(folder, _)| folder).collect();
            make_named(to)?;
            // the person may name a link to a folder; below it no link is followed
            let to = &to.canonicalize().map_err(|e| crate::fsio::io_error(to, &e))?;
            for folder in &folders {
                // refuses a link of that name
                step_place::make_below(to, folder, Whose::Person)?;
            }
            let lines = files.iter().map(serde_json::to_string).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
            let places = [Place::whole(from, May::Read), Place::entries(to, May::Write, folders.into_iter().map(str::to_string).collect())];
            let done = self.run(Order::HandOver, &places, &lines, None, None, ON_A_DISK, &mut |tell| match tell {
                Tell::Name(name) => placed.push(name),
                Tell::Entry | Tell::Note(_) | Tell::Missing(_) | Tell::Found(_) => aloud(tell),
            });
            done.map(drop).map_err(file)
        })();
        (placed, done)
    }

    /// Copies `paths` of the folder of a job into the folder `data` of an entry of the cache, each below its number. The answer is how many bytes it were.
    pub(crate) fn keep(self, work: &Path, data: &Path, paths: &[(usize, String)], most: u64) -> Result<u64, String> {
        let open = paths.iter().map(|(_, path)| path.clone()).collect();
        let places = [Place::entries(work, May::Read, open), Place::whole(data, May::Write)];
        self.run(Order::Keep { most }, &places, &dircache::numbered(paths), None, None, ON_A_DISK, &mut aloud).and_then(Made::files).map(|files| files.bytes).map_err(file)
    }

    /// The way back. Every path is a folder that is there.
    pub(crate) fn bring(self, data: &Path, work: &Path, paths: &[(usize, String)], most: u64) -> Result<u64, String> {
        let open = paths.iter().map(|(_, path)| path.clone()).collect();
        let places = [Place::whole(data, May::Read), Place::entries(work, May::Write, open)];
        self.run(Order::Bring { most }, &places, &dircache::numbered(paths), None, None, ON_A_DISK, &mut aloud).and_then(Made::files).map(|files| files.bytes).map_err(file)
    }

    /// Writes `files`, which lie in `outputs` below `root`, as an archive of the step cache into `out`.
    pub(crate) fn archive(self, root: &Path, outputs: &[String], files: &[FileInfo], out: File) -> Result<(), String> {
        let list = serde_json::to_string(files).map_err(|e| e.to_string())?;
        self.run(Order::Archive, &[Place::entries(root, May::Read, outputs.to_vec())], &[list], None, Some(out), ON_A_DISK, &mut aloud).map(drop).map_err(file)
    }

    /// Unpacks an archive of the step cache into the new folder `into`.
    pub(crate) fn unarchive(self, archive: &Path, into: &Path, entry: &StepEntry) -> Result<(), String> {
        let places = [Place::whole(archive, May::Read), Place::whole(into, May::Write)];
        self.run(Order::Unarchive, &places, &[entry.to_text()], None, None, ON_A_DISK, &mut aloud).map(drop).map_err(file)
    }

    /// Writes the files of `rows` into the folder `to`. azci opens each file with `open`, by the number of its row, and sends its bytes: the process cannot read where they come from.
    #[cfg_attr(not(feature = "mesh"), allow(dead_code, reason = "only another machine sends files in this way"))]
    pub(crate) fn tree(self, rows: &[Row], open: &mut (dyn FnMut(usize) -> Result<step_read::Open, String> + Send), to: &Path) -> Result<(), String> {
        let (stream, into) = std::io::pipe().map_err(|e| format!("a pipe for the files: {e}"))?;
        #[cfg(unix)]
        let stream = File::from(std::os::fd::OwnedFd::from(stream));
        #[cfg(windows)]
        let stream = File::from(std::os::windows::io::OwnedHandle::from(stream));
        std::thread::scope(|scope| {
            let sending = scope.spawn(move || tree_stream::send(rows, open, into));
            let done = self.run(Order::Tree, &[Place::whole(to, May::Write)], &[], Some(stream), None, ON_A_DISK, &mut aloud).map(drop).map_err(file);
            match sending.join() {
                // the process only sees that the stream breaks off
                Ok(Err(NotSent::Source(why))) => Err(why),
                Ok(Ok(()) | Err(NotSent::Ended)) => done,
                Err(_) => Err("the files of the job were not sent to their folder".to_string()),
            }
        })
    }

    /// What stands at each of `names` below `root`, in their order. A link on the way to one of them is an error, and one in its place is told.
    /// The files have at most `most` bytes together: the first one over that is an error, and it is not read.
    pub(crate) fn look(self, root: &Path, names: &[String], digest: Digest, most: u64) -> Result<Vec<What>, String> {
        let mut found = Vec::with_capacity(names.len());
        self.finds(Order::Look { digest, most }, Place::whole(root, May::Read), names, &mut |one| {
            let asked = names.get(found.len()) == Some(&one.path);
            found.push(one.what);
            asked
        })?;
        if found.len() == names.len() { Ok(found) } else { Err(file(not_whole())) }
    }

    /// Everything at and below `starts` that is no folder, at most `most` entries with `bytes` in all of them. Only these are open in `root`.
    pub(crate) fn walk(self, root: &Path, starts: &[String], digest: Digest, most: usize, bytes: u64) -> Result<Vec<Found>, String> {
        let mut found = Vec::new();
        self.finds(Order::Walk { digest, most, bytes }, Place::entries(root, May::Read, starts.to_vec()), starts, &mut |one| {
            let asked = found.len() < most && plain_relative(&one.path) && cache_step::under_outputs(&one.path, starts);
            found.push(one);
            asked
        })?;
        Ok(found)
    }

    /// Runs an order that tells of entries. `take` says whether azci asked for this one: a process that somebody has taken over can say anything.
    fn finds(self, order: Order, root: Place<'_>, names: &[String], take: &mut dyn FnMut(Found) -> bool) -> Result<(), String> {
        if names.is_empty() {
            return Ok(());
        }
        let mut fits = true;
        let done = self.run(order, &[root], names, None, None, ON_A_DISK, &mut |tell| match tell {
            Tell::Found(one) => fits = fits && one.what.is_plain() && take(one),
            Tell::Entry | Tell::Note(_) | Tell::Missing(_) | Tell::Name(_) => {}
        });
        done.map_err(file)?;
        if fits { Ok(()) } else { Err(file(not_whole())) }
    }

    /// The number of the first of `files` that holds one of `values`, the secrets of the job that made them.
    pub(crate) fn first_with(self, root: &Path, files: &[String], values: &[String]) -> Result<Option<usize>, String> {
        if values.iter().all(String::is_empty) {
            return Ok(None);
        }
        let first: std::collections::BTreeSet<&str> = files.iter().filter_map(|name| name.split('/').next()).collect();
        let open = Place::entries(root, May::Read, first.into_iter().map(str::to_string).collect());
        let names: Vec<String> = files.iter().chain(values).cloned().collect();
        match self.run(Order::Holds { files: files.len() }, &[open], &names, None, None, ON_A_DISK, &mut |_| {}).map_err(file)? {
            Made::Holds(at) if at.is_none_or(|at| at < files.len()) => Ok(at),
            Made::Holds(_) | Made::Files(_) | Made::Artifact(_) | Made::Digest(_) => Err(file(not_whole())),
        }
    }

    /// The paths of the files and links in the folder `root` of a job, as [`cache_step::names_below`] finds them.
    pub(crate) fn names(self, root: &Path) -> Result<Vec<String>, String> {
        let (mut found, mut fits) = (Vec::new(), true);
        let done = self.run(Order::Names, &[Place::whole(root, May::Read)], &[], None, None, ON_A_DISK, &mut |tell| match tell {
            Tell::Name(name) => {
                fits = fits && found.len() < cache_step::MOST_FILES && plain_relative(&name);
                if fits {
                    found.push(name);
                }
            }
            Tell::Entry | Tell::Note(_) | Tell::Missing(_) | Tell::Found(_) => {}
        });
        done.map_err(file)?;
        if fits { Ok(found) } else { Err(file(not_whole())) }
    }

    /// The digest that `hashFiles` gives for these patterns: 64 hex digits, or nothing when no file matches. Nothing else of the files comes to azci.
    pub(crate) fn hash_files(self, root: &Path, patterns: &[String]) -> Result<String, String> {
        // a person may have a link to the checkout
        let root = root.canonicalize().map_err(|e| crate::fsio::io_error(root, &e))?;
        match self.run(Order::HashFiles, &[Place::whole(&root, May::Read)], patterns, None, None, ON_A_DISK, &mut |_| {}).map_err(file)? {
            Made::Digest(digest) if digest.is_empty() || (digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())) => Ok(digest),
            Made::Digest(_) | Made::Files(_) | Made::Artifact(_) | Made::Holds(_) => Err(file(not_whole())),
        }
    }

    /// The texts of the files `names` below `root`, each of at most `most` bytes. azci reads them out of a stream and opens none of them.
    pub(crate) fn texts(self, root: &Path, names: &[String], most: u64) -> Result<Vec<String>, String> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let (from, out) = std::io::pipe().map_err(|e| format!("a pipe for the files: {e}"))?;
        #[cfg(unix)]
        let out = File::from(std::os::fd::OwnedFd::from(out));
        #[cfg(windows)]
        let out = File::from(std::os::windows::io::OwnedHandle::from(out));
        std::thread::scope(|scope| {
            let reading = scope.spawn(move || tree_stream::receive_texts(BufReader::with_capacity(1 << 16, from), names, most));
            let done = self.run(Order::Texts { most }, &[Place::whole(root, May::Read)], names, None, Some(out), ON_A_DISK, &mut aloud).map(drop).map_err(file);
            let texts = reading.join().map_err(|_| "the texts of the files were not read".to_string())?;
            // the reason of the process says more than a stream that breaks off
            done.and(texts)
        })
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
        self.run(Order::Pack { odd }, &[from], names, None, Some(out), Patience::AsLongAsTheStream, &mut aloud).map(drop)
    }

    /// The folders of `places` are those of the order, in its sequence.
    #[allow(clippy::too_many_arguments, reason = "the two streams, the folders and the names are what a task is made of")]
    fn run(self, order: Order, places: &[Place<'_>], names: &[String], stream: Option<File>, out: Option<File>, patience: Patience, tell: &mut dyn FnMut(Tell)) -> Result<Made, NotPacked> {
        match self.held {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Held::By(lock @ (Lock::Linux { .. } | Lock::Mac)) => start::run(lock, order, places, names, stream, out, patience, tell),
            // no such lock is made there
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            Held::By(Lock::Linux { .. } | Lock::Mac) => Err(NotPacked::File("this system has no lock for the files".to_string())),
            Held::By(Lock::Off) | Held::NoLockForThisSystem => {
                let _ = patience;
                let folders: Vec<PathBuf> = places.iter().map(|place| place.folder.to_path_buf()).collect();
                act(order, &folders, names, stream, out, tell)
            }
        }
    }
}

/// Makes a folder that azci or the person named, for example with `--collect results`. What a job calls its files goes below it through `step_place`.
fn make_named(folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| crate::fsio::io_error(folder, &e))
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
