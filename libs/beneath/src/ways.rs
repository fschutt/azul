//! The folders of a key as this disk has them.
//!
//! A disk can open one folder for two names. A Mac opens `Strasse` for `Straße` and `design` for `de\u{17f}ign`, Windows opens `Design` for `design`. On a
//! drive that several computers share these are two folders, with other files in them. Which names are one is up to the disk: the system, the kind of file
//! system and sometimes the single folder decide it. So there is no table of letters here. [`Ways`] opens a folder and then looks for its name in the list of
//! the folder above it.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::OsString,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::{
    keys::MayMake,
    root::{check_file_name, makes_folders, split_key, BeneathError, Dir, FileId, Root, Stat},
};

/// The walks of one run below a [`Root`], for keys from somewhere else.
pub struct Ways<'r> {
    root: &'r Root,
    /// Whether two spellings are one name for the caller too, for example the two forms of `é` in Unicode.
    same: fn(&str, &str) -> bool,
    /// The folders that have the name of their key, and which folder it was. So the list above a folder with many files is read once.
    stood: RefCell<BTreeMap<String, FileId>>,
    /// The last lists, by the path of their folder. So the list above a thousand folders is read once too.
    lists: RefCell<BTreeMap<String, List>>,
}

/// The names in a folder, and the folder as it was before they were read.
struct List {
    of: Stat,
    names: Rc<Vec<OsString>>,
}

/// So many lists are kept.
const LISTS: usize = 64;

/// A list is kept when nothing changed in its folder for so long. The clock for the times of files is a coarse one: two seconds on a stick with FAT.
const QUIET: Duration = Duration::from_secs(2);

/// What a walk found.
#[derive(Debug)]
pub enum Reached<'k> {
    /// Every folder that is there has the name that the key gives it.
    There(There<'k>),
    Other(OtherName),
}

/// The folders of a key that are there, and the rest of the key. Only the rest of a key that passed the rules for a new name can be made.
#[derive(Debug)]
pub struct There<'k> {
    way: Vec<Dir>,
    missing: &'k str,
}

impl There<'_> {
    /// The open folders from the root to the last one that is there.
    #[must_use]
    pub fn way(&self) -> &[Dir] {
        &self.way
    }

    /// For `a/b/c.txt` in a root with only the folder `a`: `b/c.txt`.
    #[must_use]
    pub fn missing(&self) -> &str {
        self.missing
    }
}

/// The disk opens the folder `here` for the name `asked`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherName {
    /// The folder as the key names it: `team/Straße`.
    pub asked: String,
    /// The folder as its own disk names it: `team/Strasse`. `None`: the disk does not tell which folder it opened.
    pub here: Option<String>,
}

