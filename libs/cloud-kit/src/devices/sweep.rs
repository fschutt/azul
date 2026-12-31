//! Going through one folder of a computer that erases itself ([`taken_out`](super::taken_out)): what the storage has is deleted, and everything else is
//! sealed first.
//!
//! | a file | what happens to it |
//! |---|---|
//! | nobody has written to it since the sync sent it or fetched it | it is deleted, in the pass for that |
//! | it has the content of a file that the sync sent or fetched, for example a copy under another name | the same |
//! | every other one | it is sealed, and deleted when it is in the closed file on the disk |
//! | it cannot be sealed, or it changes while it is read | it stays, and is counted |
//!
//! The sync writes a file down as sent only when enough servers have signed that they hold it (`azlin_client::Stored`) and the drive names it. One
//! that it has fetched was read out of the storage. Both count only as long as the bytes here are still the same.
//!
//! What the sync knew of the folder is taken away from it before the first file goes. Example: Anna gets her laptop back and shows the same folder
//! again. If the sync still knew the 400 files that were in it, it would think that she has deleted all of them, and delete them on her drive and on
//! her phone too. A folder that somebody shows again while it is erased is left alone from then on: it has a new marker.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
    time::Duration,
};

use azul_crypto::hash::Blake3Hasher;
use azul_storage::beneath::{Dir, Kind, Root, Stat};
use azul_storage::names::{SPOOL_DIR, SYNC_DIR};
use serde::{Deserialize, Serialize};

use super::{
    closed_file::{ClosedFile, Counts, Named},
    fault::Fault,
};
use crate::{
    lock::{HeldLock, LockDir},
    period::hex,
    state::{read_json, write_json},
    sync::{
        freeing_name,
        local::{BaseEntry, LocalIndex},
        root::{read_marker, MARKER_FILE},
        rules::Rules,
        session::{forget_base, INDEX_FILE, PASS_LOCK},
        take_away_as, TakenAway,
    },
};

/// How long it waits for a pass of the sync that is not over yet.
const OTHER_PASS: Duration = Duration::from_secs(10);

/// Bytes read at once.
const CHUNK: usize = 256 * 1024;

/// Which pass over the folder it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pass {
    /// What exists only here goes into the closed file. The rest stays.
    Seals,
    /// The rest goes too, and what somebody has written since the first pass is sealed.
    Deletes,
}

/// What the sync knew of the folder, taken away from it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Base {
    /// The marker that the folder had. `None`: it had none.
    marker: Option<String>,
    /// When the sync has looked through the folder the last time.
    scanned_ns: u64,
    files: BTreeMap<String, BaseEntry>,
}

/// A folder of a computer that erases itself.
pub(super) enum Folder {
    /// Its files go.
    Goes(Box<Sweep>),
    /// Somebody shows it again, with another account or anew. Nothing in it is touched any more.
    IsShownAgain,
    /// It is not there, for example because its disk is not connected.
    NotThere,
}

pub(super) struct Sweep {
    tree: Root,
    /// The name of the folder in the closed file.
    name: String,
    base: Base,
    /// No pass of the sync begins meanwhile.
    _alone: Option<HeldLock>,
}

/// Opens the folder `root`, whose sync has kept in `state` what it knew. `kept` is the file in which that lies from now on.
///
/// # Errors
///
/// A pass of the sync does not end ([`Fault::Busy`]), or the disk refuses something. Nothing in the folder was changed then.
pub(super) fn opens(
    (root, name): (&Path, &str),
    state: Option<&Path>,
    kept: &Path,
) -> Result<Folder, Fault> {
    let Ok(tree) = Root::open(root) else {
        return Ok(Folder::NotThere);
    };
    let state = state.filter(|state| state.is_dir());
    let alone = state.map(|state| {
        let locks = LockDir::new(state.join("locks"));
        locks.lock(PASS_LOCK, OTHER_PASS).map_err(|why| {
            if why.is_busy() {
                Fault::Busy
            } else {
                Fault::Computer(why.to_string())
            }
        })
    });
    let alone = alone.transpose()?;
    let marker = read_marker(root).map(|marker| marker.id);
    let base = match read_json::<Base>(kept)? {
        Some(base) => base,
        None => {
            let base = Base::of(state, marker.clone());
            write_json(kept, &base, true)?;
            base
        }
    };
    match marker {
        None => {}
        Some(marker) if Some(&marker) == base.marker.as_ref() => {
            forgets(&tree, state)?;
        }
        Some(_) => return Ok(Folder::IsShownAgain),
    }
    Ok(Folder::Goes(Box::new(Sweep {
        tree,
        name: name.to_string(),
        base,
        _alone: alone,
    })))
}

