//! The number, the hash and the name of an entry, and the value of a head.

use core::fmt;
use core::num::NonZeroU64;

use azlin_cbor::Value;
use azlin_chain::LogEnd;
use azlin_seams::{Entropy, EntropyError, Hash48, RestoreEpoch};

use crate::check::Unknown;
use crate::codec;

/// The number of an entry: the number of the head that it made. The first entry of a space has the number 1, and each later one the number
/// after the head that it replaced.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntryNumber(NonZeroU64);

impl EntryNumber {
    /// The number of the first entry of a space.
    pub const FIRST: EntryNumber = EntryNumber(NonZeroU64::MIN);

    /// `None` for 0: a space without an entry has no head.
    #[must_use]
    pub fn new(number: u64) -> Option<EntryNumber> {
        NonZeroU64::new(number).map(EntryNumber)
    }

    /// The number, at least 1.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    /// The number after this one; `None` after the largest.
    #[must_use]
    pub fn next(self) -> Option<EntryNumber> {
        self.0.checked_add(1).map(EntryNumber)
    }
}

impl fmt::Display for EntryNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Debug for EntryNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EntryNumber({})", self.0)
    }
}

/// Which of the attempts at one number an entry is: 16 random bytes. Two devices that write entry 8 at the same moment write two objects,
/// and the one that loses the race can delete its own without touching the other's.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntryName([u8; EntryName::LEN]);

impl EntryName {
    /// The number of bytes.
    pub const LEN: usize = 16;

    /// The name with these bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; EntryName::LEN]) -> EntryName {
        EntryName(bytes)
    }

    /// The bytes of the name.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; EntryName::LEN] {
        &self.0
    }

    /// A new name.
    ///
    /// # Errors
    ///
    /// The random source failed. Then there is no name, and never one of zeros.
    pub fn draw(ent: &mut dyn Entropy) -> Result<EntryName, EntropyError> {
        let mut bytes = [0u8; EntryName::LEN];
        ent.fill(&mut bytes)?;
        Ok(EntryName(bytes))
    }
}

impl fmt::Display for EntryName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for EntryName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EntryName({self})")
    }
}

/// A place in the log: the number of an entry and the hash of its bytes. The hash alone says which entry it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogPoint {
    /// The number of the entry.
    pub number: EntryNumber,
    /// The hash of its opened bytes with the signatures, [`crate::entry::hash_of`].
    pub hash: Hash48,
}

impl fmt::Display for LogPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.number, self.hash)
    }
}

/// How far a log had come when somebody looked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UpTo {
    /// It had no entry yet.
    Nothing,
    /// It had come to this entry.
    Entry(LogPoint),
}

/// Where a signed restore says that the log of a space ends.
impl From<LogEnd> for UpTo {
    fn from(end: LogEnd) -> UpTo {
        match end {
            LogEnd::Empty => UpTo::Nothing,
            LogEnd::Entry { number, hash } => UpTo::Entry(LogPoint {
                number: EntryNumber(number),
                hash,
            }),
        }
    }
}

impl fmt::Display for UpTo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UpTo::Nothing => write!(f, "the time before the first entry"),
            UpTo::Entry(point) => write!(f, "entry {}", point.number),
        }
    }
}

/// An entry and where it lies. The value of a head is exactly this, and an entry names the one before it in the same way, so whoever has
/// one entry can fetch the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntryRef {
    /// The number and the hash.
    pub point: LogPoint,
    /// The name of its object in the storage.
    pub name: EntryName,
}

impl EntryRef {
    /// The number of the entry.
    #[must_use]
    pub const fn number(&self) -> EntryNumber {
        self.point.number
    }

    /// The hash of the entry.
    #[must_use]
    pub const fn hash(&self) -> Hash48 {
        self.point.hash
    }

    /// The name of its object among the objects of the space's repository, for example
    /// `log/00000000000000a7-3f9c0b5e8d1246aa90b1c2d3e4f50617`. The number has 16 digits, so a list by name is in the order of the numbers.
    #[must_use]
    pub fn object(&self) -> String {
        format!("log/{:016x}-{}", self.point.number.get(), self.name)
    }

    /// The name of the sealed list of the versions that this entry brought ([`crate::VersionList`]). It lies beside the entry, so a device
    /// that lost a race deletes both.
    #[must_use]
    pub fn versions_object(&self) -> String {
        format!("{}.versions", self.object())
    }

    /// The name of the sealed table of a compaction or a checkpoint ([`crate::origins`]).
    #[must_use]
    pub fn origins_object(&self) -> String {
        format!("{}.origins", self.object())
    }

    /// The value of a head that points to this entry.
    #[must_use]
    pub fn to_head_value(&self) -> Vec<u8> {
        codec::write_head_value(self)
    }

    /// Reads [`EntryRef::to_head_value`].
    ///
    /// # Errors
    ///
    /// [`Unknown::HeadValue`]: the bytes are no head that this program can read.
    pub fn from_head_value(bytes: &[u8]) -> Result<EntryRef, Unknown> {
        codec::read_head_value(bytes)
    }

    pub(crate) fn to_value(self) -> Value {
        Value::Array(vec![
            Value::Uint(self.point.number.get()),
            Value::Bytes(self.point.hash.as_bytes().to_vec()),
            Value::Bytes(self.name.0.to_vec()),
        ])
    }
}

/// A head as a server or a folder shows it: which entry it points to, the number under which it stands, and the restore epoch that the
/// server gives with it. All three are claims. [`crate::check()`] compares them with the entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShownHead {
    pub(crate) number: EntryNumber,
    pub(crate) restore_epoch: RestoreEpoch,
    pub(crate) entry: EntryRef,
}

impl ShownHead {
    /// The answer of a server to `head_get`: the number and the restore epoch from its header, and the value of the head.
    ///
    /// # Errors
    ///
    /// [`Unknown::HeadValue`]: the value is no head that this program can read.
    pub fn from_server(
        number: EntryNumber,
        restore_epoch: RestoreEpoch,
        value: &[u8],
    ) -> Result<ShownHead, Unknown> {
        Ok(ShownHead {
            number,
            restore_epoch,
            entry: EntryRef::from_head_value(value)?,
        })
    }

    /// The head in a place without a server, for example a folder that another program keeps the same on several computers. Nobody counts
    /// there, so the number is the one that the value names, and nobody restores.
    ///
    /// # Errors
    ///
    /// [`Unknown::HeadValue`]: the value is no head that this program can read.
    pub fn from_folder(value: &[u8]) -> Result<ShownHead, Unknown> {
        let entry = EntryRef::from_head_value(value)?;
        Ok(ShownHead {
            number: entry.point.number,
            restore_epoch: RestoreEpoch::ZERO,
            entry,
        })
    }

    /// The number under which the head stands.
    #[must_use]
    pub const fn number(&self) -> EntryNumber {
        self.number
    }

    /// The restore epoch that the server gives.
    #[must_use]
    pub const fn restore_epoch(&self) -> RestoreEpoch {
        self.restore_epoch
    }

    /// The entry to fetch.
    #[must_use]
    pub const fn entry(&self) -> &EntryRef {
        &self.entry
    }
}
