//! The files that the app of a site wrote, taken over from another network of the same server ([`crate::networks::Networks::bring`]).
//!
//! The order of the steps is what keeps the files whole:
//!
//! 1. The app of the site in the old network ends, and is not started again. A database file that nobody writes to is copied as it is.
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

use serde_json::{json, Value};

use crate::{
    files::{self, KEEP_FREE},
    mounts::{self, copy_tree, make_private_dir},
    network::Network,
    quota,
    runner::Runner,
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
    say(&format!("the files of the site come over from {from}: its app there ends now"));
    let ended = old.leaves(site, Duration::from_secs(old.context().limits.kill_after_seconds + 5));
    let copied = if ended { copy(&old.context().home, &new.context().home, from, site) } else { Err("its app in the old network did not end".to_string()) };
    match copied {
        Ok(files) => {
            say(&format!("{files} files came over from {from}"));
            Brings::Done { files }
        }
        Err(why) => {
            say(&format!("the files did not come over from {from}, and the old copy of the site goes on: {why}"));
            Brings::Failed { why }
        }
    }
}

fn copy(old_home: &Path, new_home: &Path, from: &Network, site: &str) -> Result<usize, String> {
    let (source, target, made) = (mounts_of(old_home, site), mounts_of(new_home, site), new_home.join("bringing").join(site));
    // A folder `NAME@vN` belongs to one version. The new network counts its versions anew, so another version would find it as its own.
    let folders: Vec<PathBuf> = entries(&source)?.iter().filter(|entry| !entry.file_name().to_string_lossy().contains('@') && entry.file_type().is_ok_and(|kind| kind.is_dir())).map(fs::DirEntry::path).collect();
    let (mut bytes, mut files) = (0u64, 0usize);
    for folder in &folders {
        let usage = quota::usage(folder, usize::MAX);
        if !usage.complete {
            return Err(format!("{}: some of it cannot be read", folder.display()));
        }
        bytes = bytes.saturating_add(usage.bytes);
        files += usage.files;
    }
    match fs::remove_dir_all(&made) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(wrong(&made)(error)),
        Ok(()) | Err(_) => {}
    }
    make_private_dir(&made).map_err(wrong(&made))?;
    if files::free(&made).is_some_and(|free| free < bytes.saturating_add(KEEP_FREE)) {
        return Err(format!("the files are {} MiB, and the disk has no room for a copy of them: make room", bytes / (1024 * 1024)));
    }
    for folder in &folders {
        let name = folder.file_name().unwrap_or_default();
        copy_tree(folder, &made.join(name), u64::MAX, usize::MAX)?;
    }
    let note = made.join(NOTE);
    fs::write(&note, format!("{from}\n{files}\n")).map_err(wrong(&note))?;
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
    Ok(files)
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