/// The sync does not know the folder any more. The marker goes last: as long as it is there, this is done once more.
fn forgets(tree: &Root, state: Option<&Path>) -> Result<(), Fault> {
    if let Some(state) = state {
        forget_base(state)?;
        // That keeps the old one under another name, and the names of the files are in it.
        match std::fs::remove_file(state.join(format!("{INDEX_FILE}.unreadable"))) {
            Err(why) if why.kind() != ErrorKind::NotFound => {
                return Err(Fault::Computer(why.to_string()))
            }
            Ok(()) | Err(_) => {}
        }
    }
    let disk = |why: azul_storage::beneath::BeneathError| Fault::Computer(why.to_string());
    let dir = tree.dir_existing(SYNC_DIR).map_err(disk)?;
    dir.unlink(MARKER_FILE).map_err(disk)
}

impl Base {
    /// What does not read is as if nothing was ever synced: then everything is sealed, and nothing is lost.
    fn of(state: Option<&Path>, marker: Option<String>) -> Base {
        let index = state.map(|state| LocalIndex::load(&state.join(INDEX_FILE)));
        match index {
            Some(Ok(Some(index))) => Base {
                marker,
                scanned_ns: index.scanned_at_ns,
                files: index.files,
            },
            Some(Ok(None) | Err(_)) | None => Base {
                marker,
                ..Base::default()
            },
        }
    }
}

/// The contents that the storage has.
struct Stored<'a> {
    base: &'a Base,
    sizes: BTreeSet<u64>,
    hashes: BTreeSet<&'a str>,
}

impl<'a> Stored<'a> {
    fn of(base: &'a Base) -> Stored<'a> {
        let files = || base.files.values().filter(|file| is_a_file(file));
        Stored {
            base,
            sizes: files().map(|file| file.size).collect(),
            hashes: files().map(|file| file.hash.as_str()).collect(),
        }
    }

    /// What the file `name` looked like when it was proven that the storage has it. `None`: nothing proves it.
    fn has(&self, dir: &Dir, (key, name): (&str, &str), now: &Stat) -> Option<Stat> {
        let known = self.base.files.get(key).filter(|file| is_a_file(file));
        if known.is_some_and(|file| file.holds(now, self.base.scanned_ns)) {
            return Some(*now);
        }
        if !self.sizes.contains(&now.size) {
            return None;
        }
        let (file, seen) = dir.open_read(name).ok()?;
        let hash = hash_of(file)?;
        self.hashes.contains(hash.as_str()).then_some(seen)
    }
}

/// A link has the hash of its target's name, and a file that the rules left out may have been changed since it was sent.
fn is_a_file(known: &BaseEntry) -> bool {
    !known.link && !known.left_out
}

/// The BLAKE3 of a file, written as the sync writes it. `None`: it cannot be read.
pub(super) fn hash_of(mut file: File) -> Option<String> {
    let mut hash = Blake3Hasher::new();
    let mut chunk = vec![0; CHUNK];
    loop {
        match file.read(&mut chunk).ok()? {
            0 => return Some(hex(&hash.snapshot())),
            some => hash.update(&chunk[..some]),
        }
    }
}

enum Visit {
    Into(String),
    /// Everything in it was looked at.
    OutOf(String),
}

/// What became of one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Became {
    /// The storage has it, and it goes in the second pass.
    Waits,
    Gone,
    Stays,
}

