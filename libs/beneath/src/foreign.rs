//! A folder that somebody else can write in.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let of_the_job = azul_testroom::Room::new("beneath-doc");
//! use azlin_beneath::{Foreign, Modes, Rel, Who};
//! let job = Foreign::open(&of_the_job, Who::Job)?;
//! let june = Rel::parse("reports/june.txt")?;
//! job.write(&june, &mut "12 tests".as_bytes(), Modes { file: 0o644, folders: 0o755 })?;
//! let (file, stat) = job.read(&june)?;
//! assert_eq!(stat.size, 8);
//! # Ok(())
//! # }
//! ```
//!
//! A `Foreign` has no way back to a path, so the calls of `std::fs` do not take it. Each example that does not compile is followed by the same
//! with another last line, which does.
//!
//! ```compile_fail,E0599
//! fn take(job: &azlin_beneath::Foreign, to: &std::path::Path) {
//!     let _ = std::fs::copy(job.join("d"), to);
//! }
//! ```
//!
//! ```
//! fn take(job: &azlin_beneath::Foreign, to: &std::path::Path) {
//!     let _ = std::fs::copy(to.join("d"), to);
//! }
//! ```
//!
//! ```compile_fail,E0277
//! fn list(job: &azlin_beneath::Foreign) {
//!     let _ = std::fs::read_dir(job);
//! }
//! ```
//!
//! ```
//! fn list(job: &azlin_beneath::Foreign) {
//!     let _ = job.walk(100, None);
//! }
//! ```
//!
//! ```compile_fail,E0616
//! fn path(job: &azlin_beneath::Foreign) -> &std::path::Path {
//!     &job.opened_by
//! }
//! ```
//!
//! ```
//! fn path(job: &azlin_beneath::Foreign) -> &std::path::Path {
//!     azlin_beneath::start::path_of(job)
//! }
//! ```
//!
//! A text is no checked path:
//!
//! ```compile_fail,E0308
//! fn june(job: &azlin_beneath::Foreign, name: &str) {
//!     let _ = job.read(name);
//! }
//! ```
//!
//! ```
//! fn june(job: &azlin_beneath::Foreign, name: &azlin_beneath::Rel) {
//!     let _ = job.read(name);
//! }
//! ```

use std::{
    ffi::{OsStr, OsString},
    fmt,
    fs::{File, FileTimes},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use crate::{
    name::System,
    random_seed,
    rel::{read, Git, Rel, WhyGit, WhyNot},
    theirs::{self, take_away, Cleared, Folder, Refused, DEEPEST},
    Kind, Stat, Tri,
};

/// Who else can write in a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    /// A step of a CI job: the author of the code that is tested.
    Job,
    /// A website or an app that runs for its owner on our server.
    Site,
    /// Another person or server of the same company, over a shared folder or a mesh.
    Member,
    /// Anybody: an archive, a mail, a checkout with the links of its authors.
    Stranger,
    /// Another program of this machine, which can be taken over without us.
    OtherProgram,
}

impl fmt::Display for Who {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Who::Job => "the folder of a job",
            Who::Site => "the folder of a site",
            Who::Member => "the folder of a member",
            Who::Stranger => "a folder with the files of others",
            Who::OtherProgram => "the folder of another program",
        })
    }
}

/// A step that was not made.
#[derive(Debug)]
pub struct Stopped {
    /// The place below the folder, for a message; empty for the folder itself.
    pub at: String,
    pub who: Who,
    pub why: Refused,
}

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.at.is_empty() {
            write!(f, "{}: {}", self.who, self.why)
        } else {
            write!(f, "{:?} in {}: {}", self.at, self.who, self.why)
        }
    }
}

impl std::error::Error for Stopped {}

/// The kind stays: a caller asks whether the disk is full.
impl From<Stopped> for io::Error {
    fn from(stopped: Stopped) -> io::Error {
        let text = stopped.to_string();
        io::Error::new(io::Error::from(stopped.why).kind(), text)
    }
}

/// The rights of what is made. Windows takes those of the folder above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modes {
    pub file: u32,
    /// For the folders on the way that are missing.
    pub folders: u32,
}

