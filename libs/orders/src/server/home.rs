//! What a program keeps on its machine: whose orders it takes, which order was the last one, and the old settings while a change waits for a yes.
//!
//! ```text
//! /var/lib/azlin-root/keys    the list of keys, and the random id of this machine
//! /var/lib/azlin-root/last    the highest number, and the last order that was more than a look
//! /var/lib/azlin-root/undo    the old settings, while a change waits for a yes
//! /var/lib/azlin-root/lock    held while an order is carried out
//! /var/lib/azlin-root/file    held from the moment at which an order with a file is taken, also while the file arrives
//! /var/lib/azlin-root/copied  the program as the app copied it, until its first start has put it into its place
//! ```
//!
//! A file that is missing and one that cannot be read are two things. Without a list of keys the program takes a claim. With one that cannot be read it
//! does nothing at all, because otherwise a damaged disk would be a way to a new owner.

use std::{
    fs::{File, TryLockError},
    io::{self, Read as _, Seek as _, Write as _},
    path::PathBuf,
    time::{Duration, Instant},
};

use azlin_known::{Read, Why};
use azul_crypto::hash::{HashAlg, Hasher};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    kernel,
    place::{why, Content, Place},
};
use crate::{copied_path, frame::LastOrder, home_path, program_path, Digest, Keys, Number, Part, Refusal, ServerId, StatePart};

/// More than a file of the record ever has. The old settings can hold a few files of the system.
const RECORD_MOST: u64 = 16 << 20;
/// What stays free on the disk beside an attached file, so that the other programs of the machine can go on.
const SPARE: u64 = 64 << 20;
/// How long an order waits for the one before it.
const PATIENCE: Duration = Duration::from_secs(20);

/// The folder of a program and its place in the system.
pub struct Home {
    place: Place,
    name: &'static str,
}

/// Whose orders count here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub server: ServerId,
    pub keys: Keys,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// The highest number that was here. It counts from the moment at which an order is taken, whatever comes of it.
    pub number: Number,
    pub last: LastOrder,
}

/// While it lives, no other order is carried out on this machine. The kernel frees the lock when the process ends, also when it crashes.
pub struct Held {
    _lock: File,
}

/// The file that came with an order, with the digest that the order names.
///
/// It has no name on the disk, so no other program can open it or put another file in its place, and it is gone when this process ends, also when the
/// process is ended by force.
#[derive(Debug)]
pub struct Attachment {
    file: File,
    bytes: u64,
}

impl Attachment {
    /// How long it is.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The open file, for reading from its start.
    ///
    /// # Errors
    ///
    /// The disk refused.
    pub fn from_the_start(&self) -> io::Result<&File> {
        let mut file = &self.file;
        file.rewind()?;
        Ok(file)
    }

    /// All of it, for a file that fits into memory.
    ///
    /// # Errors
    ///
    /// The disk refused, or gave back less than was written.
    pub fn whole(&self) -> io::Result<Zeroizing<Vec<u8>>> {
        let mut whole = Zeroizing::new(Vec::new());
        let length = usize::try_from(self.bytes).map_err(|_| io::ErrorKind::OutOfMemory)?;
        whole.try_reserve_exact(length).map_err(|_| io::ErrorKind::OutOfMemory)?;
        whole.resize(length, 0);
        self.from_the_start()?.read_exact(&mut whole)?;
        Ok(whole)
    }
}

impl Home {
    /// `name` is the name of the program, [`crate::OrderSet::NAME`]. It becomes a part of paths and of the name of a systemd unit.
    ///
    /// # Panics
    ///
    /// When the name has other characters than small letters, digits and `-`. The name is a constant, so the first start of the program shows it.
    #[must_use]
    pub fn new(place: Place, name: &'static str) -> Home {
        let fits = |letter: u8| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == b'-';
        assert!(name.starts_with(|first: char| first.is_ascii_lowercase()) && name.bytes().all(fits), "{name:?}: small letters, digits and `-`");
        Home { place, name }
    }

    #[must_use]
    pub fn place(&self) -> &Place {
        &self.place
    }

