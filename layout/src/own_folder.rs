//! Folders that only this user can open.
//!
//! On Linux all users of a computer share the folder for temporary files, `/tmp`. A program that
//! looks there for a name that can be guessed takes what somebody else put there: whoever makes
//! `/tmp/az-lift-cache` first decides what is in it. This module has the two answers:
//!
//! - [`cache`]: a folder that stays, in the cache folder of the user (`~/.cache/azul-lift`).
//! - [`NewFolder`]: a folder for one run with a random name (`/tmp/azul-e2e-web-5f1c…`), which goes
//!   when the value is dropped.
//!
//! Both have the mode 0700, and so has every folder that [`private`] is given by name. macOS and
//! Windows give each user a folder for temporary files, and there the rights come from it.
//!
//! `scripts/ci/temp_names_gate.py` finds code that makes a name in the shared folder by itself.

use std::{
    collections::hash_map::RandomState,
    fmt, fs,
    hash::BuildHasher,
    io,
    mem::ManuallyDrop,
    path::{Path, PathBuf},
};

/// How many random names are tried. The second one is needed only if somebody has the first.
const TRIES: usize = 16;

/// Why there is no folder that only this user can open.
#[derive(Debug)]
pub enum Refused {
    /// The system names no cache folder: a service without a home folder.
    NoCacheFolder,
    /// Another user made the folder.
    OfAnotherUser(PathBuf),
    /// A link or a file has the name of the folder.
    NoFolder(PathBuf),
    /// What the system said when the folder was made or opened.
    System(PathBuf, io::Error),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCacheFolder => f.write_str("this user has no cache folder"),
            Self::OfAnotherUser(folder) => {
                write!(f, "{} belongs to another user", folder.display())
            }
            Self::NoFolder(folder) => {
                write!(f, "{} is a link or a file, not a folder", folder.display())
            }
            Self::System(folder, error) => write!(f, "{}: {error}", folder.display()),
        }
    }
}

impl std::error::Error for Refused {}

impl From<Refused> for io::Error {
    fn from(refused: Refused) -> Self {
        let kind = match &refused {
            Refused::NoCacheFolder => io::ErrorKind::NotFound,
            Refused::OfAnotherUser(_) | Refused::NoFolder(_) => io::ErrorKind::PermissionDenied,
            Refused::System(_, error) => error.kind(),
        };
        Self::new(kind, refused.to_string())
    }
}

/// The folder `azul-NAME` in the cache folder of this user, for example `~/.cache/azul-lift`. It
/// is made on the first call.
///
/// # Errors
///
/// The user has no cache folder, or [`private`] refuses the folder.
#[cfg(feature = "extra")]
pub fn cache(name: &str) -> Result<PathBuf, Refused> {
    let caches = crate::file::FilePath::get_cache_dir();
    cache_in(
        caches.as_ref().map(|dir| Path::new(dir.inner.as_str())),
        name,
    )
}

/// [`cache`] below the cache folder `caches`.
#[cfg(any(feature = "extra", test))]
fn cache_in(caches: Option<&Path>, name: &str) -> Result<PathBuf, Refused> {
    let folder = caches
        .ok_or(Refused::NoCacheFolder)?
        .join(format!("azul-{name}"));
    private(&folder)?;
    Ok(folder)
}

/// Makes `folder` with the mode 0700, and the folders above it where they are missing. A folder
/// that is there is taken if it belongs to this user, and loses the rights that others have to it.
///
/// Owner and mode are read from the opened folder and not from its name, and a link is refused.
/// Without that, somebody could put a link in the place of the folder after it was checked.
///
/// # Errors
///
/// The folder belongs to another user, is no folder, or cannot be made.
pub fn private(folder: &Path) -> Result<(), Refused> {
    let system = |error| Refused::System(folder.to_path_buf(), error);
    if let Some(above) = folder.parent() {
        fs::create_dir_all(above).map_err(system)?;
    }
    match make(folder) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => take(folder),
        Err(error) => Err(system(error)),
    }
}

/// Makes one folder with the mode 0700: an error if the name is taken, by whatever it is.
fn make(folder: &Path) -> io::Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut maker = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
    maker.create(folder)
}

/// Takes a folder that is there, if it belongs to this user.
#[cfg(unix)]
fn take(folder: &Path) -> Result<(), Refused> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

    let system = |error| Refused::System(folder.to_path_buf(), error);
    let opened = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(folder)
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ENOTDIR | libc::ELOOP) => Refused::NoFolder(folder.to_path_buf()),
            _ => system(error),
        })?;
    let seen = opened.metadata().map_err(system)?;
    // SAFETY: `geteuid` takes no argument and has no error.
    if seen.uid() != unsafe { libc::geteuid() } {
        return Err(Refused::OfAnotherUser(folder.to_path_buf()));
    }
    if seen.mode() & 0o077 != 0 {
        opened
            .set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(system)?;
    }
    Ok(())
}

/// Takes a folder that is there. Its rights come from the folder above, which belongs to one user.
#[cfg(not(unix))]
fn take(folder: &Path) -> Result<(), Refused> {
    match fs::symlink_metadata(folder) {
        Ok(seen) if seen.is_dir() => Ok(()),
        Ok(_) => Err(Refused::NoFolder(folder.to_path_buf())),
        Err(error) => Err(Refused::System(folder.to_path_buf(), error)),
    }
}

/// A new folder with a random name that only this user can open. It is removed with everything in
/// it when this value is dropped.
#[derive(Debug)]
pub struct NewFolder(PathBuf);

impl NewFolder {
    /// A new folder in the folder for temporary files: `azul-e2e-web-` gives
    /// `/tmp/azul-e2e-web-5f1c…`.
    ///
    /// # Errors
    ///
    /// The system does not make the folder, for example on a full disk.
    pub fn in_temp(prefix: &str) -> Result<Self, Refused> {
        Self::below(&std::env::temp_dir(), prefix)
    }

    /// [`NewFolder::in_temp`] in the folder `above`, which is made if it is missing.
    ///
    /// # Errors
    ///
    /// As [`NewFolder::in_temp`].
    pub fn below(above: &Path, prefix: &str) -> Result<Self, Refused> {
        let system = |error| Refused::System(above.to_path_buf(), error);
        fs::create_dir_all(above).map_err(system)?;
        for _ in 0..TRIES {
            // The hasher's keys are random numbers of the system, new ones for each folder.
            let word = RandomState::new().hash_one(prefix);
            let folder = above.join(format!("{prefix}{word:016x}"));
            match make(&folder) {
                Ok(()) => return Ok(Self(folder)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(Refused::System(folder, error)),
            }
        }
        Err(system(io::ErrorKind::AlreadyExists.into()))
    }

    /// Where the folder is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Leaves the folder there, for a caller that removes it later or shows it to the person.
    #[must_use]
    pub fn keep(self) -> PathBuf {
        std::mem::take(&mut ManuallyDrop::new(self).0)
    }
}

impl Drop for NewFolder {
    fn drop(&mut self) {
        // A file that cannot be removed stays in the folder for temporary files, for its owner only.
        drop(fs::remove_dir_all(&self.0));
    }
}

#[cfg(test)]
#[path = "own_folder_test.rs"]
mod own_folder_test;