/// What happens to a thing of another kind in the place: a folder where a file comes, a link where a folder comes.
///
/// A file or a link is always replaced by a file or a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// It stays, and the step ends.
    Stays,
    /// It goes, a folder with everything in it.
    Goes,
}

/// The time that a copied file has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Time {
    Now,
    /// That of its source: git and cargo read a file again when its time is another one.
    OfSource,
}

/// How [`Foreign::copy_to`] copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Copying {
    pub over: Over,
    pub time: Time,
    /// The rights of folders that are made.
    pub folders: u32,
    /// The most bytes of a file.
    pub most: u64,
}

/// What [`Foreign::copy_to`] made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copied {
    Folder,
    File { bytes: u64 },
    Link,
}

/// An open folder that somebody else can write in. See the module.
pub struct Foreign {
    held: Folder,
    who: Who,
    opened_by: PathBuf,
}

/// The path is not shown: it would be a way back to one.
impl fmt::Debug for Foreign {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Foreign").field("who", &self.who).finish_non_exhaustive()
    }
}

/// What is done about folders on the way that are missing.
#[derive(Clone, Copy)]
enum Missing {
    Ends,
    Made(u32),
}

/// The open folder that holds the last name of a path.
struct Place<'a> {
    folder: Folder,
    name: &'a OsStr,
}

impl Foreign {
    /// Opens the folder at `path`. `path` is one of ours, up to its last name; a link in the place of the folder itself is refused, because
    /// whoever writes in it may be able to replace it.
    ///
    /// # Errors
    ///
    /// [`Stopped`] with [`Refused::Another`] for a link or a file.
    pub fn open(path: &Path, who: Who) -> Result<Foreign, Stopped> {
        Foreign::of(Folder::open_itself(path), path, who)
    }

    /// Opens a folder that a person named, for example with `--out`. When they named a link to it, that is what they meant.
    ///
    /// # Errors
    ///
    /// As [`Foreign::open`], without the one for a link.
    pub fn open_chosen(path: &Path, who: Who) -> Result<Foreign, Stopped> {
        Foreign::of(Folder::open(path), path, who)
    }

    fn of(held: Result<Folder, Refused>, path: &Path, who: Who) -> Result<Foreign, Stopped> {
        let held = held.map_err(|why| Stopped { at: String::new(), who, why })?;
        Ok(Foreign { held, who, opened_by: path.to_path_buf() })
    }

    #[must_use]
    pub fn who(&self) -> Who {
        self.who
    }

    pub(crate) fn opened_by(&self) -> &Path {
        &self.opened_by
    }

    #[cfg(unix)]
    pub(crate) fn held(&self) -> &Folder {
        &self.held
    }

    fn stopped(&self, at: &Rel, why: Refused) -> Stopped {
        Stopped { at: at.to_string(), who: self.who, why }
    }

    /// The same folder a second time.
    ///
    /// # Errors
    ///
    /// When the system has no handle left.
    pub fn again(&self) -> Result<Foreign, Stopped> {
        Foreign::of(self.held.again(), &self.opened_by, self.who)
    }

    /// Whether the path that this folder was opened by still leads to it. A program of its owner may have renamed it and put something else there.
    ///
    /// Example: a job has the folder `files`. It renames it to `old` and makes the link `files -> /Users/me/.ssh`. All steps of this value still go to
    /// `old`, the folder that was opened, and never to `.ssh`. But whoever starts the next program with the path has to ask here first.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link, [`Refused::Changed`] for another folder, [`Refused::Missing`] when the name is free.
    pub fn still_there(&self) -> Result<(), Stopped> {
        let same = || -> Result<Tri, Refused> { Ok(Folder::open_itself(&self.opened_by)?.itself()?.id().same(&self.held.itself()?.id())) };
        let why = match same() {
            Ok(Tri::Same) => return Ok(()),
            Ok(Tri::Different | Tri::Unknown) => Refused::Changed,
            Err(refused) => refused,
        };
        Err(Stopped { at: String::new(), who: self.who, why })
    }

    /// Gives the file or the folder at `at` these rights, and looks whether it has them then: macOS can say "done" and leave a bit away.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link, and the error of the system for a file that this user may not read.
    #[cfg(unix)]
    pub fn set_rights(&self, at: &Rel, mode: u32) -> Result<(), Stopped> {
        let place = self.place(at, Missing::Ends)?;
        place.set_rights(mode, at.git()).map_err(|why| self.stopped(at, why))
    }

