//! What this computer has seen of the updates: the number of the root and of the release key, the date of the newest list, the highest level
//! of documents that a list named, and the newest version of an app that was installed. They only go up. They are what refuses an old list
//! with an old key, so a file that cannot be read is an error and never a fresh start.
//!
//! ```text
//! <azlin>/apps/.updates/all/update-state.json              the root and the release key
//! <azlin>/apps/.updates/<channel>/update-state.json        the date of the list of one channel, and its level of documents
//! <azlin>/apps/<app>/state/<channel>/update-state.json     the version of one app from one channel
//! ```
//!
//! One list stands for every app, so what was seen of it is kept once: a key that was replaced is not believed again for the next app, and
//! the uninstall of an app takes nothing of it along. Each channel has a date and a version of its own, because a computer that leaves the
//! beta has not seen anything of the stable channel. The marks are no anchor: whoever can write the files can hold updates back, but not
//! name a key that the build does not lead to.
//!
//! A newer version may keep more in these files. When the person goes back to this one, it reads what it knows and leaves the rest in place:
//! refusing the file would end the updates of this computer, and with them the way forward. The field that a file is for has to be there.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use azul_storage::durable::{self, Mode};

use crate::{
    pins::RootPin,
    refusal::{Refusal, Why},
    version,
};

/// The name of the files. AzWorkspace keeps every file of this name when it uninstalls an app.
pub const FILE: &str = "update-state.json";

/// The folder of the marks that hold for every channel, beside the ones of the channels.
const ALL: &str = "all";

/// The marks are a few hundred bytes.
const FILE_MAX: u64 = 64 * 1024;

/// Where the marks of one app and one channel are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The folder for all apps (`<azlin>/apps/.updates`).
    shared: PathBuf,
    /// The folder of the app (`<azlin>/apps/<app>/state`).
    own: PathBuf,
    channel: String,
}

impl Place {
    /// The marks in `shared` and `own` for the channel `channel`, a plain word.
    #[must_use]
    pub fn new(shared: &Path, own: &Path, channel: &str) -> Place {
        Place {
            shared: shared.to_path_buf(),
            own: own.to_path_buf(),
            channel: channel.to_string(),
        }
    }

    /// The channel: what is installed under these marks has to stand in a list of it.
    #[must_use]
    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// The folder of the app and the channel.
    #[must_use]
    pub fn folder(&self) -> PathBuf {
        self.own.join(&self.channel)
    }

    /// The file with the root and the release key.
    #[must_use]
    pub fn keys_file(&self) -> PathBuf {
        self.shared.join(ALL).join(FILE)
    }

    /// The file with the date of the list.
    #[must_use]
    pub fn list_file(&self) -> PathBuf {
        self.shared.join(&self.channel).join(FILE)
    }

    /// The file with the version of the app.
    #[must_use]
    pub fn version_file(&self) -> PathBuf {
        self.folder().join(FILE)
    }
}

/// The marks of an app and a channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// The newest root that a verified chain ended in.
    pub root: Option<RootPin>,
    /// The highest number of a release key.
    pub key: u64,
    /// The date of the newest verified list of the channel, seconds since 1970. Also a floor for the clock.
    pub issued: u64,
    /// The highest level of a shared document that a list of the channel named; 0: none did. An open document asks for it.
    pub document_level: u16,
    /// The newest version installed from the channel; empty before the first.
    pub version: String,
}

/// The fields of a file that this version does not know. They are written back as they were.
type Rest = serde_json::Map<String, serde_json::Value>;

/// `all/update-state.json`.
#[derive(Default, Serialize, Deserialize)]
struct KeysFile {
    #[serde(default)]
    root: Option<String>,
    key: u64,
    #[serde(flatten)]
    rest: Rest,
}

/// `<channel>/update-state.json` of all apps.
#[derive(Default, Serialize, Deserialize)]
struct ListFile {
    issued: u64,
    /// Not in the file while there is none to name.
    #[serde(default, skip_serializing_if = "is_no_level")]
    document_level: u16,
    #[serde(flatten)]
    rest: Rest,
}

/// Whether there is no level to write down. (serde hands out a reference.)
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_no_level(level: &u16) -> bool {
    *level == 0
}

/// `<channel>/update-state.json` of one app.
#[derive(Default, Serialize, Deserialize)]
struct VersionFile {
    version: String,
    #[serde(flatten)]
    rest: Rest,
}

fn damaged(path: &Path, why: impl std::fmt::Display) -> Refusal {
    Refusal::new(Why::Record, format!("{}: {why}", path.display()))
}

