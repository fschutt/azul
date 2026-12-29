//! The programs that run with the rights of their owner, whoever starts them. They are looked for a few names at a time, all the time: the kernel does
//! not say when one is made.

use std::{
    fs::{self, ReadDir},
    path::{Path, PathBuf},
};

use crate::{
    files,
    item::{Item, Items, Kind, Mark},
};

/// The folders where one can be; the others hold no files of the disk, or cannot be written by a program.
static FOLDERS: [&str; 11] = ["usr", "opt", "home", "tmp", "var/tmp", "dev/shm", "var/lib", "var/www", "srv", "root", "etc"];
/// The most programs that are kept, and the most folders that wait.
const MOST: usize = 1_000;
const MOST_WAITING: usize = 1_000_000;

/// What a step found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Going,
    /// One round is over: these are all of them.
    Round(Items),
}

/// A walk through the folders, which begins again when it is through.
#[derive(Debug)]
pub struct Walk {
    root: PathBuf,
    waiting: Vec<PathBuf>,
    open: Option<ReadDir>,
    found: Items,
}

impl Walk {
    #[must_use]
    pub fn new(root: &Path) -> Walk {
        let mut walk = Walk { root: root.to_path_buf(), waiting: Vec::new(), open: None, found: Items::default() };
        walk.begin();
        walk
    }

    fn begin(&mut self) {
        self.waiting = FOLDERS.iter().map(|name| self.root.join(name)).collect();
        self.found = Items::default();
    }

    /// Looks at `names` more names. What was found in this round so far is in [`Walk::found`].
    pub fn step(&mut self, names: usize) -> Step {
        for _ in 0..names {
            let Some(open) = &mut self.open else {
                match self.waiting.pop() {
                    Some(folder) => self.open = fs::read_dir(folder).ok(),
                    None => {
                        let round = std::mem::take(&mut self.found);
                        self.begin();
                        return Step::Round(round);
                    }
                }
                continue;
            };
            match open.next() {
                None => self.open = None,
                Some(Err(_)) => {}
                Some(Ok(entry)) => match entry.file_type() {
                    Ok(kind) if kind.is_dir() && self.waiting.len() < MOST_WAITING => self.waiting.push(entry.path()),
                    Ok(kind) if kind.is_file() => self.file(&entry),
                    // drop: a name that is gone again, or a link, is no program with rights
                    Ok(_) | Err(_) => {}
                },
            }
        }
        Step::Going
    }

    fn file(&mut self, entry: &fs::DirEntry) {
        if self.found.0.len() < MOST && entry.metadata().is_ok_and(|meta| is_setuid(&meta)) {
            let path = entry.path();
            let mark = files::mark_of(&path, Kind::Setuid).unwrap_or(Mark::NotKnown);
            self.found.put(Item::new(Kind::Setuid, path.to_string_lossy()), mark);
        }
    }

    #[must_use]
    pub const fn found(&self) -> &Items {
        &self.found
    }
}

#[cfg(unix)]
fn is_setuid(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // setgid counts when the group may run it: without that it is an old way to lock a file
    meta.mode() & 0o4000 != 0 || meta.mode() & 0o2010 == 0o2010
}

#[cfg(not(unix))]
fn is_setuid(_: &fs::Metadata) -> bool {
    false
}

#[cfg(all(test, unix))]
#[path = "setuid_test.rs"]
mod tests;
