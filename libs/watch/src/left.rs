//! A note that an unattended update leaves when a part ends up closed or degraded, for example a mail server that starts in neither version. The update
//! writes one small file, and the watch of the server reports it to the other servers. Writing it works right after a boot: it needs only the disk.
//!
//! The watch treats such a file as untrusted input. It accepts a regular file (symbolic and hard links are rejected) of the expected account, up to
//! 4 KB, in exactly the format of [`Left`]. Any other file is counted and reported as unreadable.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// The folder for updates that run as root; only root can write there.
pub static OF_ROOT: &str = "/var/lib/azlin-left";
/// The folder for updates of an ordinary account, below its home folder.
pub static OF_ACCOUNT: &str = ".local/state/azlin-left";

const MOST_FILES: usize = 32;
const MOST_BYTES: u64 = 4_096;
const MOST_PART: usize = 128;
const MOST_VERSION: usize = 80;
const MOST_WHY: usize = 300;

/// What kind of part it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PartKind {
    Mail,
    Azproxy,
    Azci,
    Kernel,
    Site,
}

impl PartKind {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            PartKind::Mail => "mail server",
            PartKind::Azproxy => "azproxy",
            PartKind::Azci => "azci",
            PartKind::Kernel => "kernel",
            PartKind::Site => "site",
        }
    }

    const fn code(self) -> &'static str {
        match self {
            PartKind::Mail => "mail",
            PartKind::Azproxy => "azproxy",
            PartKind::Azci => "azci",
            PartKind::Kernel => "kernel",
            PartKind::Site => "site",
        }
    }
}

/// How the part was left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Condition {
    /// It is switched off: the new and the old version both failed, or going back could lose data.
    Closed,
    /// It runs, but worse than before the update, for example with a page that answers 500.
    NeedsLook,
}

/// One part that an update left closed or degraded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Left {
    pub kind: PartKind,
    /// The name of the part, for example a site (`shop`) or a service (`stalwart`).
    pub part: String,
    pub condition: Condition,
    /// The version before the update, and the version that the update should have installed.
    pub from: String,
    pub to: String,
    /// One sentence for a person. It is sent to every server of the network, so it must be free of secrets.
    pub why: String,
}

impl Left {
    /// Whether both are about the same part.
    #[must_use]
    pub fn is_part(&self, other: &Left) -> bool {
        self.kind == other.kind && self.part == other.part
    }

    /// Whether `other` already reported this. `why` is ignored, because it may contain a time of day.
    #[must_use]
    pub fn is_known_from(&self, other: &Left) -> bool {
        self.is_part(other) && self.condition == other.condition && self.from == other.from && self.to == other.to
    }

    #[must_use]
    pub fn sentence(&self) -> String {
        let Left { kind, part, condition, from, to, why } = self;
        let is = match condition {
            Condition::Closed => "is closed",
            Condition::NeedsLook => "is open and needs a look",
        };
        format!("{} {part} {is} after an update from {from} to {to}: {why}", kind.word())
    }

    fn is_short(&self) -> bool {
        !self.part.is_empty() && self.part.len() <= MOST_PART && self.from.len() <= MOST_VERSION && self.to.len() <= MOST_VERSION && self.why.len() <= MOST_WHY
    }

    fn cut(&self) -> Left {
        let cut = |text: &str, most| crate::cut(text, most).to_string();
        Left { kind: self.kind, part: cut(&self.part, MOST_PART), condition: self.condition, from: cut(&self.from, MOST_VERSION), to: cut(&self.to, MOST_VERSION), why: cut(&self.why, MOST_WHY) }
    }
}

fn file_of(folder: &Path, kind: PartKind, part: &str) -> PathBuf {
    let digest = crate::digest(crate::cut(part, MOST_PART).as_bytes());
    folder.join(format!("{}-{}.json", kind.code(), &digest[..32]))
}