    /// The folder at `at`.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link or a file, there or on the way.
    pub fn folder(&self, at: &Rel) -> Result<Foreign, Stopped> {
        self.below(at, Missing::Ends)
    }

    /// The folder at `at`; those that are missing are made with `mode`.
    ///
    /// # Errors
    ///
    /// As [`Foreign::folder`].
    pub fn folder_made(&self, at: &Rel, mode: u32) -> Result<Foreign, Stopped> {
        self.below(at, Missing::Made(mode))
    }

    fn below(&self, at: &Rel, missing: Missing) -> Result<Foreign, Stopped> {
        let failed = |why| self.stopped(at, why);
        let place = self.place(at, missing)?;
        let held = step(&place.folder, place.name, missing, at.git()).map_err(failed)?;
        Ok(Foreign { held, who: self.who, opened_by: at.names().fold(self.opened_by.clone(), |path, name| path.join(name)) })
    }

    /// Goes to the folder that holds the last name of `at`.
    fn place<'a>(&self, at: &'a Rel, missing: Missing) -> Result<Place<'a>, Stopped> {
        let mut folder = self.held.again().map_err(|why| self.stopped(at, why))?;
        for (deep, name) in at.folders().iter().enumerate() {
            folder = step(&folder, name, missing, at.git()).map_err(|why| {
                let way: Vec<_> = at.names().take(deep + 1).map(OsStr::to_string_lossy).collect();
                Stopped { at: way.join("/"), who: self.who, why }
            })?;
        }
        Ok(Place { folder, name: at.last() })
    }

    /// What is at `at`. A link is a link, whatever it leads to.
    ///
    /// # Errors
    ///
    /// [`Refused::Missing`], or the error of the system.
    pub fn look(&self, at: &Rel) -> Result<Stat, Stopped> {
        self.place(at, Missing::Ends)?.look(at.git()).map_err(|why| self.stopped(at, why))
    }

    /// Opens the plain file at `at` for reading. What is said of it is said of the open file. A file that is still written can be longer than
    /// its size says; whoever copies it takes no more than that.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link, a folder, a named pipe.
    pub fn read(&self, at: &Rel) -> Result<(File, Stat), Stopped> {
        self.place(at, Missing::Ends)?.read(at.git()).map_err(|why| self.stopped(at, why))
    }

    /// The text of the link at `at`. Its author chose it, and it can name any place of this machine.
    ///
    /// # Errors
    ///
    /// The error of the system when there is no link.
    pub fn link_text(&self, at: &Rel) -> Result<OsString, Stopped> {
        let place = self.place(at, Missing::Ends)?;
        place.folder.link_text(place.name).map_err(|why| self.stopped(at, why))
    }

    /// Writes what `from` gives to the file at `at`. The file is written under another name and then renamed, so nobody reads half of it. A file
    /// or a link of that name is replaced.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a folder of that name.
    pub fn write(&self, at: &Rel, from: &mut dyn Read, modes: Modes) -> Result<u64, Stopped> {
        self.place(at, Missing::Made(modes.folders))?.write(from, modes.file, None, Over::Stays, at.git()).map_err(|why| self.stopped(at, why))
    }

    /// Makes the file at `at`, which is not there yet, for writing.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a name that is there, whatever it is.
    pub fn new_file(&self, at: &Rel, modes: Modes) -> Result<File, Stopped> {
        let place = self.place(at, Missing::Made(modes.folders))?;
        place.folder.new_file(place.name, modes.file).map_err(|why| self.stopped(at, why))
    }

    /// Makes a link at `at` with this text. A file or a link of that name is replaced.
    ///
    /// The text is not judged: it can lead out of the folder. No call here follows it, but a program that opens the path does.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a folder of that name, [`Refused::NotPossible`] where the system has no links.
    pub fn link(&self, at: &Rel, text: &OsStr, folders: u32) -> Result<(), Stopped> {
        self.place(at, Missing::Made(folders))?.link(text, Over::Stays, at.git()).map_err(|why| self.stopped(at, why))
    }

    /// Moves a file of ours into the folder. `from` is a path that nobody else can change.
    ///
    /// # Errors
    ///
    /// [`Refused::Io`] of the kind `CrossesDevices` for a file on another disk.
    pub fn move_in(&self, from: &Path, at: &Rel, folders: u32) -> Result<(), Stopped> {
        let failed = |why| self.stopped(at, why);
        let place = self.place(at, Missing::Made(folders))?;
        let (Some(above), Some(name)) = (from.parent(), from.file_name()) else { return Err(failed(Refused::NoName)) };
        let above = if above.as_os_str().is_empty() { Path::new(".") } else { above };
        place.free(Over::Stays, at.git()).map_err(failed)?;
        Folder::open(above).and_then(|above| above.rename(name, &place.folder, place.name)).map_err(failed)
    }

    /// Gives the entry at `at` the place `to` in the folder `other`. A file or a link there is replaced.
    ///
    /// # Errors
    ///
    /// [`Refused::Io`] of the kind `CrossesDevices` for a folder on another disk.
    pub fn rename(&self, at: &Rel, other: &Foreign, to: &Rel) -> Result<(), Stopped> {
        let here = self.place(at, Missing::Ends)?;
        here.look(at.git()).map_err(|why| self.stopped(at, why))?;
        let there = other.place(to, Missing::Ends)?;
        there.not_git(to.git()).map_err(|why| other.stopped(to, why))?;
        here.folder.rename(here.name, &there.folder, there.name).map_err(|why| self.stopped(at, why))
    }

    /// Takes away the file, the link or the empty folder at `at`. What a link leads to stays.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a folder with something in it.
    pub fn remove(&self, at: &Rel) -> Result<(), Stopped> {
        let place = self.place(at, Missing::Ends)?;
        let stat = place.look(at.git()).map_err(|why| self.stopped(at, why))?;
        take_away(&place.folder, place.name, stat.kind).map_err(|why| self.stopped(at, why))
    }

    /// Takes away what is at `at` with everything in it, with `most` steps at the most ([`Folder::clear`]).
    ///
    /// # Errors
    ///
    /// The first step that the system refused; what was taken away until then is gone.
    pub fn clear(&self, at: &Rel, most: usize) -> Result<Cleared, Stopped> {
        let place = self.place(at, Missing::Ends)?;
        place.look(at.git()).map_err(|why| self.stopped(at, why))?;
        place.folder.clear(place.name, most).map_err(|why| self.stopped(at, why))
    }

    /// Takes away everything in the folder, with `most` steps at the most; the folder stays. A name that is no [`Rel`] goes too, for example `end.`
    /// on Windows, and so does a `.git`.
    ///
    /// # Errors
    ///
    /// The first step that the system refused; what was taken away until then is gone.
    pub fn empty(&self, most: usize) -> Result<Cleared, Stopped> {
        self.held.empty(most).map_err(|why| Stopped { at: String::new(), who: self.who, why })
    }

    /// Copies one entry to the place `to` in the folder `target`: a file with its rights, a link as a link, a folder without what is in it.
    /// The folders on the way are made. For a tree, call it for each entry of a [`Walk`].
    ///
    /// A link keeps its text, also one that leads out of the folder. So the copy is as little trusted as the source: open it as a [`Foreign`] too,
    /// and give its path to no program that follows links.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a named pipe, a socket or a device, and for a link on the way.
    pub fn copy_to(&self, at: &Rel, target: &Foreign, to: &Rel, how: Copying) -> Result<Copied, Stopped> {
        self.copy(at, None, target, to, how)
    }

    /// As [`Foreign::copy_to`], but only what the caller looked at before, for example in a [`Walk`]. The comparison is made with the open file, so
    /// nobody can change the name after it.
    ///
    /// Example: the walk found the file `report` with one name. Then a program of the job made `report` anew, as a second name of a file elsewhere on
    /// this machine. The numbers of the two files differ, and `report` is not copied.
    ///
    /// # Errors
    ///
    /// [`Refused::Changed`] for another file, or for the same one when somebody wrote to it; otherwise as [`Foreign::copy_to`].
    pub fn copy_same(&self, at: &Rel, was: &Stat, target: &Foreign, to: &Rel, how: Copying) -> Result<Copied, Stopped> {
        self.copy(at, Some(was), target, to, how)
    }

    fn copy(&self, at: &Rel, was: Option<&Stat>, target: &Foreign, to: &Rel, how: Copying) -> Result<Copied, Stopped> {
        let here = self.place(at, Missing::Ends)?;
        let mine = |why| self.stopped(at, why);
        let theirs = |why| target.stopped(to, why);
        // a folder changes when something is put in it, and stays the same folder
        let same = |now: &Stat| match was {
            None => Ok(()),
            Some(was) if was.kind == Kind::Dir && now.same_file(was) => Ok(()),
            Some(was) if was.kind != Kind::Dir && now.unchanged(was) => Ok(()),
            Some(_) => Err(mine(Refused::Changed)),
        };
        let stat = here.look(at.git()).map_err(mine)?;
        match stat.kind {
            Kind::Dir => {
                same(&stat)?;
                let there = target.place(to, Missing::Made(how.folders))?;
                if how.over == Over::Goes {
                    there.free_for_folder(to.git()).map_err(theirs)?;
                }
                step(&there.folder, there.name, Missing::Made(how.folders), to.git()).map_err(theirs)?;
                Ok(Copied::Folder)
            }
            Kind::File => {
                let (file, stat) = here.read(at.git()).map_err(mine)?;
                same(&stat)?;
                if stat.size > how.most {
                    return Err(mine(Refused::Io(io::ErrorKind::FileTooLarge.into())));
                }
                let time = match how.time {
                    Time::Now => None,
                    Time::OfSource => Some(SystemTime::UNIX_EPOCH + Duration::from_nanos(stat.mtime_ns)),
                };
                let there = target.place(to, Missing::Made(how.folders))?;
                let bytes = there.copy(&file, stat.size, stat.mode & 0o777, time, how.over, to.git()).map_err(theirs)?;
                Ok(Copied::File { bytes })
            }
            Kind::Link => {
                let text = here.folder.link_text(here.name).map_err(mine)?;
                // the text of a link never changes, only the link can be another one
                same(&here.look(at.git()).map_err(mine)?)?;
                target.place(to, Missing::Made(how.folders))?.link(&text, how.over, to.git()).map_err(theirs)?;
                Ok(Copied::Link)
            }
            Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => Err(mine(Refused::Another)),
        }
    }

    /// Goes through everything in the folder, `most` entries at the most. A `.git` is left out, unless `git` says why it may be walked.
    ///
    /// # Errors
    ///
    /// The error of the system for this folder; what is wrong further down is told by the walk.
    pub fn walk(&self, most: usize, git: Option<WhyGit>) -> Result<Walk, Stopped> {
        let steps = self.held.walk(most).map_err(|why| Stopped { at: String::new(), who: self.who, why })?;
        let git = match git {
            None => Git::Refused,
            Some(WhyGit::RepositoryOfTheJob) => Git::Allowed,
        };
        Ok(Walk { steps, git })
    }
}

