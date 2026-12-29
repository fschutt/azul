//! Takes a folder away with everything in it, while the program that owns it may still change it.
//!
//! Example: a website ends, and the service removes its folder `uploads`. The website made a million folders in each other there. A removal
//! that calls itself for each folder ends with a stack that is full, and one that keeps each folder on the way open runs out of handles. A
//! removal by path fails too, because the path becomes longer than the system takes.
//!
//! So no more than two folders are open here: the one that goes, called the top, and one folder in it. What the inner folder holds goes. When
//! that is a folder with something in it, it is renamed up into the top, under a new name, and has its turn later:
//!
//! ```text
//! uploads/a/b/c/file      b moves up      uploads/a, uploads/.gone-1f3a-0/c/file
//!                         a goes          uploads/.gone-1f3a-0/c/file
//!                         c moves up      uploads/.gone-1f3a-0, uploads/.gone-1f3a-1/file
//! ```
//!
//! Each folder moves up once at the most, so the number of steps is that of the entries, however deep they lie.
//!
//! No step follows a link. What the program puts there meanwhile is taken away as well, and the caller says how many steps there are, so a
//! program that is faster than the removal does not hold it for ever.

use std::{
    ffi::{OsStr, OsString},
    io,
};

use super::{one, sys, Folder, Names, Refused};
use crate::{random_seed, Kind};

/// How many names of a folder are read at once.
const AT_ONCE: usize = 4096;

/// How often a name is looked at again that is another thing at each look.
const LOOKS: usize = 16;

/// The rights that the owner of a folder needs to empty it.
const TO_EMPTY: u32 = 0o700;

/// How far [`Folder::clear`] came.
#[must_use = "a folder that is there in part is not gone"]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cleared {
    /// The name is free.
    All,
    /// The steps are used up, and the name is still there with a part of what it held. Another call goes on. Until then the folder can hold
    /// names that begin with `.gone-`: folders that lay deeper before.
    Rest,
}

/// What a step did.
enum Went {
    /// The entry is gone.
    Away,
    /// It is a folder with something in it.
    Full,
}

impl Folder {
    /// Takes away what is at `name`, with everything in it and `most` steps at the most. A step removes one entry or moves one folder. A folder
    /// that nobody may read or write gets the rights of its owner first.
    ///
    /// Give `usize::MAX` only for a folder in which no program works any more.
    ///
    /// # Errors
    ///
    /// [`Refused::Missing`] when there is no such name, [`Refused::Io`] of the kind `CrossesDevices` for a disk that is mounted in the folder,
    /// and otherwise the first step that the system refused. What was taken away until then is gone.
    pub fn clear(&self, name: impl AsRef<OsStr>, most: usize) -> Result<Cleared, Refused> {
        let name = name.as_ref();
        self.look(name)?;
        let mut steps = Steps::of(most);
        loop {
            if !steps.one_more() {
                return Ok(Cleared::Rest);
            }
            match gone(self, name)? {
                Went::Away => return Ok(Cleared::All),
                Went::Full => match opened(self, name)? {
                    Some(top) => match steps.empty_top(&top)? {
                        // whether something came meanwhile is seen when the folder itself is removed
                        Cleared::All => {}
                        Cleared::Rest => return Ok(Cleared::Rest),
                    },
                    None => {}
                },
            }
        }
    }

    /// As [`Folder::clear`], for everything in this folder; the folder itself stays. This reaches a name that no path can say, for example `end.` on
    /// Windows.
    ///
    /// # Errors
    ///
    /// As [`Folder::clear`].
    pub fn empty(&self, most: usize) -> Result<Cleared, Refused> {
        Steps::of(most).empty_top(self)
    }
}

/// The steps that are left, and the names of the folders that move up.
struct Steps {
    left: usize,
    prefix: String,
    moved: u64,
}

impl Steps {
    fn of(most: usize) -> Steps {
        Steps { left: most, prefix: format!(".gone-{:016x}", random_seed()), moved: 0 }
    }

    /// Whether there was a step left; it is used now.
    fn one_more(&mut self) -> bool {
        let is_left = self.left > 0;
        self.left = self.left.saturating_sub(1);
        is_left
    }

