//! The versions of files that an entry brought.
//!
//! A file in a space has one version for each time that somebody saved it. What a version is, its size, its time and its chunks, stands in
//! a small object, the pointer (`azlin_content::pointer`). The pointer names the device of its author, and it has no signature. The entry
//! that brought the version into the space has one, so the entry says it: it names, by length and sum, a sealed list with the hash of each
//! version that came with it.
//!
//! It cannot be the other way round. The hash of an entry covers the files, the files cover the pointers, so no pointer can name the hash
//! of its own entry.
//!
//! Who wrote a version is asked in [`crate::origins`].

use core::fmt;
use std::collections::BTreeSet;

use azlin_known::{Read, Why};
use azlin_seams::{hash48, DeviceId, Hash48};

use crate::body::Sealed;
use crate::codec;
use crate::walk::Entries;

/// The most versions that one entry brings. Somebody who puts 50,000 files into a space at once makes four entries.
pub const MOST_VERSIONS: usize = 16_384;

/// The most bytes of a list, a page or a table with its seal. A list of [`MOST_VERSIONS`] has about 790,000 bytes and a page about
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

/// The versions that one entry brought.
///
/// The device that makes the entry writes the list, seals it with the key of the space, stores it as [`crate::EntryRef::versions_object`]
/// and names its length and its sum in the entry ([`crate::Versions::Listed`]). It lists only versions of its own: a version whose pointer
/// names another device is not taken as that device's because this entry lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionList(pub(crate) BTreeSet<VersionId>);

/// More than [`MOST_VERSIONS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "one entry brings at most {} versions, and here are {count}",
    MOST_VERSIONS
)]
pub struct TooManyVersions {
    /// How many there are.
    pub count: usize,
}

impl VersionList {
    /// The list of these versions.
    ///
    /// # Errors
    ///
    /// [`TooManyVersions`]: the device makes several entries.
    pub fn new(
        versions: impl IntoIterator<Item = VersionId>,
    ) -> Result<VersionList, TooManyVersions> {
        let versions: BTreeSet<VersionId> = versions.into_iter().collect();
        if versions.len() > MOST_VERSIONS {
            return Err(TooManyVersions {
                count: versions.len(),
            });
        }
        Ok(VersionList(versions))
    }

    /// Whether the entry brought this version.
    #[must_use]
    pub fn has(&self, version: &VersionId) -> bool {
        self.0.contains(version)
    }

    /// The versions, in the order of their hashes.
    pub fn iter(&self) -> impl Iterator<Item = &VersionId> {
        self.0.iter()
    }

    /// The bytes to seal.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::write_versions(&self.0)
    }

    /// Reads [`VersionList::to_bytes`].
    ///
    /// # Errors
    ///
    /// [`ListFault::Unreadable`] or [`ListFault::Newer`].
    pub fn from_bytes(bytes: &[u8]) -> Result<VersionList, ListFault> {
        codec::read_versions(bytes).map(VersionList)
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