/// Opens or makes the folder `name`, and refuses the `.git` of the folder above.
fn step(above: &Folder, name: &OsStr, missing: Missing, git: Git) -> Result<Folder, Refused> {
    let next = match missing {
        Missing::Ends => above.folder(name)?,
        Missing::Made(mode) => above.folder_made(name, mode)?,
    };
    if git == Git::Refused && is_git_of(above, &next.itself()?)? {
        return Err(Refused::Git);
    }
    Ok(next)
}

/// Whether `stat` is the `.git` of the open folder `above`, by whatever name it was reached: a disk can have a name for it that no rule about
/// names knows. The disk and the number of the file on it are compared, and where the system gives none, everything else it says.
fn is_git_of(above: &Folder, stat: &Stat) -> Result<bool, Refused> {
    let git = match above.look(".git") {
        Ok(git) => git,
        Err(Refused::Missing) => return Ok(false),
        Err(refused) => return Err(refused),
    };
    Ok(match git.id().same(&stat.id()) {
        Tri::Same => true,
        Tri::Different => false,
        Tri::Unknown => !git.fingerprint().matches(stat).is_different(),
    })
}

impl Place<'_> {
    fn look(&self, git: Git) -> Result<Stat, Refused> {
        let stat = self.folder.look(self.name)?;
        if git == Git::Refused && is_git_of(&self.folder, &stat)? {
            return Err(Refused::Git);
        }
        Ok(stat)
    }

    /// The name may be free, and is no `.git`.
    fn not_git(&self, git: Git) -> Result<Option<Kind>, Refused> {
        match self.look(git) {
            Ok(stat) => Ok(Some(stat.kind)),
            Err(Refused::Missing) => Ok(None),
            Err(refused) => Err(refused),
        }
    }

    fn read(&self, git: Git) -> Result<(File, Stat), Refused> {
        let (file, stat) = self.folder.read(self.name)?;
        if git == Git::Refused && is_git_of(&self.folder, &stat)? {
            return Err(Refused::Git);
        }
        Ok((file, stat))
    }

    /// Makes the place free for a file or a link: only a folder is in the way, because a rename replaces the other two.
    fn free(&self, over: Over, git: Git) -> Result<(), Refused> {
        match (self.not_git(git)?, over) {
            (Some(Kind::Dir), Over::Stays) => Err(Refused::Taken),
            (Some(Kind::Dir), Over::Goes) => match self.folder.clear(self.name, usize::MAX)? {
                Cleared::All => Ok(()),
                Cleared::Rest => Err(Refused::Taken),
            },
            (None | Some(Kind::File | Kind::Link | Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other), _) => Ok(()),
        }
    }

    /// Makes the place free for a folder: one that is there stays.
    fn free_for_folder(&self, git: Git) -> Result<(), Refused> {
        match self.not_git(git)? {
            None | Some(Kind::Dir) => Ok(()),
            Some(kind) => take_away(&self.folder, self.name, kind),
        }
    }

    #[cfg(unix)]
    fn set_rights(&self, mode: u32, git: Git) -> Result<(), Refused> {
        let bits = std::os::unix::fs::PermissionsExt::from_mode(mode);
        let has = match self.look(git)?.kind {
            Kind::Dir => {
                let folder = self.folder.folder(self.name)?;
                folder.set_rights(mode)?;
                folder.itself()?.mode
            }
            Kind::File => {
                let (file, _) = self.read(git)?;
                file.set_permissions(bits)?;
                crate::stat_of(&file)?.mode
            }
            Kind::Link | Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => return Err(Refused::Another),
        };
        if has & 0o7777 == mode {
            Ok(())
        } else {
            Err(Refused::Io(io::Error::other(format!("its rights are {:o} and not {mode:o}", has & 0o7777))))
        }
    }

    /// Copies an open file here, at most `size` bytes.
    fn copy(&self, file: &File, size: u64, mode: u32, time: Option<SystemTime>, over: Over, git: Git) -> Result<u64, Refused> {
        self.free(over, git)?;
        let part = OsString::from(format!(".azl-part-{:016x}", random_seed()));
        match self.folder.cloned(file, &part) {
            Ok((made, stat)) if stat.size == size => {
                // a clone has the time of its source
                let done = finish(&made, mode, Some(time.unwrap_or_else(SystemTime::now)));
                self.into_place(&part, done.map(|()| size).map_err(Refused::from))
            }
            // somebody writes to the file just now: no more than `size` bytes are taken
            Ok(_) => {
                self.folder.remove_file(&part)?;
                self.write(&mut file.take(size), mode, time, over, git)
            }
            // another disk, or a system that has no clones
            Err(_) => self.write(&mut file.take(size), mode, time, over, git),
        }
    }

    fn write(&self, from: &mut dyn Read, mode: u32, time: Option<SystemTime>, over: Over, git: Git) -> Result<u64, Refused> {
        self.free(over, git)?;
        let part = OsString::from(format!(".azl-part-{:016x}", random_seed()));
        let mut file = self.folder.new_file(&part, 0o600)?;
        let written = io::copy(from, &mut file).and_then(|bytes| finish(&file, mode, time).map(|()| bytes));
        // Windows does not rename a file that is open for writing
        drop(file);
        self.into_place(&part, written.map_err(Refused::from))
    }

    fn link(&self, text: &OsStr, over: Over, git: Git) -> Result<(), Refused> {
        self.free(over, git)?;
        let part = OsString::from(format!(".azl-part-{:016x}", random_seed()));
        self.folder.new_link(Path::new(text), &part)?;
        self.into_place(&part, Ok(()))
    }

    /// Gives `part` the name of this place, or takes it away when something went wrong.
    fn into_place<T>(&self, part: &OsStr, made: Result<T, Refused>) -> Result<T, Refused> {
        let done = made.and_then(|made| self.folder.rename(part, &self.folder, self.name).map(|()| made));
        if done.is_err() {
            // drop: the first error is the one that the caller needs; the rest of the file has a name of its own and is in nobody's way
            let _ = self.folder.remove_file(part);
        }
        done
    }
}

