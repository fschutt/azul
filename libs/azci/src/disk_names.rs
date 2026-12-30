//! Fills a folder with the entries of a list whose names somebody else wrote: the files of a checkout, the files that another machine sent, an archive.
//!
//! A disk can take two names of such a list for one. A Mac does so with `AB` and `Ab`, with a long s (U+017F) and `s`, and with the two ways to write an accent; Windows does so
//! with upper and lower case. A repository from Linux holds both names. The second entry then stands in the place of the first, and where the first
//! one is a link, it goes where the link leads: `Ab/x` behind the link `AB -> ~/.ssh` is a file in the home of the person. No list of such pairs is
//! complete, so nothing here compares names. The disk is asked which thing stands at a name, and when that is another entry of the same list, both
//! names are told and the copy ends: a job never starts with half of its files.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

use crate::{
    step_place::{put_open, stream_below, Time, Whose},
    step_read::Stands,
};

/// Which thing of this disk something is, by whatever name it was found: the number of the disk and the number of the thing on it.
#[cfg(unix)]
type Thing = (u64, u64);
/// The same as the path that the system gives back: it has the letters that the disk holds.
#[cfg(not(unix))]
type Thing = PathBuf;

/// What stands at a name.
struct Here {
    thing: Thing,
    kind: Kind,
}

/// The two kinds that matter here: only a folder can hold other entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    /// A file or a link.
    Single,
}

/// What stands at a path, `None` when it is free. A link is a link, wherever it leads.
fn here(path: &Path) -> io::Result<Option<Here>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(None),
        Err(e) => return Err(e),
    };
    #[cfg(unix)]
    let thing = (std::os::unix::fs::MetadataExt::dev(&meta), std::os::unix::fs::MetadataExt::ino(&meta));
    // a link would give the path that it leads to
    #[cfg(not(unix))]
    let thing = if meta.file_type().is_symlink() { path.to_path_buf() } else { fs::canonicalize(path)? };
    Ok(Some(Here { thing, kind: if meta.is_dir() { Kind::Folder } else { Kind::Single } }))
}

/// The folders on the way to `name`, the outer one first, and `name` itself.
pub(crate) fn parts_of(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('/').map(move |(at, _)| &name[..at]).chain([name])
}

/// For one file or folder that comes to the others: whether this disk takes its name for the one of another that is there. What has the very same name does
/// not count.
pub fn check_beside(place: &Path) -> Result<(), String> {
    let failed = |e: io::Error| crate::fsio::io_error(place, &e);
    let Some(there) = here(place).map_err(failed)? else { return Ok(()) };
    let name = place.file_name().unwrap_or_default();
    for entry in fs::read_dir(place.parent().unwrap_or(Path::new("."))).map_err(failed)? {
        let other = entry.map_err(failed)?;
        if other.file_name() == name {
            return Ok(());
        }
        if here(&other.path()).map_err(failed)?.is_some_and(|found| found.thing == there.thing) {
            return Err(both(&other.file_name().to_string_lossy(), &name.to_string_lossy()));
        }
    }
    Ok(())
}

/// What a list put to a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brought {
    File,
    Link,
    /// The name is free, a folder is there, or what is there was in the folder before.
    Nothing,
}

/// The names of a list that were put into a folder, and which thing of the disk each one is.
pub struct DiskNames {
    folder: PathBuf,
    names: Vec<String>,
    /// The numbers of the names in `names`: an archive can give a file a second name.
    of_thing: HashMap<Thing, Vec<usize>>,
    /// The folder of the last entry. All folders on the way to it are real ones, so the next entry of the same folder need not ask again.
    way: String,
}

impl DiskNames {
    pub fn of(folder: &Path) -> DiskNames {
        DiskNames { folder: folder.to_path_buf(), names: Vec::new(), of_thing: HashMap::new(), way: String::new() }
    }