    #[must_use]
    pub fn name(&self) -> &'static str {
        self.name
    }

    #[must_use]
    pub fn folder(&self) -> PathBuf {
        PathBuf::from(home_path(self.name))
    }

    /// The program itself.
    #[must_use]
    pub fn program(&self) -> PathBuf {
        PathBuf::from(program_path(self.name))
    }

    /// Where another file waits to become the program.
    #[must_use]
    pub fn new_program(&self) -> PathBuf {
        PathBuf::from(format!("{}.new", program_path(self.name)))
    }

    /// The file that the app copied, which a claim starts from.
    #[must_use]
    pub fn copied(&self) -> PathBuf {
        PathBuf::from(copied_path(self.name))
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder().join(name)
    }

    fn load<T: DeserializeOwned>(&self, name: &str, part: StatePart) -> Result<Read<T>, Refusal> {
        match self.place.read(&self.file(name), RECORD_MOST) {
            Read::Known(content) => serde_json::from_slice(&content.bytes).map(Read::Known).map_err(|_| Refusal::State(part)),
            Read::NotThere => Ok(Read::NotThere),
            Read::NotKnown(_) => Err(Refusal::State(part)),
        }
    }

    fn save<T: Serialize>(&self, name: &str, value: &T, part: StatePart) -> Result<(), Refusal> {
        // the old settings can hold a secret, so the buffer is wiped
        let bytes = serde_json::to_vec(value).map(Zeroizing::new).map_err(|_| Refusal::State(part))?;
        if bytes.len() as u64 > RECORD_MOST {
            return Err(Refusal::State(part));
        }
        self.place.put(&self.file(name), &Content { bytes, mode: 0o600 }).map_err(|_| Refusal::State(part))
    }

    /// Makes the folder of the program, for a claim.
    ///
    /// # Errors
    ///
    /// Something else is there, or somebody else than root can write in a folder above it.
    pub fn make(&self) -> Result<(), Refusal> {
        self.place.make_folder(&self.folder(), 0o700).map_err(|_| Refusal::State(StatePart::Folder))
    }

    /// # Errors
    ///
    /// [`Refusal::NotClaimed`], or the file cannot be read.
    pub fn access(&self) -> Result<Access, Refusal> {
        match self.place.folder(&self.folder()) {
            Read::Known(()) => {}
            Read::NotThere => return Err(Refusal::NotClaimed),
            Read::NotKnown(_) => return Err(Refusal::State(StatePart::Folder)),
        }
        match self.load("keys", StatePart::Keys)? {
            Read::Known(access) => Ok(access),
            Read::NotThere => Err(Refusal::NotClaimed),
            Read::NotKnown(_) => Err(Refusal::State(StatePart::Keys)),
        }
    }

    pub(crate) fn set_access(&self, access: &Access) -> Result<(), Refusal> {
        self.save("keys", access, StatePart::Keys)
    }

    /// # Errors
    ///
    /// The record is missing although the machine was claimed, or it cannot be read. An order from before could then be taken twice.
    pub fn record(&self) -> Result<Record, Refusal> {
        match self.load("last", StatePart::LastOrder)? {
            Read::Known(record) => Ok(record),
            Read::NotThere | Read::NotKnown(_) => Err(Refusal::State(StatePart::LastOrder)),
        }
    }

    pub(crate) fn set_record(&self, record: &Record) -> Result<(), Refusal> {
        self.save("last", record, StatePart::LastOrder)
    }

    pub(crate) fn load_undo<T: DeserializeOwned>(&self) -> Result<Read<T>, Refusal> {
        self.load("undo", StatePart::Undo)
    }

    pub(crate) fn save_undo<T: Serialize>(&self, state: &T) -> Result<(), Refusal> {
        self.save("undo", state, StatePart::Undo)
    }

    pub(crate) fn forget_undo(&self) -> Result<(), Refusal> {
        self.place.remove(&self.file("undo")).map_err(|_| Refusal::State(StatePart::Undo))
    }

    /// Waits until no other order is carried out, for [`PATIENCE`] at the most.
    ///
    /// # Errors
    ///
    /// [`Refusal::Busy`], or there can be no lock here.
    pub fn lock(&self) -> Result<Held, Refusal> {
        self.lock_within("lock", PATIENCE)
    }

    /// Waits until no other order brings a file. An order without one does not wait for it.
    ///
    /// # Errors
    ///
    /// As for [`Home::lock`].
    pub(crate) fn lock_for_a_file(&self) -> Result<Held, Refusal> {
        self.lock_within("file", PATIENCE)
    }

    pub(crate) fn lock_within(&self, name: &str, patience: Duration) -> Result<Held, Refusal> {
        let file = self.place.lock_file(&self.file(name)).map_err(|_| Refusal::State(StatePart::Lock))?;
        let until = Instant::now() + patience;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Held { _lock: file }),
                Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
                Err(TryLockError::WouldBlock) => return Err(Refusal::Busy),
                Err(TryLockError::Error(_)) => return Err(Refusal::State(StatePart::Lock)),
            }
        }
    }

    /// Takes the file that follows an order. The caller gets it only when it is whole and the one that the signed order names.
    ///
    /// # Errors
    ///
    /// The connection broke, it is another file, or there is no room.
    pub(crate) fn receive(&self, from: &mut dyn io::Read, sha384: Digest, bytes: u64) -> Result<Attachment, Refusal> {
        let mut file = self.place.nameless(&self.file("attached")).map_err(not_stored)?;
        match kernel::room(&file) {
            Read::Known(room) if room >= bytes.saturating_add(SPARE) => {}
            // a file system in memory without a limit has no size. When it is full, the writing below says so
            Read::NotThere => {}
            Read::Known(_) => return Err(Refusal::NoRoom),
            Read::NotKnown(why) => return Err(not_stored(why)),
        }
        let (mut hasher, mut left, mut buffer) = (Hasher::new(HashAlg::Sha384), bytes, vec![0; 1 << 16]);
        while left > 0 {
            let piece = buffer.len().min(usize::try_from(left).unwrap_or(buffer.len()));
            let read = match from.read(&mut buffer[..piece]) {
                Ok(0) => return Err(Refusal::Unreadable(Part::Cut)),
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(Refusal::Unreadable(Part::Cut)),
            };
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read]).map_err(|error| not_stored(why(&error)))?;
            left -= read as u64;
        }
        file.sync_all().map_err(|error| not_stored(why(&error)))?;
        let found = <[u8; 48]>::try_from(hasher.finalize().bytes).map(Digest).map_err(|_| Refusal::Unreadable(Part::File))?;
        if found == sha384 { Ok(Attachment { file, bytes }) } else { Err(Refusal::OtherFile { found }) }
    }
}

/// Why the file that follows an order found no place on this machine.
fn not_stored(why: Why) -> Refusal {
    match why {
        // the folder leads elsewhere, or is not only ours
        Why::Refused => Refusal::State(StatePart::Folder),
        Why::Failed(io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded | io::ErrorKind::FileTooLarge) => Refusal::NoRoom,
        Why::Failed(io::ErrorKind::ReadOnlyFilesystem) => Refusal::ReadOnly,
        Why::Failed(_) | Why::TooLong { .. } | Why::Unreadable | Why::Ended { .. } | Why::NoAnswer => Refusal::DiskFailed,
    }
}

#[cfg(test)]
#[path = "home_test.rs"]
mod home_test;
