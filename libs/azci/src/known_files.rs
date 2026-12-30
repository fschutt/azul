//! Which files of a checkout go into a job: the ones that git knows, and no other.
//!
//! A project folder also holds files that nobody committed, for example `.env` with a password, or `src/.env`. They are not in the list of git, so no job
//! gets them. [`Known::opens`] says it to the system as well: the process that copies the files ([`crate::file_worker`]) can open the entries that git
//! knows and gets an error for `src/.env` and `.git/config`, also when somebody has taken it over.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crate::{disk_names::parts_of, git};

/// The files of a checkout. Only [`Known::of`] makes one, from the lists of git.
#[derive(Clone, Debug)]
pub struct Known {
    top: PathBuf,
    files: Vec<String>,
    /// The folders that hold something git does not know, for example `src` for `src/.env`. The empty one is the checkout itself.
    mixed: BTreeSet<String>,
}

/// So many entries of a project get a rule of the system each.
pub const MOST: Room = Room { entries: 4096, bytes: 512 << 10 };

/// How much the list of the open entries may hold. macOS takes one line of at most 1 MiB for a new program, and the list is a part of it.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    pub entries: usize,
    /// The length of all their paths together.
    pub bytes: usize,
}

/// What is open in a folder. The names are paths below it, and the empty one is the folder itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opens {
    /// Files, and folders with everything in them.
    pub open: Vec<String>,
    /// Folders whose names can be listed.
    pub listed: Vec<String>,
    /// The folders of `open` that hold a file which git does not know and are open all the same, because there was no room for each of their entries.
    pub too_many: Vec<String>,
}

impl Known {
    /// Asks git what it knows in the checkout `top`, and what else lies there.
    pub fn of(top: &Path) -> Result<Known, String> {
        // the person may have a link to the checkout itself
        let top = top.canonicalize().map_err(|e| crate::fsio::io_error(top, &e))?;
        let listed = crate::runner::listed(&top)?;
        let others = git::out_in(&top, &["ls-files", "-z", "--others", "--directory"])?;
        let left_out = listed.left_out.iter().map(|name| name.as_bytes());
        let mixed = others.split(|byte| *byte == 0).chain(left_out).map(folder_of).map(str::to_string).collect();
        Ok(Known { top, files: listed.files, mixed })
    }

    pub fn top(&self) -> &Path {
        &self.top
    }

    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// What has to be open for these files of the checkout.
    pub fn opens_for(&self, files: &[String]) -> Opens {
        opens(files, &self.mixed, self.top.as_os_str().len() + 1, MOST)
    }

    /// Without the files whose path begins like this.
    pub fn without(mut self, begin: &str) -> Known {
        self.files.retain(|name| !name.starts_with(begin));
        self
    }

    pub fn opens(&self) -> Opens {
        self.opens_for(&self.files)
    }
}

/// The folder that `name` lies in; a folder has a `/` at its end in the list of git. A part that is no text ends the path before it, because azci copies no
/// file below such a folder: `a/\xff/b` gives `a`.
fn folder_of(name: &[u8]) -> &str {
    let name = name.strip_suffix(b"/").unwrap_or(name);
    let folder = name.iter().rposition(|byte| *byte == b'/').map_or(&name[..0], |at| &name[..at]);
    match std::str::from_utf8(folder) {
        Ok(folder) => folder,
        Err(why) => std::str::from_utf8(&folder[..why.valid_up_to()]).unwrap_or_default().rsplit_once('/').map_or("", |(above, _)| above),
    }
}

/// Opens the entries at the top that a file of git begins with. A folder of `mixed`, and each one on the way to it, is opened entry by entry instead. The
/// outer folders come first; one whose entries have no room any more is opened as a whole. `before` is the length of the path in front of each name.
fn opens(files: &[String], mixed: &BTreeSet<String>, before: usize, room: Room) -> Opens {
    let on_the_way: BTreeSet<&str> = mixed.iter().flat_map(|folder| parts_of(folder)).chain([""]).collect();
    let mut entries: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for file in files {
        let mut folder = "";
        for part in parts_of(file) {
            if !on_the_way.contains(folder) {
                break;
            }
            entries.entry(folder).or_default().insert(part);
            folder = part;
        }
    }
    let length = |name: &&str| before + name.len();
    let mut out = Opens::default();
    let Some(first) = entries.get("") else { return out };
    let mut folders: Vec<&str> = entries.keys().copied().collect();
    folders.sort_by_key(|folder| (parts_of(folder).count(), *folder != "", *folder));
    let mut open = BTreeSet::from([""]);
    let mut bytes = before;
    for folder in folders {
        // the folder above it is open as a whole
        if !open.contains(folder) {
            continue;
        }
        let inside = entries.get(folder).unwrap_or(first);
        let more = bytes - length(&folder) + inside.iter().map(length).sum::<usize>();
        if open.len() - 1 + inside.len() > room.entries || more > room.bytes {
            out.too_many.push(folder.to_string());
            continue;
        }
        open.remove(folder);
        open.extend(inside);
        bytes = more;
        out.listed.push(folder.to_string());
    }
    out.open = open.into_iter().map(str::to_string).collect();
    out
}

#[cfg(test)]
#[path = "known_files_test.rs"]
mod tests;