    /// Whether an entry of the list may go to `name`. What was in the folder before the list began may be replaced; an entry of the list may not, but for one
    /// of the same name.
    pub fn check(&self, name: &str, comes: Kind) -> Result<(), String> {
        let look = |part: &str| here(&self.folder.join(part)).map_err(|e| format!("{name:?}: {e}"));
        let folder = name.rsplit_once('/').map_or("", |(folder, _)| folder);
        if folder != self.way {
            for part in parts_of(folder).filter(|part| !part.is_empty()) {
                match look(part)? {
                    None => return Ok(()),
                    Some(Here { kind: Kind::Folder, .. }) => {}
                    // one that was there before is refused where the entry is put
                    Some(Here { kind: Kind::Single, thing }) => return self.other_of(&thing, name).map_or(Ok(()), |other| Err(both(other, name))),
                }
            }
        }
        let other = match (look(name)?, comes) {
            (None, _) | (Some(Here { kind: Kind::Folder, .. }), Kind::Folder) => None,
            (Some(Here { kind: Kind::Single, thing }), Kind::Folder | Kind::Single) => self.other_of(&thing, name),
            (Some(Here { kind: Kind::Folder, thing }), Kind::Single) => self.inside(&thing, name)?,
        };
        other.map_or(Ok(()), |other| Err(both(other, name)))
    }

    /// Writes down that the entry `name` is in its place.
    pub fn placed(&mut self, name: &str) -> Result<(), String> {
        let there = here(&self.folder.join(name)).map_err(|e| format!("{name:?}: {e}"))?.ok_or_else(|| format!("{name:?} was put into {} and is gone again", self.folder.display()))?;
        self.names.push(name.to_string());
        if there.kind == Kind::Single {
            self.of_thing.entry(there.thing).or_default().push(self.names.len() - 1);
        }
        self.way.clear();
        self.way.push_str(name.rsplit_once('/').map_or("", |(folder, _)| folder));
        Ok(())
    }

    /// What stands at `name`, seen from the list.
    pub fn brought(&self, name: &str) -> Result<Brought, String> {
        let place = self.folder.join(name);
        let failed = |e: io::Error| format!("{name:?}: {e}");
        match here(&place).map_err(failed)? {
            Some(there) if self.of_thing.contains_key(&there.thing) => {
                let is_link = fs::symlink_metadata(&place).map_err(failed)?.file_type().is_symlink();
                Ok(if is_link { Brought::Link } else { Brought::File })
            }
            Some(_) | None => Ok(Brought::Nothing),
        }
    }

    /// The entry of another name that is this file or link.
    fn other_of(&self, thing: &Thing, name: &str) -> Option<&str> {
        let numbers = self.of_thing.get(thing)?;
        if numbers.iter().any(|number| self.names[*number] == name) {
            return None;
        }
        numbers.first().map(|number| self.names[*number].as_str())
    }

    /// The first entry that lies in this folder or is it.
    fn inside(&self, folder: &Thing, name: &str) -> Result<Option<&str>, String> {
        for other in &self.names {
            for part in parts_of(other) {
                let there = here(&self.folder.join(part)).map_err(|e| format!("{name:?}: {e}"))?;
                if there.is_some_and(|there| there.kind == Kind::Folder && there.thing == *folder) {
                    return Ok(Some(other));
                }
            }
        }
        Ok(None)
    }
}

/// The names are shown with what cannot be seen in them: the two ways to write an accent look the same.
fn both(first: &str, second: &str) -> String {
    format!("{first:?} and {second:?} cannot both be here: this disk takes two different names in them for one.\nNext: rename one of the two in its repository, or use a disk that tells such names apart")
}

/// Fills a folder with the entries of one list. Each goes into its place through open folders, so none of them is written behind a link.
pub struct Fill {
    names: DiskNames,
    whose: Whose,
}

impl Fill {
    pub fn new(folder: &Path, whose: Whose) -> Fill {
        Fill { names: DiskNames::of(folder), whose }
    }

    /// Makes `name` in the folder what `what` is, as [`put_open`] does.
    pub fn put(&mut self, name: &str, what: Stands, time: Time) -> Result<(), String> {
        let comes = match &what {
            Stands::Folder(_) => Kind::Folder,
            Stands::File(_) | Stands::Link(_) => Kind::Single,
            Stands::Other(shown) => return Err(crate::step_read::no_file(shown)),
            Stands::Nothing => return Err("it is not there".to_string()),
        };
        self.names.check(name, comes)?;
        put_open(&self.names.folder, name, what, self.whose, time)?;
        self.names.placed(name)
    }

    /// Writes what `input` gives to the file `name`, in a folder of azci.
    pub fn stream(&mut self, name: &str, input: &mut dyn io::Read, mode: u32) -> Result<(), String> {
        self.names.check(name, Kind::Single)?;
        stream_below(&self.names.folder, name, input, mode)?;
        self.names.placed(name)
    }
}

#[cfg(test)]
#[path = "disk_names_test.rs"]
mod tests;
