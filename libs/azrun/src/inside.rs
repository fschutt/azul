//! Files of a folder in which an app may write while we read there.
//!
//! The app can put a link in the place of a file or of a folder at any moment, also between a look at a path and its use. So nothing here is looked at
//! first and opened by its path afterwards: the way goes down from the folder, each step opened inside the one before, and a step that is a link
//! ends it.

use std::{
    fs::{self, File, Metadata},
    os::fd::OwnedFd,
    path::{Component, Path, PathBuf},
};

use rustix::{
    fs::{openat, Mode, OFlags, CWD},
    io::Result,
};

/// Opens the folder `relative` of `base`, no step of which is a link.
fn down(base: &Path, relative: &Path) -> Result<OwnedFd> {
    let folder = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut at = openat(CWD, base, folder, Mode::empty())?;
    for part in relative.components() {
        match part {
            Component::Normal(name) => at = openat(&at, name, folder | OFlags::NOFOLLOW, Mode::empty())?,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Err(rustix::io::Errno::INVAL),
        }
    }
    Ok(at)
}

/// Opens the plain file `relative` of the folder `base`. A link that stays inside the folder leads to its file; one that leads out of it, or that comes
/// while we look, gives nothing.
#[must_use]
pub fn open(base: &Path, relative: &str) -> Option<(File, Metadata)> {
    let base = fs::canonicalize(base).ok()?;
    // Where the links lead now. What comes in the place of one of these steps later is no part of the way that is walked.
    let real = fs::canonicalize(base.join(relative)).ok()?;
    let inside = real.strip_prefix(&base).ok()?;
    let folder = down(&base, inside.parent()?).ok()?;
    // Not to wait for the other end, should it be a pipe.
    let file = File::from(openat(&folder, inside.file_name()?, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty()).ok()?);
    let meta = file.metadata().ok()?;
    meta.is_file().then_some((file, meta))
}

/// A name in a folder that is held open: whatever the app puts in the place of the folder, the name stays the one inside it.
pub struct Held {
    path: PathBuf,
    /// The path goes through it.
    _folder: OwnedFd,
}

impl Held {
    /// The place `name` in the folder `relative` of `base`, no step of which is a link.
    ///
    /// # Errors
    ///
    /// The one of the step that is none, or a link.
    pub fn new(base: &Path, relative: &Path, name: &str) -> std::io::Result<Held> {
        let folder = down(base, relative)?;
        #[cfg(target_os = "linux")]
        let path = Path::new("/proc/self/fd").join(std::os::fd::AsRawFd::as_raw_fd(&folder).to_string()).join(name);
        // Other systems give no path to an open folder. The runner of a server is Linux.
        #[cfg(not(target_os = "linux"))]
        let path = base.join(relative).join(name);
        Ok(Held { path, _folder: folder })
    }

    /// Where to read, write, rename or remove it.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
#[path = "inside_test.rs"]
mod tests;