impl<'r> Ways<'r> {
    #[must_use]
    pub fn new(root: &'r Root, same: fn(&str, &str) -> bool) -> Ways<'r> {
        Ways { root, same, stood: RefCell::new(BTreeMap::new()), lists: RefCell::new(BTreeMap::new()) }
    }

    /// Walks to the folder of the file `key`. It makes nothing.
    ///
    /// # Errors
    ///
    /// A folder on the way is a link or another disk, or cannot be read; [`BeneathError::BadName`] for a key that makes no names.
    pub fn to_file<'k>(&self, key: &'k impl MayMake) -> Result<Reached<'k>, BeneathError> {
        makes_folders(key)?;
        let (folder, name) = split_key(key.key());
        check_file_name(name)?;
        self.walk(key.key(), folder)
    }

    /// Walks to the folder `key`. It makes nothing.
    ///
    /// # Errors
    ///
    /// As [`Ways::to_file`].
    pub fn to_folder<'k>(&self, key: &'k impl MayMake) -> Result<Reached<'k>, BeneathError> {
        makes_folders(key)?;
        self.walk(key.key(), key.key())
    }

    /// Makes the missing folders of a file, and answers its folder and its name.
    ///
    /// # Errors
    ///
    /// When a folder cannot be made.
    pub fn make_parent<'k>(&self, there: There<'k>) -> Result<(Dir, &'k str), BeneathError> {
        let (folders, name) = split_key(there.missing);
        Ok((self.make(there.way, folders)?, name))
    }

    /// Makes the missing folders of a folder, itself too.
    ///
    /// # Errors
    ///
    /// When a folder cannot be made.
    pub fn make_folder(&self, there: There<'_>) -> Result<Dir, BeneathError> {
        self.make(there.way, there.missing)
    }

    fn make(&self, mut way: Vec<Dir>, names: &str) -> Result<Dir, BeneathError> {
        let mut last = match way.pop() {
            Some(last) => last,
            None => self.root.top()?,
        };
        for name in names.split('/').filter(|name| !name.is_empty()) {
            last = last.make_child(name)?;
            self.stood.borrow_mut().insert(last.rel().to_string(), last.stat()?.id());
        }
        Ok(last)
    }

    fn walk<'k>(&self, key: &'k str, folder: &str) -> Result<Reached<'k>, BeneathError> {
        let mut last = self.root.top()?;
        let mut way = Vec::new();
        let mut used = 0;
        for name in folder.split('/').filter(|name| !name.is_empty()) {
            let next = match last.child(name) {
                Ok(next) => next,
                Err(why) if why.is_not_found() => break,
                Err(why) => return Err(why),
            };
            if self.root.is_mount_point(next.rel()) {
                return Err(BeneathError::CrossesMount(next.rel().to_string()));
            }
            if let Some(other) = self.other_name(&last, name, &next)? {
                return Ok(Reached::Other(other));
            }
            used += name.len() + 1;
            way.push(std::mem::replace(&mut last, next));
        }
        way.push(last);
        Ok(Reached::There(There { way, missing: key.get(used..).unwrap_or_default() }))
    }

    /// The name of `folder` in the list of `above`, when it is another one than `name`, by which the disk opened it.
    fn other_name(&self, above: &Dir, name: &str, folder: &Dir) -> Result<Option<OtherName>, BeneathError> {
        let id = folder.stat()?.id();
        if self.stood.borrow().get(folder.rel()).is_some_and(|stood| stood.same(&id).is_same()) {
            return Ok(None);
        }
        let listed = self.names(above)?;
        let names = || listed.iter().filter_map(|one| one.to_str());
        if names().any(|one| one == name) || names().any(|one| (self.same)(one, name)) {
            self.stood.borrow_mut().insert(folder.rel().to_string(), id);
            return Ok(None);
        }
        let is_it = |one: &&str| above.lstat(one).is_ok_and(|entry| entry.id().same(&id).is_same());
        let here = names().find(is_it).map(|one| if above.rel().is_empty() { one.to_string() } else { format!("{}/{one}", above.rel()) });
        Ok(Some(OtherName { asked: folder.rel().to_string(), here }))
    }

    /// The names in `folder`. A list that was read before is used again when the folder has the same times: a new name in it changes them.
    fn names(&self, folder: &Dir) -> Result<Rc<Vec<OsString>>, BeneathError> {
        let of = folder.stat()?;
        let mut lists = self.lists.borrow_mut();
        if let Some(list) = lists.get(folder.rel()).filter(|list| list.of == of) {
            return Ok(Rc::clone(&list.names));
        }
        let changed = UNIX_EPOCH + Duration::from_nanos(of.mtime_ns);
        let is_quiet = of.mtime_ns != 0 && SystemTime::now().duration_since(changed).is_ok_and(|since| since > QUIET);
        let names = Rc::new(folder.names()?);
        if lists.len() >= LISTS {
            lists.clear();
        }
        if is_quiet {
            lists.insert(folder.rel().to_string(), List { of, names: Rc::clone(&names) });
        }
        Ok(names)
    }
}

#[cfg(test)]
#[path = "ways_test.rs"]
mod tests;
