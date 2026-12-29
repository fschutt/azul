//! What is taken away of the folders of the sites.
//!
//! An app decides what is in its folders, so nobody knows how long it takes to delete one. Example: an app makes 40,000 folders, each in the one before.
//! A function that calls itself once for each folder needs more stack for that than a thread has, and the whole program ends with every site.
//!
//! So azrun deletes no folder of an app itself. It gives it another name, `HOME/gone/N`, which is one step however much is in it ([`away`]). Then a process
//! of its own empties `HOME/gone` ([`crate::hand`]). What is left there when azrun ends is emptied by the next azrun.

use std::{
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use azul_storage::beneath::theirs::{self, Refused};

use crate::mounts::make_private_dir;

/// The folder with everything that waits to be deleted.
#[must_use]
pub fn folder(home: &Path) -> PathBuf {
    home.join("gone")
}

/// Takes away what is at `path`, a folder or a file of `home`: right after this the name is free. A link is taken away itself, and what it leads to stays.
/// Nothing at `path` is fine.
///
/// # Errors
///
/// The error of the file system. `path` is as it was then.
pub fn away(home: &Path, path: &Path) -> io::Result<()> {
    let (Some(above), Some(name)) = (path.parent(), path.file_name()) else { return Err(io::ErrorKind::InvalidInput.into()) };
    let above = match theirs::Folder::open(above) {
        Err(Refused::Missing) => return Ok(()),
        above => above?,
    };
    match above.look(name) {
        Err(Refused::Missing) => return Ok(()),
        found => drop(found?),
    }
    let gone = folder(home);
    make_private_dir(&gone)?;
    let gone = theirs::Folder::open(&gone)?;
    // A number that is free: the clock, and one more for each that is taken.
    let mut number = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    loop {
        match above.rename_to_free(name, &gone, number.to_string()) {
            Ok(()) | Err(Refused::Missing) => return Ok(()),
            Err(Refused::Taken) => number += 1,
            Err(refused) => return Err(refused.into()),
        }
    }
}

#[cfg(test)]
#[path = "gone_test.rs"]
mod tests;
