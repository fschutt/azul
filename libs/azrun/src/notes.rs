//! What the runner writes down about the persistent folders of a site.
//!
//! An app may change everything in its folder. A note of the runner in there could be a link by the time the runner writes it, and then the
//! runner writes where the link leads: into the folder of another site. So the notes lie beside the folders. Example: the app writes
//! `HOME/mounts/blog.test/uploads`, and only the runner writes `HOME/notes/blog.test`:
//!
//! - `full/uploads` is there while `uploads` is over its quota. The app finds the folder `full` at [`GUEST_FULL`] and can read it, so that it
//!   can refuse an upload with a sentence: `file_exists('/run/full/uploads')`.
//! - `number/uploads` holds a number that is made once. With it two servers know whether they talk about the same folder ([`Notes::mark`]).

use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use azul_storage::beneath::theirs::{self, Refused};

use crate::mounts::make_private_dir;

/// Where an app sees which of its folders are full.
pub static GUEST_FULL: &str = "/run/full";

/// The notes about one folder of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notes {
    site: PathBuf,
    folder: String,
}

/// The folder that the app of `site` sees as [`GUEST_FULL`].
#[must_use]
pub fn full_folder(home: &Path, site: &str) -> PathBuf {
    home.join("notes").join(site).join("full")
}

impl Notes {
    #[must_use]
    pub fn of(home: &Path, site: &str, folder: &str) -> Notes {
        Notes { site: home.join("notes").join(site), folder: folder.to_string() }
    }

    /// Whether the folder was over its quota when it was looked at last.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.site.join("full").join(&self.folder).exists()
    }

    /// Writes down whether the folder is over its quota.
    ///
    /// # Errors
    ///
    /// The error of the file system: the app does not hear it then.
    pub fn say_full(&self, full: bool) -> io::Result<()> {
        let at = self.site.join("full");
        make_private_dir(&at)?;
        // On a system without Landlock the engine could let an app write here too, so these steps follow no link either.
        let at = theirs::Folder::open(&at)?;
        match if full { at.new_file(&self.folder, 0o640).map(drop) } else { at.remove_file(&self.folder) } {
            Ok(()) => Ok(()),
            Err(Refused::Taken) if full => Ok(()),
            Err(Refused::Missing) if !full => Ok(()),
            Err(refused) => Err(refused.into()),
        }
    }

    /// The mark of the folder at `path`: the number that was made for it, and what the disk says of it (its inode and the moment it was made).
    /// Another mark is another folder. Examples: the disk with the uploads is not mounted, and the empty folder under it has another inode; the
    /// home of the runner was made anew, and the number is another one.
    ///
    /// # Errors
    ///
    /// The error of the file system.
    pub fn mark(&self, path: &Path) -> io::Result<String> {
        let meta = fs::metadata(path)?;
        // A file system that does not know when a folder was made is known by the inode alone.
        let made = meta.created().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).unwrap_or_default().as_nanos();
        Ok(format!("{}-{:x}-{made:x}", self.number()?, meta.ino()))
    }

    fn number(&self) -> io::Result<String> {
        let at = self.site.join("number");
        let file = at.join(&self.folder);
        let is_number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-');
        match fs::read_to_string(&file) {
            Ok(text) if is_number(text.trim()) => return Ok(text.trim().to_string()),
            // The machine was switched off while it was written.
            Ok(_) => fs::remove_file(&file)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => make_private_dir(&at)?,
            Err(error) => return Err(error),
        }
        let made = format!("{:x}-{:x}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos(), std::process::id());
        // Two calls can make it at the same moment: it gets its name when it is whole, and the first one keeps the name.
        let part = at.join(format!(".{}-{made}", self.folder));
        fs::write(&part, &made)?;
        let named = fs::hard_link(&part, &file);
        fs::remove_file(&part)?;
        match named {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
            Ok(()) | Err(_) => Ok(fs::read_to_string(&file)?.trim().to_string()),
        }
    }
}

#[cfg(test)]
#[path = "notes_test.rs"]
mod tests;
