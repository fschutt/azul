//! What is taken away of the folders of the sites.
//!
//! An app decides what is in its folders, so nobody knows how long it takes to delete one. Example: an app makes 40,000 folders, each in the one before.
//! A function that calls itself once for each folder needs more stack for that than a thread has, and the whole program ends with every site. And
//! whoever deletes a folder with a million files while he holds the lock of all sites lets every visitor of the server wait.
//!
//! So a folder of an app gets another name first, `HOME/gone/N`, which is one step however much is in it ([`away`]). The housekeeping empties
//! `HOME/gone` in pieces, with no lock and no more than two folders open ([`empty`]). What is left there when azrun ends is emptied by the next azrun.

use std::{
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use azul_storage::beneath::theirs::{self, Refused};

use crate::mounts::make_private_dir;

/// The files and folders that one round takes away. The next round is a second later.
const AT_ONCE: usize = 50_000;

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

/// Deletes a piece of what waits. One folder that cannot be deleted, because a disk is mounted in it for example, holds up no other one.
pub fn empty(home: &Path) {
    let Ok(gone) = theirs::Folder::open(&folder(home)) else { return };
    for name in gone.names(1000).map(|found| found.names).unwrap_or_default() {
        // drop: what is left has its turn in the next round
        let _ = gone.clear(&name, AT_ONCE);
    }
}

#[cfg(test)]
#[path = "gone_test.rs"]
mod tests;