fn finish(file: &File, mode: u32, time: Option<SystemTime>) -> io::Result<()> {
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    #[cfg(not(unix))]
    let _ = mode;
    match time {
        Some(time) => file.set_times(FileTimes::new().set_modified(time)),
        None => Ok(()),
    }
}

/// A walk through a [`Foreign`].
#[derive(Debug)]
pub struct Walk {
    steps: theirs::Walk,
    git: Git,
}

/// An entry that a walk does not go into. Its text is one line for the person, whatever the name holds:
/// `"results/aux.txt" is left out: ...`.
#[derive(Debug)]
pub struct NotWalked {
    /// The place below the folder, for a message.
    pub at: String,
    pub why: LeftOut,
}

impl fmt::Display for NotWalked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is left out: ", self.at)?;
        match &self.why {
            LeftOut::Name(why) => why.fmt(f),
            LeftOut::Unreadable(error) => error.fmt(f),
            LeftOut::TooDeep => write!(f, "it lies in more than {DEEPEST} folders"),
        }
    }
}

/// Why an entry is not walked.
#[derive(Debug)]
pub enum LeftOut {
    /// Its name is no path here: a `.git`, or a name that this system reads as something else, for example `aux.txt` or `end.` on Windows.
    /// No new file gets such a name. One that is there goes away with the folder it is in, by [`Foreign::clear`].
    Name(WhyNot),
    /// It cannot be looked at, or the folder cannot be read.
    Unreadable(io::Error),
    /// It lies deeper than [`DEEPEST`] folders.
    TooDeep,
}

