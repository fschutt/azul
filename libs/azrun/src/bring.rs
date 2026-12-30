//! The files that the app of a site wrote, taken over from another network of the same server ([`crate::networks::Networks::bring`]).
//!
//! The order of the steps is what keeps the files whole:
//!
//! 0. The disk has room for a copy, or nothing is stopped. No version of the site runs in the new network, and none starts there until the copy is over: the
//!    folders would be put under it.
//! 1. The app of the site in the old network ends with its jobs, and is not started again. A database file that nobody writes to is copied as it is. A job
//!    that must run through, for example one that changes the tables for a new version, is not cut: nothing is stopped then, and the next call tries again.
//! 2. Its folders are copied beside the ones of the new network, into `bringing/HOST`, with the note [`NOTE`] that says where they are from.
//! 3. When every file is on the disk, `bringing/HOST` becomes `mounts/HOST` in one step.
//!
//! So `mounts/HOST` never holds a part of a copy, and the note in it says after any crash whether the third step was done. A site that has files of its
//! own in the new network keeps them, and nothing is copied. The old folders are only read.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use azul_storage::beneath::{
    theirs::{self, Step},
    Kind,
};
use serde_json::{json, Value};

use crate::{
    files::{self, KEEP_FREE},
    mounts::{self, copy_tree, make_private_dir},
    network::Network,
    runner::{Left, Runner},
};

/// In `mounts/HOST`: the name of the network that the folders are from, and how many files came. No folder of a site begins with a dot.
static NOTE: &str = ".brought";

/// How the files of a site come over from another network.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Brings {
    /// The old app ended or ends, and the copy is being made.
    Copying,
    /// The site has the files; none when there were none.
    Done { files: usize },
    /// The site has files of its own in the new network. It stays so, however often it is asked.
    Refused { why: String },
    /// It did not come to its end, and the old copy may go on. The next call tries again.
    Failed { why: String },
}

impl Brings {
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Brings::Copying => json!({ "brings": "copying" }),
            Brings::Done { files } => json!({ "brings": "done", "files": files }),
            Brings::Refused { why } => json!({ "brings": "refused", "why": why }),
            Brings::Failed { why } => json!({ "brings": "failed", "why": why }),
        }
    }

    /// Reads what [`Brings::to_json`] wrote; `None` for anything else.
    #[must_use]
    pub fn from_json(value: &Value) -> Option<Brings> {
        let why = || value["why"].as_str().map(str::to_string);
        match value["brings"].as_str()? {
            "copying" => Some(Brings::Copying),
            "done" => Some(Brings::Done { files: usize::try_from(value["files"].as_u64()?).ok()? }),
            "refused" => Some(Brings::Refused { why: why()? }),
            "failed" => Some(Brings::Failed { why: why()? }),
            _ => None,
        }
    }
}

fn wrong(at: &Path) -> impl Fn(io::Error) -> String + '_ {
    move |error| format!("{}: {error}", at.display())
}

fn mounts_of(home: &Path, site: &str) -> PathBuf {
    home.join("mounts").join(site)
}

/// The entries of a folder of the runner. A folder that is not there has none.
fn entries(folder: &Path) -> Result<Vec<fs::DirEntry>, String> {
    match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        read => read.and_then(Iterator::collect::<io::Result<Vec<_>>>).map_err(wrong(folder)),
    }
}

