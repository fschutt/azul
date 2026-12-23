//! Replacing what a person has already: one check for everything that brings files or components in (a component library, a zip, a
//! project that is loaded) or saves over them. With something of theirs in the way nothing changes, and the answer names it
//! ([`WouldReplace`]); only a call that says so replaces it. Files go in all together or not at all ([`put_all`]).

use std::{
    borrow::Cow,
    fs,
    hash::{DefaultHasher, Hasher as _},
    io::{self, Write as _},
    path::{Path, PathBuf},
};

/// How the folder of an import begins that is under way, or of one that was killed: the old files are in it.
pub(super) const ASIDE: &str = ".azul-import-";

/// Whether a call may replace what is there (its `replace`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Replace {
    /// Nobody was asked yet.
    AskFirst,
    /// The person saw the names and said yes.
    Allowed,
}

impl From<bool> for Replace {
    fn from(replace: bool) -> Self {
        if replace {
            Self::Allowed
        } else {
            Self::AskFirst
        }
    }
}

/// The answer in place of an import: these would be replaced, and nothing has changed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WouldReplace {
    pub names: Vec<String>,
}

impl Replace {
    /// What the person is asked before `there` is replaced. `None`: nothing, it may go on.
    #[must_use]
    pub(super) fn question(self, there: Vec<String>) -> Option<WouldReplace> {
        match self {
            Self::Allowed => None,
            Self::AskFirst => (!there.is_empty()).then_some(WouldReplace { names: there }),
        }
    }
}

/// What a call that can replace something came to.
#[derive(Debug)]
#[must_use]
pub(super) enum Outcome<T> {
    Done(T),
    WouldReplace(WouldReplace),
}

/// A file that goes into a folder of the person.
#[derive(Debug)]
pub(super) struct NewFile<'a> {
    pub path: PathBuf,
    /// Its path in the project, for the messages.
    pub name: String,
    pub bytes: &'a [u8],
    /// A file is there, and this one takes its place.
    pub replaces: bool,
}

/// What a file had in it, to tell later whether it is still the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Content(u64);

impl Content {
    #[must_use]
    pub(super) fn of(bytes: &[u8]) -> Self {
        let mut hasher = DefaultHasher::new();
        hasher.write(bytes);
        Self(hasher.finish())
    }
}

/// A file that the window saves.
#[derive(Debug)]
pub(super) struct SavedFile<'a> {
    pub path: PathBuf,
    /// Its path in the project, for the messages.
    pub name: String,
    pub text: Cow<'a, str>,
    /// What is in it now; `None`: there is no such file.
    pub there: Option<Content>,
    /// What was in it when the window loaded or saved it last, when all of that is still in the window.
    pub known: Option<Content>,
}

/// What saving a file does to the one that is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Saving {
    New,
    Unchanged,
    /// It replaces what the window loaded or saved itself.
    OverItsOwn,
    /// It replaces what this window has not seen: the person is asked.
    OverAnother,
}

impl SavedFile<'_> {
    fn saving(&self) -> Saving {
        match self.there {
            None => Saving::New,
            Some(there) if there == Content::of(self.text.as_bytes()) => Saving::Unchanged,
            Some(there) if self.known == Some(there) => Saving::OverItsOwn,
            Some(_) => Saving::OverAnother,
        }
    }
}