/// What a walk says next.
#[derive(Debug)]
pub enum Walked {
    Entry(Rel, Stat),
    /// This entry is left out, and everything in it. Whoever copies results out shows its line.
    LeftOut(NotWalked),
    /// There are more entries than were asked for. The walk ends here.
    TooMany,
}

impl Walk {
    fn next_step(&mut self) -> Option<Walked> {
        let left_out = |at: String, why| Walked::LeftOut(NotWalked { at, why });
        let (walked, enters) = match self.steps.step()? {
            theirs::Step::TooMany => (Walked::TooMany, true),
            theirs::Step::TooDeep(path) => (left_out(path.to_string_lossy().into_owned(), LeftOut::TooDeep), true),
            theirs::Step::Unreadable(path, error) => (left_out(path.to_string_lossy().into_owned(), LeftOut::Unreadable(error)), true),
            theirs::Step::Entry(entry) => {
                let shown = || entry.path.to_string_lossy().into_owned();
                match read(entry.path.as_os_str(), System::here(), self.git) {
                    Err(no) => (left_out(no.path, LeftOut::Name(no.why)), false),
                    Ok(at) if self.git == Git::Allowed => (Walked::Entry(at, entry.stat), true),
                    Ok(at) => match is_git_of(entry.folder, &entry.stat) {
                        Ok(false) => (Walked::Entry(at, entry.stat), true),
                        Ok(true) => (left_out(shown(), LeftOut::Name(WhyNot::Git)), false),
                        Err(refused) => (left_out(shown(), LeftOut::Unreadable(refused.into())), false),
                    },
                }
            }
        };
        if !enters {
            self.steps.pass_by();
        }
        Some(walked)
    }
}

impl Iterator for Walk {
    type Item = Walked;

    fn next(&mut self) -> Option<Walked> {
        self.next_step()
    }
}

#[cfg(all(test, unix))]
#[path = "foreign_test.rs"]
mod foreign_test;