/// What the disk says about the files of `site` in the network whose home is `new_home`: that they came from `from`, that it has files of its own, or
/// nothing: then they can be brought.
///
/// # Errors
///
/// A sentence for a folder that cannot be read. Nobody may take it for an empty one.
pub(crate) fn stands(new_home: &Path, from: &Network, site: &str) -> Result<Option<Brings>, String> {
    let folder = mounts_of(new_home, site);
    let note = folder.join(NOTE);
    match fs::read_to_string(&note) {
        Ok(text) => {
            let mut lines = text.lines();
            if lines.next() == Some(from.as_str()) {
                let files = lines.next().and_then(|count| count.parse().ok()).ok_or_else(|| format!("{}: this note cannot be read", note.display()))?;
                return Ok(Some(Brings::Done { files }));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(wrong(&note)(error)),
    }
    for entry in entries(&folder)?.iter().filter(|entry| entry.file_name() != NOTE) {
        if mounts::has_files(&entry.path(), usize::MAX).map_err(wrong(&entry.path()))? {
            return Ok(Some(Brings::Refused { why: format!("{site} has files of its own in this network already (in {}), and they stay", entry.path().display()) }));
        }
    }
    Ok(None)
}

/// Stops the app in the old network and copies its folders. Called in a thread of its own.
pub(crate) fn bring(old: &Runner, new: &Runner, from: &Network, site: &str) -> Brings {
    let say = |text: &str| new.say(site, text);
    let (old_home, new_home) = (&old.context().home, &new.context().home);
    let steps = || {
        // A disk that is full stops no app: its site would lose it at every new try.
        Source::of(old_home, site)?.fits(new_home, files::free)?;
        if !new.keeps_out(site) {
            return Err("a version of it runs in this network already".to_string());
        }
        say(&format!("the files of the site come over from {from}: its app there is to end"));
        match old.leaves(site, Duration::from_secs(old.context().limits.kill_after_seconds + 5)) {
            Left::Ended => {}
            Left::NotInTime => return Err("its app in the old network or a job of it did not end".to_string()),
            Left::RunsThrough(name) => return Err(format!("{name} works on its files in the old network just now and is not cut off, so its app there was not stopped")),
        }
        copy(old_home, new_home, from, site)
    };
    let copied = steps();
    new.stays(site);
    match copied {
        Ok(Source { files, skipped, .. }) => {
            let links = if skipped == 0 { String::new() } else { format!("; {skipped} entries that are neither files nor folders (links, sockets) were not copied") };
            say(&format!("{files} files came over from {from}{links}"));
            Brings::Done { files }
        }
        Err(why) => {
            say(&format!("the files did not come over from {from}, and the old copy of the site goes on: {why}"));
            Brings::Failed { why }
        }
    }
}

/// The folders that come over, and what is in them.
struct Source {
    folders: Vec<PathBuf>,
    bytes: u64,
    files: usize,
    /// Links and other entries that are not copied.
    skipped: usize,
}

impl Source {
    fn of(old_home: &Path, site: &str) -> Result<Source, String> {
        let mut source = Source { folders: Vec::new(), bytes: 0, files: 0, skipped: 0 };
        for entry in entries(&mounts_of(old_home, site))? {
            // A folder `NAME@vN` belongs to one version. The new network counts its versions anew, so another version would find it as its own.
            if entry.file_type().map_err(wrong(&entry.path()))?.is_dir() && !entry.file_name().to_string_lossy().contains('@') {
                source.add(entry.path())?;
            }
        }
        Ok(source)
    }

    fn add(&mut self, folder: PathBuf) -> Result<(), String> {
        let unread = |at: &Path| format!("{}: some of it cannot be read", at.display());
        let mut walk = theirs::Folder::open(&folder).and_then(|open| open.walk(usize::MAX)).map_err(|_| unread(&folder))?;
        while let Some(step) = walk.step() {
            match step {
                Step::Entry(entry) => match entry.stat.kind {
                    Kind::File => {
                        self.files += 1;
                        self.bytes = self.bytes.saturating_add(entry.stat.size);
                    }
                    Kind::Dir => {}
                    Kind::Link | Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => self.skipped += 1,
                },
                Step::Unreadable(..) | Step::TooDeep(_) | Step::TooMany => return Err(unread(&folder)),
            }
        }
        self.folders.push(folder);
        Ok(())
    }

    /// Whether the disk of `home` has room for a copy. `free` says how much is free, `None` when the system does not say.
    fn fits(&self, home: &Path, free: impl Fn(&Path) -> Option<u64>) -> Result<(), String> {
        if self.bytes > 0 && free(home).is_some_and(|free| free < self.bytes.saturating_add(KEEP_FREE)) {
            return Err(format!("the files are {} MiB, and the disk has no room for a copy of them: make room", self.bytes / (1024 * 1024)));
        }
        Ok(())
    }
}

fn copy(old_home: &Path, new_home: &Path, from: &Network, site: &str) -> Result<Source, String> {
    let (target, made) = (mounts_of(new_home, site), new_home.join("bringing").join(site));
    match fs::remove_dir_all(&made) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(wrong(&made)(error)),
        Ok(()) | Err(_) => {}
    }
    make_private_dir(&made).map_err(wrong(&made))?;
    // Counted again: the app wrote until it ended.
    let source = Source::of(old_home, site)?;
    source.fits(&made, files::free)?;
    for folder in &source.folders {
        let name = folder.file_name().unwrap_or_default();
        copy_tree(folder, &made.join(name), u64::MAX, usize::MAX)?;
    }
    let note = made.join(NOTE);
    fs::write(&note, format!("{from}\n{}\n", source.files)).map_err(wrong(&note))?;
    // The name must not be on the disk before what it names.
    rustix::fs::sync();
    // The new version may have made its empty folders already. A note here is from another network, whose files are gone.
    match fs::remove_file(target.join(NOTE)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(wrong(&target)(error)),
        Ok(()) | Err(_) => remove_empty(&target)?,
    }
    if let Some(above) = target.parent() {
        make_private_dir(above).map_err(wrong(above))?;
    }
    fs::rename(&made, &target).map_err(wrong(&target))?;
    // The caller writes down that the files are here, and may do that on another disk. After a power cut the folder must be there when that note is.
    rustix::fs::sync();
    Ok(source)
}

/// Removes a folder in which there are only folders. One that got a file meanwhile stays, and is an error.
fn remove_empty(folder: &Path) -> Result<(), String> {
    for entry in entries(folder)? {
        if entry.file_type().map_err(wrong(&entry.path()))?.is_dir() {
            remove_empty(&entry.path())?;
        } else {
            return Err(format!("{}: this file came while the copy was made", entry.path().display()));
        }
    }
    match fs::remove_dir(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(wrong(folder)(error)),
        Ok(()) | Err(_) => Ok(()),
    }
}

#[cfg(test)]
#[path = "bring_test.rs"]
mod tests;