    /// Empties `top`, the folders that move up into it meanwhile too.
    fn empty_top(&mut self, top: &Folder) -> Result<Cleared, Refused> {
        self.each(top, |steps, name| match opened(top, name)? {
            Some(inner) => steps.empty_inner(top, &inner),
            None => Ok(Cleared::All),
        })
    }

    /// Empties `inner`, a folder in `top`.
    fn empty_inner(&mut self, top: &Folder, inner: &Folder) -> Result<Cleared, Refused> {
        self.each(inner, |steps, name| {
            let up = OsString::from(format!("{}-{}", steps.prefix, steps.moved));
            steps.moved += 1;
            // Whatever has the new name is in the top, so it goes as well.
            match with_rights(inner, name, || inner.rename(name, top, &up)) {
                Ok(()) | Err(Refused::Missing) => Ok(Cleared::All),
                Err(refused) => Err(refused),
            }
        })
    }

    /// Takes the entries of `folder` away, until it has none. `full` is called for a folder with something in it. The entry itself stays for the next
    /// time that the names are read.
    fn each(&mut self, folder: &Folder, mut full: impl FnMut(&mut Steps, &OsStr) -> Result<Cleared, Refused>) -> Result<Cleared, Refused> {
        loop {
            let Names { names, all: _ } = folder.names(AT_ONCE)?;
            if names.is_empty() {
                return Ok(Cleared::All);
            }
            for name in names {
                if !self.one_more() {
                    return Ok(Cleared::Rest);
                }
                match gone(folder, &name)? {
                    Went::Away => {}
                    Went::Full => match full(self, &name)? {
                        Cleared::All => {}
                        Cleared::Rest => return Ok(Cleared::Rest),
                    },
                }
            }
        }
    }
}

/// Removes `name` from `folder` when that is one step: a file, a link, an empty folder.
fn gone(folder: &Folder, name: &OsStr) -> Result<Went, Refused> {
    for _ in 0..LOOKS {
        let kind = match folder.look(name) {
            Ok(stat) => stat.kind,
            Err(Refused::Missing) => return Ok(Went::Away),
            Err(refused) => return Err(refused),
        };
        match take_away(folder, name, kind) {
            Ok(()) | Err(Refused::Missing) => return Ok(Went::Away),
            Err(Refused::Taken) => return Ok(Went::Full),
            // the program made something else of it since the look
            Err(Refused::Another) => {}
            Err(refused) => return Err(refused),
        }
    }
    Err(Refused::Another)
}

/// Removes one entry of this kind; a folder has to be empty.
pub(crate) fn take_away(folder: &Folder, name: &OsStr, kind: Kind) -> Result<(), Refused> {
    match kind {
        Kind::Dir => folder.remove_folder(name),
        Kind::File | Kind::Link | Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => folder.remove_file(name),
    }
}

/// Opens the folder `name` to empty it. `None` when it is no folder any more: whoever reads the names next sees what it is.
fn opened(folder: &Folder, name: &OsStr) -> Result<Option<Folder>, Refused> {
    let found = match with_rights(folder, name, || folder.folder(name)) {
        Ok(found) => found,
        Err(Refused::Missing | Refused::Another) => return Ok(None),
        Err(refused) => return Err(refused),
    };
    let stat = found.itself()?;
    // The files of a mounted disk are not those of the folder.
    if stat.dev != folder.itself()?.dev {
        return Err(Refused::Io(io::ErrorKind::CrossesDevices.into()));
    }
    if stat.mode & TO_EMPTY != TO_EMPTY {
        sys::chmod(&found.fd, TO_EMPTY)?;
    }
    Ok(Some(found))
}

/// Makes a step that the rights of the folder `name` can forbid. Then its owner gets all rights, and the step is made again.
fn with_rights<T>(folder: &Folder, name: &OsStr, step: impl Fn() -> Result<T, Refused>) -> Result<T, Refused> {
    match step() {
        Err(Refused::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied => {
            sys::chmod_itself(&folder.fd, &one(name)?, TO_EMPTY)?;
            step()
        }
        done => done,
    }
}

#[cfg(all(test, unix))]
#[path = "clear_test.rs"]
mod clear_test;