impl Sweep {
    /// Goes through the folder once. The number of what stays although it should go.
    pub(super) fn goes(&self, pass: Pass, mut closed: Option<&mut ClosedFile>) -> u64 {
        let stored = Stored::of(&self.base);
        let rules = Rules::base();
        let mut left = 0;
        let mut open = vec![Visit::Into(String::new())];
        while let Some(visit) = open.pop() {
            let rel = match visit {
                Visit::Into(rel) => rel,
                Visit::OutOf(rel) => {
                    self.goes_when_empty(&rel, pass);
                    continue;
                }
            };
            if read_marker(self.tree.path()).is_some() {
                // Somebody shows the folder again.
                return left;
            }
            let there = self.tree.dir_existing(&rel).map(|dir| (dir.names(), dir));
            let Ok((Ok(names), dir)) = there else {
                left += 1;
                continue;
            };
            if !rel.is_empty() {
                open.push(Visit::OutOf(rel.clone()));
            }
            let mut some_went = false;
            for name in names {
                let Some(name) = name.to_str() else {
                    left += 1;
                    continue;
                };
                let now = match dir.lstat(name) {
                    Ok(now) => now,
                    Err(why) if why.kind() == ErrorKind::NotFound => continue,
                    Err(_) => {
                        left += 1;
                        continue;
                    }
                };
                let key = if rel.is_empty() {
                    name.to_string()
                } else {
                    format!("{rel}/{name}")
                };
                match now.kind {
                    Kind::Dir => open.push(Visit::Into(key)),
                    Kind::File => {
                        let counts = if rules.excluded(&key).is_some() {
                            Counts::No
                        } else {
                            Counts::Yes
                        };
                        let file = OneFile {
                            dir: &dir,
                            name,
                            key: &key,
                            counts,
                            now,
                        };
                        match self.file(&file, pass, &stored, closed.as_deref_mut()) {
                            Became::Waits => {}
                            Became::Gone => some_went = true,
                            Became::Stays => left += 1,
                        }
                    }
                    Kind::Link | Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => {
                        left += 1;
                    }
                }
            }
            if some_went {
                dir.sync();
            }
        }
        left
    }

    fn file(
        &self,
        file: &OneFile<'_>,
        pass: Pass,
        stored: &Stored<'_>,
        closed: Option<&mut ClosedFile>,
    ) -> Became {
        let in_the_spool = file.key.strip_prefix(SPOOL_DIR);
        let has = if in_the_spool.is_some_and(|rest| rest.starts_with('/')) {
            // Half of a download.
            Some(file.now)
        } else {
            stored.has(file.dir, (file.key, file.name), &file.now)
        };
        match (has, pass) {
            (Some(_), Pass::Seals) => Became::Waits,
            (Some(seen), Pass::Deletes) => file.goes(&seen),
            (None, Pass::Seals | Pass::Deletes) => {
                let sealed = closed.and_then(|closed| self.seals(file, closed));
                sealed.map_or(Became::Stays, |seen| file.goes(&seen))
            }
        }
    }

    /// What the file looked like when it was opened. `None`: it is not in the closed file.
    fn seals(&self, file: &OneFile<'_>, closed: &mut ClosedFile) -> Option<Stat> {
        let (mut body, seen) = file.dir.open_read(file.name).ok()?;
        let name = Named {
            place: self.name.clone(),
            key: file.key.to_string(),
        };
        closed.takes(&name, file.counts, &mut body).ok()?;
        Some(seen)
    }

    /// The disk deletes only an empty folder, so no file goes with it. The folder of [`FolderHere`](super::taken_out::FolderHere) itself stays: it can
    /// be a disk of its own.
    fn goes_when_empty(&self, rel: &str, pass: Pass) {
        match pass {
            Pass::Seals => {}
            Pass::Deletes => {
                let (above, name) = rel.rsplit_once('/').unwrap_or(("", rel));
                if let Ok(dir) = self.tree.dir_existing(above) {
                    // drop: something is still in it, and that was counted
                    drop(dir.rmdir(name));
                }
            }
        }
    }
}

/// A file that a pass has come to.
struct OneFile<'a> {
    dir: &'a Dir,
    name: &'a str,
    /// Where it is in the folder.
    key: &'a str,
    counts: Counts,
    now: Stat,
}

impl OneFile<'_> {
    /// Deletes it when it is still the one that was looked at. Somebody can have saved another one under its name meanwhile.
    fn goes(&self, seen: &Stat) -> Became {
        match take_away_as(self.dir, self.name, &freeing_name(), seen) {
            Ok(TakenAway::Gone) => Became::Gone,
            Ok(TakenAway::Replaced | TakenAway::Kept(_)) | Err(_) => Became::Stays,
        }
    }
}

#[cfg(test)]
#[path = "sweep_test.rs"]
pub(super) mod tests;