/// Saves `files` below `root`, all of them or none ([`put_all`]). `also`: what else would be replaced by it, for the same question.
///
/// # Errors
/// What the disk said; see [`put_all`].
pub(super) fn save_all(root: &Path, files: &[SavedFile<'_>], also: Vec<String>, replace: Replace) -> Result<Outcome<()>, String> {
    let mut others = also;
    let mut new = Vec::new();
    for file in files {
        let replaces = match file.saving() {
            Saving::Unchanged => continue,
            Saving::New => false,
            Saving::OverItsOwn => true,
            Saving::OverAnother => {
                others.push(file.name.clone());
                true
            }
        };
        new.push(NewFile { path: file.path.clone(), name: file.name.clone(), bytes: file.text.as_bytes(), replaces });
    }
    if let Some(question) = replace.question(others) {
        return Ok(Outcome::WouldReplace(question));
    }
    if !new.is_empty() {
        put_all(root, &[], &new)?;
    }
    Ok(Outcome::Done(()))
}

/// Makes `folders` and puts `files` below `root`, all of it or nothing: everything is written into a folder of its own beside the
/// person's files first, with a copy of each one that is replaced, and then moved to its place. When one of them cannot be moved, those
/// before it go back.
///
/// # Errors
/// What the disk said. Everything is as it was then; when the disk does not even let the old files back, the message says where they are.
pub(super) fn put_all(root: &Path, folders: &[PathBuf], files: &[NewFile<'_>]) -> Result<(), String> {
    let aside = folder_aside(root).map_err(|e| format!("cannot write into the project: {e}"))?;
    let mut moved = Moved::default();
    let put = write_aside(&aside, files).and_then(|()| move_in(&aside, folders, files, &mut moved));
    let result = match put {
        Ok(()) => Ok(()),
        Err(why) => match move_back(&aside, files, &moved) {
            Ok(left) if left.is_empty() => Err(format!("{why}; nothing was changed")),
            Ok(left) => Err(format!("{why}; no file was changed, but these new folders are left: {}", left.join(", "))),
            // its folder stays, with the old files in it
            Err(stuck) => return Err(format!("{why}, and {stuck}: the old files are in {}", aside.display())),
        },
    };
    if let Err(e) = fs::remove_dir_all(&aside) {
        // the files are where they belong: what is left over are copies
        eprintln!("[azbuilder] {} is left over: {e}", aside.display());
    }
    result
}

/// How far [`move_in`] came.
#[derive(Debug, Default)]
struct Moved {
    folders: Vec<PathBuf>,
    files: usize,
}

/// A new folder in `root`, next to one that a killed program left behind.
fn folder_aside(root: &Path) -> io::Result<PathBuf> {
    let mut number = 0;
    loop {
        let aside = root.join(format!("{ASIDE}{number}"));
        match fs::create_dir(&aside) {
            Ok(()) => return Ok(aside),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && number < 1_000 => number += 1,
            Err(e) => return Err(e),
        }
    }
}

fn new_in(aside: &Path, number: usize) -> PathBuf {
    aside.join(format!("new-{number}"))
}

fn old_in(aside: &Path, number: usize) -> PathBuf {
    aside.join(format!("old-{number}"))
}

fn write_aside(aside: &Path, files: &[NewFile<'_>]) -> Result<(), String> {
    for (number, file) in files.iter().enumerate() {
        let name = &file.name;
        let failed = |e: io::Error| format!("cannot write {name:?}: {e}");
        if !file.replaces {
            fs::write(new_in(aside, number), file.bytes).map_err(failed)?;
            continue;
        }
        // (a move does not ask whether the old file may be written)
        let old = fs::File::options().write(true).open(&file.path).map_err(failed)?;
        let rights = old.metadata().map_err(failed)?.permissions();
        drop(old);
        fs::copy(&file.path, old_in(aside, number)).map_err(|e| format!("cannot keep a copy of {name:?}: {e}"))?;
        let mut new = fs::File::create_new(new_in(aside, number)).map_err(failed)?;
        new.write_all(file.bytes).map_err(failed)?;
        // (a script stays one that can be started)
        new.set_permissions(rights).map_err(failed)?;
        // on the disk before the old one goes: a power cut leaves one of the two
        new.sync_all().map_err(failed)?;
    }
    Ok(())
}

fn move_in(aside: &Path, folders: &[PathBuf], files: &[NewFile<'_>], moved: &mut Moved) -> Result<(), String> {
    for folder in folders {
        make_folder(folder, &mut moved.folders)?;
    }
    for (number, file) in files.iter().enumerate() {
        if let Some(parent) = file.path.parent() {
            make_folder(parent, &mut moved.folders)?;
        }
        // Nobody was asked about it: another program wrote it just now, or the disk takes two names of the archive for one.
        if !file.replaces && fs::symlink_metadata(&file.path).is_ok() {
            return Err(format!("cannot write {:?}: a file is there meanwhile", file.name));
        }
        fs::rename(new_in(aside, number), &file.path).map_err(|e| format!("cannot write {:?}: {e}", file.name))?;
        moved.files = number + 1;
    }
    Ok(())
}

/// Makes `folder` and those above it that are missing, and notes each one in `made`.
fn make_folder(folder: &Path, made: &mut Vec<PathBuf>) -> Result<(), String> {
    let missing: Vec<&Path> = folder.ancestors().take_while(|above| !above.exists()).collect();
    for folder in missing.into_iter().rev() {
        fs::create_dir(folder).map_err(|e| format!("cannot create the folder {}: {e}", folder.display()))?;
        made.push(folder.to_path_buf());
    }
    Ok(())
}

/// Undoes what [`move_in`] did. The new folders that could not go are the answer; an error is a file that could not go back.
fn move_back(aside: &Path, files: &[NewFile<'_>], moved: &Moved) -> Result<Vec<String>, String> {
    let mut result = Ok(());
    for (number, file) in files.iter().enumerate().take(moved.files).rev() {
        let back = if file.replaces { fs::rename(old_in(aside, number), &file.path) } else { fs::remove_file(&file.path) };
        if let Err(e) = back {
            result = Err(format!("{:?} could not go back: {e}", file.name));
        }
    }
    let left = moved.folders.iter().rev().filter(|folder| fs::remove_dir(folder).is_err());
    let left = left.map(|folder| folder.display().to_string()).collect();
    result.map(|()| left)
}
