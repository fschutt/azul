//! The folder of a client: small files, each written whole or not at all.
//!
//! What lies there decides whether something is done twice or believed wrongly, so three things
//! hold for every file:
//!
//! - It is written beside its place, brought to the disk and then renamed. A power cut leaves the
//!   old one or the new one.
//! - It carries the digest of its content. A file with one changed byte is not read as another
//!   answer, it is [`Read::NotKnown`].
//! - Its name is made of a word of ours and of ids, never of a text that came from outside.
//!
//! The functions here wait for the disk. They run through [`Tasks::blocking`](crate::tasks::Tasks).

use std::{
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write},
    path::{Path, PathBuf},
};

use azlin_content::PackId;
use azlin_known::{bytes_of, Read, Why};
use azlin_seams::{AccountId, SpaceId};
use azlin_wire::limits::MAP_MOST;
use azul_crypto::hash::sha384_parts;

/// The most bytes of one file. The largest is the signed map of a storage.
const MOST: u64 = MAP_MOST + DIGEST as u64;
const DIGEST: usize = 48;

/// Why a file could not be written or removed, or the folder could not be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Another program, or another client of this one, has the folder open.
    InUse,
    /// A file cannot be read, so what it says is not known. It is not taken for a missing one.
    NotReadable(Why),
    /// The system refused to write.
    NotWritten(io::ErrorKind),
}

impl fmt::Display for Trouble {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::InUse => {
                out.write_str("another program uses the folder of the storage client")
            }
            Trouble::NotReadable(why) => {
                write!(out, "a file of the storage client cannot be read: {why}")
            }
            Trouble::NotWritten(kind) => {
                write!(
                    out,
                    "a file of the storage client cannot be written: {kind}"
                )
            }
        }
    }
}

impl std::error::Error for Trouble {}

impl From<io::Error> for Trouble {
    fn from(error: io::Error) -> Trouble {
        Trouble::NotWritten(error.kind())
    }
}

/// What a file is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Name {
    /// The newest signed map of the storage that this device has taken.
    Map,
    /// The signed list of the seeds that a person has accepted. It counts until the first map is here.
    Seeds,
    /// The last place of the team log of an account that this device has seen.
    Team(AccountId),
    /// The last place of the member list of a space that this device has seen.
    Members(SpaceId),
    /// The newest head that this device has seen in a space.
    Seen(SpaceId),
    /// How far a program has taken what changes in the spaces of an account.
    Told(AccountId),
    /// The upload of one pack into a space.
    Upload(SpaceId, PackId),
}

impl Name {
    fn text(self) -> String {
        match self {
            Name::Map => "map".to_string(),
            Name::Seeds => "seeds".to_string(),
            Name::Team(account) => format!("team-{account}"),
            Name::Members(space) => format!("members-{space}"),
            Name::Seen(space) => format!("seen-{space}"),
            Name::Told(account) => format!("told-{account}"),
            Name::Upload(space, pack) => format!("upload-{space}-{pack}"),
        }
    }

    /// The upload that a file name of ours means.
    fn upload(text: &str) -> Option<(SpaceId, PackId)> {
        let (space, pack) = text.strip_prefix("upload-")?.split_once('-')?;
        // An id of a space has the same form as that of a pack: 32 digits in lower case.
        let pack = pack.parse::<SpaceId>().ok()?;
        Some((space.parse().ok()?, PackId::from_bytes(*pack.as_bytes())))
    }
}

/// The open folder. Its lock ends with it, also when the program is killed.
#[derive(Debug)]
pub(crate) struct Folder {
    path: PathBuf,
    _lock: File,
}

impl Folder {
    /// Opens the folder, and makes it when it is not there.
    pub(crate) fn open(path: &Path) -> Result<Folder, Trouble> {
        make_private(path)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(Trouble::InUse),
            // Android has no such lock in the standard library. There an app has its folder for
            // itself, and it runs once.
            Err(TryLockError::Error(error))
                if cfg!(target_os = "android") && error.kind() == io::ErrorKind::Unsupported => {}
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        Ok(Folder {
            path: path.to_path_buf(),
            _lock: lock,
        })
    }

    /// Writes a file whole. When this returns, a power cut does not take it back.
    pub(crate) fn write(&self, name: Name, content: &[u8]) -> Result<(), Trouble> {
        let text = name.text();
        let part = self.path.join(format!("{text}.part"));
        match fs::remove_file(&part) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        // A new file and nothing else, so that no link that lies there is followed.
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&part)?;
        file.write_all(&digest(name, content))?;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&part, self.path.join(text))?;
        self.sync()
    }

    /// What a file holds. A missing file and one that cannot be read are two answers.
    pub(crate) fn read(&self, name: Name) -> Read<Vec<u8>> {
        bytes_of(&self.path.join(name.text()), MOST).and_then(|bytes| {
            match bytes.split_first_chunk::<DIGEST>() {
                Some((sum, content)) if *sum == digest(name, content) => {
                    Read::Known(content.to_vec())
                }
                _ => Read::NotKnown(Why::Unreadable),
            }
        })
    }

    /// Removes a file. One that is not there is fine.
    pub(crate) fn remove(&self, name: Name) -> Result<(), Trouble> {
        match fs::remove_file(self.path.join(name.text())) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// The packs of a space for which there is a note about an upload.
    pub(crate) fn uploads(&self, wanted: SpaceId) -> Result<Vec<PackId>, Trouble> {
        let unread = |error: io::Error| Trouble::NotReadable(Why::Failed(error.kind()));
        let mut found = Vec::new();
        for entry in fs::read_dir(&self.path).map_err(unread)? {
            let name = entry.map_err(unread)?.file_name();
            match name.to_str().and_then(Name::upload) {
                Some((space, pack)) if space == wanted => found.push(pack),
                _ => {}
            }
        }
        found.sort_unstable();
        Ok(found)
    }

    /// Brings the names of the folder to the disk.
    fn sync(&self) -> Result<(), Trouble> {
        // Windows opens no folder as a file, and writes the name with the file.
        #[cfg(unix)]
        File::open(&self.path)?.sync_all()?;
        Ok(())
    }
}

fn digest(name: Name, content: &[u8]) -> [u8; DIGEST] {
    // The name goes in: a note about one space, copied over that of another, is not read.
    sha384_parts(&[
        b"azlin-client-file-1\0",
        name.text().as_bytes(),
        b"\0",
        content,
    ])
}

fn make_private(path: &Path) -> Result<(), Trouble> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    Ok(builder.create(path)?)
}
