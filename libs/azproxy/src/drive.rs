//! The drive of a place: a folder, or the bucket of a drive link. The opener is handed in, so a test
//! opens a folder where the program opens a bucket over https.

use azdrive_cli::{
    tools::{exit::Failure, perm::OpenFile, session},
    upload::{Handle, Opener},
};
use azul_storage::{Drive, LocalDrive};

use crate::{
    place::{Place, Source},
    store::Store,
};

/// An open drive.
pub enum Opened {
    /// A folder; every read and write walks the key from the root without following a link.
    Folder(LocalDrive),
    /// A bucket.
    Bucket(Box<dyn Handle>),
}

impl Opened {
    #[must_use]
    pub fn drive(&self) -> &dyn Drive {
        match self {
            Opened::Folder(drive) => drive,
            Opened::Bucket(handle) => handle.drive(),
        }
    }
}

/// Opens the drive of `place`. The link of a place is `drive.json` in the store: the file `connect` wrote
/// there, with the credentials in it (the path in the place file is the owner's, not this computer's).
///
/// # Errors
///
/// A config failure (78) for a folder that is not there, a link that is not usable or whose credentials
/// have ended (77), and the failures of reading the link.
pub fn open(place: &Place, store: &Store, now: u64, opener: &dyn Opener) -> Result<Opened, Failure> {
    match &place.source {
        Source::Folder(path) => {
            if !path.is_dir() {
                return Err(Failure::config("place-folder", format!("the folder {} of the place is not there", path.display())));
            }
            Ok(Opened::Folder(LocalDrive::without_manifest(path).contained()))
        }
        Source::Url(_) => Err(Failure::config("place-url", "a public link is not a drive: it is followed by the link code, not opened")),
        Source::Link(_) => {
            let path = store.drive_file();
            let link = session::read_open_link(&OpenFile::open(&path)?)?;
            let (credentials, _) = session::credentials(&link, &path, now)?;
            let handle = opener.open(&link, credentials, &store.state_dir().join("resume")).map_err(|code| session::link_failure(&code, &path))?;
            Ok(Opened::Bucket(handle))
        }
    }
}

#[cfg(test)]
#[path = "drive_test.rs"]
mod tests;
