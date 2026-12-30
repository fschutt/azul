//! Whether a file of a site changed: the path, the size and the time of each file, compared about twice a second.
//!
//! What is looked at: the files that lie directly in the folder (`azproxy.json`), and everything in the folder of the finished pages (`package.root`) but what
//! `package.exclude` leaves out. A `.sdt` file is looked at itself.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use azlin_sdt::{limits::Limits, pack_walk::Excludes, sitefile};

use crate::package::walk::OUT_DIR;

/// The time between two looks.
pub const EACH: Duration = Duration::from_millis(500);
/// A folder that changes without an end (a program writes a log into it) is packed after this time all the same.
const LONGEST_REST: Duration = Duration::from_secs(5);
/// The most files that are compared.
const MOST: usize = 200_000;

/// The files as they were at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look(BTreeMap<PathBuf, (u64, Option<SystemTime>)>);

impl Look {
    fn note(&mut self, path: PathBuf, meta: &fs::Metadata) {
        self.0.insert(path, (meta.len(), meta.modified().ok()));
    }
}

/// What is watched.
#[derive(Debug)]
pub struct Watched {
    source: PathBuf,
    /// `package.root`, and what `package.exclude` leaves out of it. A site file that cannot be read keeps the ones from before.
    pages: Option<(PathBuf, Excludes)>,
}

impl Watched {
    #[must_use]
    pub fn new(source: &Path) -> Watched {
        let mut watched = Watched { source: source.to_path_buf(), pages: None };
        watched.read_again();
        watched
    }

    /// Reads the site file again: the pages may lie in another folder now.
    pub fn read_again(&mut self) {
        if !self.source.is_dir() {
            return;
        }
        let Ok(site) = sitefile::read(&self.source, env!("CARGO_PKG_VERSION"), &Limits::default()) else { return };
        let Ok(excludes) = Excludes::new(&site.meta.package.exclude) else { return };
        let root = &site.meta.package.root;
        self.pages = Some((if root == "." { self.source.clone() } else { self.source.join(root) }, excludes));
    }

    /// The files as they are now. What cannot be read is left out: the packager says what is wrong with it.
    #[must_use]
    pub fn look(&self) -> Look {
        let mut look = Look::default();
        let Ok(meta) = fs::metadata(&self.source) else { return look };
        if !meta.is_dir() {
            look.note(self.source.clone(), &meta);
            return look;
        }
        for entry in fs::read_dir(&self.source).into_iter().flatten().flatten() {
            if let Some(meta) = entry.metadata().ok().filter(|meta| !meta.is_dir()) {
                look.note(entry.path(), &meta);
            }
        }
        let Some((root, excludes)) = &self.pages else { return look };
        let mut pending = vec![(root.clone(), String::new())];
        while let Some((dir, prefix)) = pending.pop() {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let Ok(meta) = entry.metadata() else { continue };
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = format!("{prefix}/{name}");
                if meta.is_dir() {
                    // The packager writes into this one itself.
                    if name != OUT_DIR && !excludes.holds_dir(&path) {
                        pending.push((entry.path(), path));
                    }
                } else if look.0.len() < MOST && !excludes.holds_file(&path) {
                    look.note(entry.path(), &meta);
                }
            }
        }
        look
    }
}

/// What to do after a look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Now {
    /// The files are the ones that were packed.
    Same,
    /// They change at the moment: a look later they are whole.
    Settling,
    Pack,
}

/// Decides from the looks when to pack. A build that writes a hundred files gives one new version and not a hundred.
#[derive(Debug)]
pub struct Rest {
    packed: Look,
    /// The look before, and when the first change was seen.
    seen: Option<(Look, Instant)>,
}

impl Rest {
    #[must_use]
    pub fn new(packed: Look) -> Rest {
        Rest { packed, seen: None }
    }

    pub fn after(&mut self, look: Look, at: Instant) -> Now {
        if look == self.packed {
            self.seen = None;
            return Now::Same;
        }
        let since = self.seen.as_ref().map_or(at, |(_, since)| *since);
        let is_still = self.seen.as_ref().is_some_and(|(before, _)| *before == look);
        if is_still || at.duration_since(since) >= LONGEST_REST {
            return Now::Pack;
        }
        self.seen = Some((look, since));
        Now::Settling
    }

    /// The files of `look` are packed next. Also when that fails: the same files would fail again.
    pub fn packs(&mut self, look: Look) {
        *self = Rest::new(look);
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod tests;