/// Reads one file; a missing one is the default.
fn read_file<T: Default + for<'de> Deserialize<'de>>(path: &Path) -> Result<T, Refusal> {
    use std::io::Read as _;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(damaged(path, e)),
    };
    let mut bytes = Vec::new();
    file.take(FILE_MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| damaged(path, e))?;
    if bytes.len() as u64 > FILE_MAX {
        return Err(damaged(path, "far larger than the marks it holds"));
    }
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| damaged(path, e))?;
    if !value.is_object() {
        // serde takes a list for a record too, and an empty one would be a fresh start
        return Err(damaged(path, "not a JSON object"));
    }
    serde_json::from_value(value).map_err(|e| damaged(path, e))
}

impl Marks {
    /// Reads the marks at `place`. Missing files are a first run.
    ///
    /// # Errors
    ///
    /// [`Why::Record`]: a file that is there and cannot be read or understood.
    pub fn read(place: &Place) -> Result<Marks, Refusal> {
        let (all, own) = (place.keys_file(), place.version_file());
        let keys: KeysFile = read_file(&all)?;
        let list: ListFile = read_file(&place.list_file())?;
        let seen: VersionFile = read_file(&own)?;
        let root = keys
            .root
            .map(|text| RootPin::parse(&text))
            .transpose()
            .map_err(|why| damaged(&all, why))?;
        if !seen.version.is_empty() && !version::is_version(&seen.version) {
            return Err(damaged(&own, format!("{:?} is no version", seen.version)));
        }
        Ok(Marks {
            root,
            key: keys.key,
            issued: list.issued,
            document_level: list.document_level,
            version: seen.version,
        })
    }

    /// These marks, raised to the higher ones of `other`.
    #[must_use]
    pub fn raised(mut self, other: &Marks) -> Marks {
        if other
            .root
            .as_ref()
            .is_some_and(|new| self.root.as_ref().is_none_or(|old| new.number > old.number))
        {
            self.root.clone_from(&other.root);
        }
        self.key = self.key.max(other.key);
        self.issued = self.issued.max(other.issued);
        self.document_level = self.document_level.max(other.document_level);
        if version::newer(&other.version, &self.version) {
            self.version.clone_from(&other.version);
        }
        self
    }

    /// Raises the marks at `place` to these. The apps and AzWorkspace all do it, so reading, raising and writing are one step under a lock.
    ///
    /// # Errors
    ///
    /// [`Why::Record`]: nothing may be installed then, because nothing would refuse to go back from it.
    pub fn raise(&self, place: &Place) -> Result<Marks, Refusal> {
        durable::create_private_dirs(&place.shared).map_err(|e| damaged(&place.shared, e))?;
        let lock_path = place.shared.join("update-state.lock");
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| damaged(&lock_path, e))?;
        match lock.lock() {
            Ok(()) => {}
            // Each file is still replaced whole.
            Err(e) if knows_no_locks(&e) => {}
            Err(e) => return Err(damaged(&lock_path, e)),
        }
        let before = Marks::read(place)?;
        let after = before.clone().raised(self);
        if (&after.root, after.key) != (&before.root, before.key) {
            let path = place.keys_file();
            let mut file: KeysFile = read_file(&path)?;
            file.root = after.root.as_ref().map(ToString::to_string);
            file.key = after.key;
            write(&path, &file)?;
        }
        if (after.issued, after.document_level) != (before.issued, before.document_level) {
            let path = place.list_file();
            let mut file: ListFile = read_file(&path)?;
            file.issued = after.issued;
            file.document_level = after.document_level;
            write(&path, &file)?;
        }
        if after.version != before.version {
            let path = place.version_file();
            let mut file: VersionFile = read_file(&path)?;
            file.version.clone_from(&after.version);
            write(&path, &file)?;
        }
        Ok(after)
    }
}

/// Whether `e` says that the disk has no locks (some network disks and FUSE volumes).
pub(crate) fn knows_no_locks(e: &std::io::Error) -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if e.raw_os_error() == Some(rustix::io::Errno::NOLCK.raw_os_error()) {
        return true;
    }
    e.kind() == std::io::ErrorKind::Unsupported
}

fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), Refusal> {
    let text = serde_json::to_string_pretty(value).map_err(|e| damaged(path, e))?;
    durable::replace(path, text.as_bytes(), Mode::Private).map_err(|e| damaged(path, e))
}

#[cfg(test)]
#[path = "marks_test.rs"]
mod tests;
