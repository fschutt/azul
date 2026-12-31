//! The files that an entry touched, and the versions that it brought.
//!
//! A file in a space has one version for each time that somebody saved it. What a version is, its size, its time and its chunks, stands in
//! a small object, the pointer (`azlin_content::pointer`). The pointer names the device of its author, and it has no signature. The entry
//! that brought the version into the space has one, so the entry says it: it names, by length and sum, a sealed list with a row for each file
//! that it touched, and a row names the versions of the file by their hashes ([`Row`]).
//!
//! It cannot be the other way round. The hash of an entry covers the files, the files cover the pointers, so no pointer can name the hash
//! of its own entry.
//!
//! Who wrote a version is asked in [`crate::origins`].

use azlin_known::{Read, Why};
use azlin_seams::{hash48, DeviceId, Hash48};
use core::fmt;

use crate::body::Sealed;
use crate::codec;
use crate::kind::Row;
use crate::walk::Entries;

/// The most files that one entry touches. Somebody who puts 50,000 files into a space at once makes four entries.
pub const MOST_ROWS: usize = 16_384;

/// The most versions on one page of a table ([`crate::origins`]). Those of one entry always fit on one page.
pub const MOST_VERSIONS: usize = MOST_ROWS;

/// The most bytes of a list, a page or a table with its seal. A list of [`MOST_ROWS`] has at most about 1,700,000 bytes and a page about
/// 2,500,000.
pub const MOST_LIST_BYTES: u64 = 4 * 1024 * 1024;

/// The hash domain of a version.
const VERSION_DOMAIN: &str = "azlin-space-version-v1";

/// One version of a file: the SHA-384 hash of the bytes of its pointer. A compaction packs the chunks of a file again and leaves its
/// pointer as it is, so a version keeps this name for as long as it is kept.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VersionId(Hash48);

impl VersionId {
    /// The version with this pointer, in the one form that a pointer has (`PointerV2::to_cbor`).
    #[must_use]
    pub fn of(pointer: &[u8]) -> VersionId {
        VersionId(hash48(VERSION_DOMAIN, &[pointer]))
    }

    pub(crate) const fn from_hash(hash: Hash48) -> VersionId {
        VersionId(hash)
    }

    /// The hash.
    #[must_use]
    pub const fn hash(&self) -> &Hash48 {
        &self.0
    }
}

impl fmt::Display for VersionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Debug for VersionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VersionId({self})")
    }
}

/// A version of a file and the device that its pointer names as the author. The second is a claim until somebody has asked
/// [`crate::Origins::who_wrote`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileVersion {
    /// The version.
    pub id: VersionId,
    /// The field `author_device` of the pointer.
    pub author_device: DeviceId,
}

/// The files that one entry touched, with a row for each.
///
/// The device that makes the entry writes the list, seals it with the key of the space, stores it as [`crate::EntryRef::rows_object`]
/// and names its length and its sum in the entry ([`crate::Kind::Change`]). A version whose pointer names another device is not taken as
/// that device's because this entry lists it. Example: Bob brings back Anna's version of last week, and it stays Anna's.
///
/// The rows stand in one order, so one change has one list. Two rows can be the same: somebody puts two empty files into a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowList(Vec<Row>);

/// More than [`MOST_ROWS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("one entry touches at most {} files, and here are {count}", MOST_ROWS)]
pub struct TooManyRows {
    /// How many there are.
    pub count: usize,
}

impl RowList {
    /// The list of these rows.
    ///
    /// # Errors
    ///
    /// [`TooManyRows`]: the device makes several entries.
    pub fn new(rows: impl IntoIterator<Item = Row>) -> Result<RowList, TooManyRows> {
        let mut rows: Vec<Row> = rows.into_iter().collect();
        if rows.len() > MOST_ROWS {
            return Err(TooManyRows { count: rows.len() });
        }
        rows.sort_unstable();
        Ok(RowList(rows))
    }

    /// The rows in their order: first the new files, then the changed ones, those that are gone, and those with another path.
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.0
    }

    /// How many files the entry took away.
    #[must_use]
    pub fn gone(&self) -> u64 {
        let gone = |row: &&Row| matches!(row, Row::Gone { .. });
        self.0.iter().filter(gone).count() as u64
    }

    /// The versions that the entry brought, in the order of the rows.
    pub fn brought(&self) -> impl Iterator<Item = &VersionId> {
        self.0.iter().filter_map(Row::brought)
    }

    /// Whether the entry brought this version.
    #[must_use]
    pub fn has_brought(&self, version: &VersionId) -> bool {
        self.brought().any(|brought| brought == version)
    }

    /// The bytes to seal.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::write_rows(&self.0)
    }

    /// Reads [`RowList::to_bytes`].
    ///
    /// # Errors
    ///
    /// [`ListFault::Unreadable`] or [`ListFault::Newer`].
    pub fn from_bytes(bytes: &[u8]) -> Result<RowList, ListFault> {
        codec::read_rows(bytes).map(RowList)
    }
}

/// Fetches the lists of a space's log beside its entries, and opens their seal.
pub trait Lists: Entries {
    /// The bytes of an object as they lie in the storage. Nothing about them is believed. A signed entry says that they are `len` bytes, so
    /// nobody has to fetch more than that.
    fn sealed(&self, object: &str, len: u64) -> Read<Vec<u8>>;

    /// Opens the seal of the object with the key of the space. This is asked only for bytes that have the length and the sum that a signed
    /// entry names.
    fn open(&self, object: &str, sealed: &[u8]) -> Read<Vec<u8>>;
}

/// Why a list cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ListFault {
    /// The storage gave other bytes than the ones that the signed entry names.
    #[error("the storage gave other bytes than the ones that the signed entry names")]
    OtherBytes,
    /// The entry names a list that is longer than any list may be.
    #[error("it is longer than {} bytes", MOST_LIST_BYTES)]
    TooLong,
    /// The storage does not have it.
    #[error("the storage does not have it")]
    Missing,
    /// It could not be fetched or opened.
    #[error("it was not read: {0}")]
    NotRead(Why),
    /// Its bytes have not the form of a list.
    #[error("it cannot be read")]
    Unreadable,
    /// A newer version of the program made it.
    #[error("a newer version of this program made it (form {form})")]
    Newer {
        /// The number of the form.
        form: u64,
    },
}

impl ListFault {
    /// Whether it can be read in a moment although nobody writes it anew: when the connection is back, or with a newer program.
    pub(crate) const fn may_pass(&self) -> bool {
        match self {
            ListFault::NotRead(_) | ListFault::Newer { .. } => true,
            ListFault::OtherBytes
            | ListFault::TooLong
            | ListFault::Missing
            | ListFault::Unreadable => false,
        }
    }
}

/// Fetches an object that a signed entry names, compares its length and its sum, and opens it.
pub(crate) fn opened(
    lists: &dyn Lists,
    object: &str,
    named: &Sealed,
) -> Result<Vec<u8>, ListFault> {
    if named.len > MOST_LIST_BYTES {
        return Err(ListFault::TooLong);
    }
    let sealed = there(lists.sealed(object, named.len))?;
    if Sealed::of(&sealed) != *named {
        return Err(ListFault::OtherBytes);
    }
    there(lists.open(object, &sealed))
}

fn there(answer: Read<Vec<u8>>) -> Result<Vec<u8>, ListFault> {
    match answer {
        Read::Known(bytes) => Ok(bytes),
        Read::NotThere => Err(ListFault::Missing),
        Read::NotKnown(why) => Err(ListFault::NotRead(why)),
    }
}