/// Writes the note and replaces an earlier one about the same part. `folder` is [`OF_ROOT`] for an update that runs as root, else [`OF_ACCOUNT`] below
/// the home folder. Long texts are shortened. The note is reported as soon as a watch runs on this server.
///
/// # Errors
///
/// Why the file could not be written.
pub fn leave(folder: &Path, left: &Left) -> io::Result<()> {
    if !folder.is_dir() {
        fs::create_dir_all(folder)?;
        set_mode(folder, 0o755)?;
    }
    if !fs::symlink_metadata(folder)?.is_dir() {
        return Err(io::Error::other(format!("{} is a link", folder.display())));
    }
    let file = file_of(folder, left.kind, &left.part);
    let new = file.with_extension("new");
    match fs::remove_file(&new) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut out = fs::OpenOptions::new().write(true).create_new(true).open(&new)?;
    out.write_all(&serde_json::to_vec(&left.cut())?)?;
    // the watch runs under another account and has to read the file
    set_mode(&new, 0o644)?;
    out.sync_all()?;
    drop(out);
    fs::rename(&new, &file)
}

/// Deletes the note: the part works again, or a person has decided. The watch then reports the part as settled.
///
/// # Errors
///
/// Why the file could not be deleted. A missing note counts as deleted.
pub fn open_again(folder: &Path, kind: PartKind, part: &str) -> io::Result<()> {
    match fs::remove_file(file_of(folder, kind, part)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        Ok(()) | Err(_) => Ok(()),
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

/// A folder that the watch reads, and the one account whose files count there.
#[derive(Clone, Debug)]
pub struct Place {
    pub folder: PathBuf,
    pub owner: u32,
}

/// The folders of this server, for a watch that runs as `account`.
#[must_use]
pub fn places(home: Option<&Path>, account: u32) -> Vec<Place> {
    let of_root = Place { folder: PathBuf::from(OF_ROOT), owner: 0 };
    std::iter::once(of_root).chain(home.map(|home| Place { folder: home.join(OF_ACCOUNT), owner: account })).collect()
}

/// The notes of all folders.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub left: Vec<Left>,
    /// Files that could not be read, or that exceed the number the watch reads. Each may be a note about a part.
    pub not_read: u64,
}

/// Reads all notes. A missing folder counts as empty.
#[must_use]
pub fn look(places: &[Place]) -> Found {
    let mut found = Found::default();
    for place in places {
        let entries = match fs::read_dir(&place.folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                found.not_read += 1;
                continue;
            }
        };
        // `leave` writes to a `.new` file first and renames it, so unfinished files are skipped
        let files = entries.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|end| end == "json"));
        for (at, path) in files.take(MOST_FILES + 1).enumerate() {
            let left = if at < MOST_FILES { read(&path, place.owner) } else { None };
            match left.filter(|left| file_of(&place.folder, left.kind, &left.part) == path) {
                Some(left) => found.left.push(left),
                // deleted between the listing and the reading: the part is settled
                None if fs::symlink_metadata(&path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound) => {}
                None => found.not_read += 1,
            }
        }
    }
    found
}

/// Reads a note from a regular file of `owner`; `None` for any other file.
#[cfg(target_os = "linux")]
fn read(path: &Path, owner: u32) -> Option<Left> {
    use std::{io::Read, os::unix::fs::MetadataExt};

    use rustix::fs::{Mode, OFlags};

    // without NONBLOCK, opening a named pipe would block the watch
    let file = fs::File::from(rustix::fs::open(path, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty()).ok()?);
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() != owner || meta.nlink() != 1 || meta.len() > MOST_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MOST_BYTES).read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok().filter(Left::is_short)
}

/// The watch runs on Linux only.
#[cfg(not(target_os = "linux"))]
fn read(_: &Path, _: u32) -> Option<Left> {
    None
}

#[cfg(test)]
#[path = "left_test.rs"]
mod tests;
