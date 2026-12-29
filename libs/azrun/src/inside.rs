//! Opens files in a folder that an app can change at the same time, such as its uploads.
//!
//! The app may replace a folder by a symbolic link at any moment. If azrun checked the path `uploads/2026/a.jpg` first and opened it afterwards, the app
//! could turn `2026` into a link to `/etc` in between. So azrun opens `uploads`, then `2026` inside the open `uploads`, then `a.jpg` inside the open
//! `2026`. A link at any of these steps is an error.

use std::{
    fs::{self, File, Metadata},
    os::fd::OwnedFd,
    path::{Component, Path, PathBuf},
};

use rustix::{
    fs::{openat, Mode, OFlags, CWD},
    io::Result,
};

/// Opens the folder `relative` below `base`, one step at a time. A step that is a symbolic link is an error.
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

/// Opens the plain file `relative` in the folder `base`. A symbolic link to another file in the same folder is followed. A link that leads out of the
/// folder, or one that appears while the file is being opened, gives `None`.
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

/// A file name in a folder that is kept open. When the app moves the folder away and puts a link in its place, this name still means the file in the
/// folder that was opened.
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
    /// A step of the path is missing, is no folder, or is a symbolic link.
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
