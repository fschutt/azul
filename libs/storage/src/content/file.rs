//! A file whose bytes are chunks: its pointer, as it lies in the index.

use std::fmt;

use azlin_cbor::Limits;
use azlin_content::{
    pointer::{ChunkList, Decoded, PointerV2},
    ChunkRef, FileTime,
};
use azlin_keys::UnixTime;
use azul_crypto::hash::blake3_256;
use zeroize::Zeroizing;

use crate::{crypto::ObjectId, DriveError};

/// The pointer of one version of a file: its size, its time, the BLAKE3 of its bytes and the chunks that they are cut into.
///
/// The pointer says in which pack a chunk was when the file was written. The cleaning moves chunks into other packs and leaves the pointers as they are,
/// so whoever reads the file asks the index of the chunks for the place of today.
pub struct ChunkedFile {
    pointer: PointerV2,
    /// The one encoding of the pointer: the blob in the tree of the index.
    bytes: Zeroizing<Vec<u8>>,
    /// The name of this version: the first half of the BLAKE3 of `bytes`.
    id: ObjectId,
}

impl ChunkedFile {
    /// # Errors
    ///
    /// [`DriveError::Unsupported`] for a pointer that breaks a limit, such as a file with more than 16 million chunks.
    pub fn new(pointer: PointerV2) -> Result<ChunkedFile, DriveError> {
        let bytes = pointer.to_cbor().map_err(|why| DriveError::Unsupported(format!("a file like this: {why}")))?;
        let id = version_of(&bytes);
        Ok(ChunkedFile { pointer, bytes, id })
    }

    /// Reads the blob of a pointer.
    ///
    /// # Errors
    ///
    /// Why it cannot be read. [`newer_format`] tells a newer format from damage.
    pub fn read(bytes: &[u8]) -> Result<ChunkedFile, String> {
        match PointerV2::from_cbor(bytes, &Limits::OBJECT) {
            Ok(Decoded::Current(pointer)) => Ok(ChunkedFile {
                pointer: *pointer,
                bytes: Zeroizing::new(bytes.to_vec()),
                id: version_of(bytes),
            }),
            Ok(Decoded::Newer(format)) => Err(crate::meta::pointer::newer_reason(u32::from(format))),
            Err(why) => Err(format!("not a pointer of this format: {why}")),
        }
    }

    #[must_use]
    pub const fn pointer(&self) -> &PointerV2 {
        &self.pointer
    }

    /// The blob for the tree of the index. It holds the keys of the chunks, so it goes nowhere else.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[must_use]
    pub const fn id(&self) -> ObjectId {
        self.id
    }

    #[must_use]
    pub const fn size(&self) -> u64 {
        self.pointer.size.get()
    }

    /// In seconds since 1970. `None` for a file from before that.
    #[must_use]
    pub fn modified(&self) -> Option<u64> {
        u64::try_from(self.pointer.mtime.secs()).ok()
    }

    /// The BLAKE3 of the bytes of the file.
    #[must_use]
    pub const fn blake3(&self) -> [u8; 32] {
        self.pointer.blake3
    }

    /// Into how many chunks the file is cut.
    #[must_use]
    pub fn pieces(&self) -> u64 {
        match &self.pointer.chunks {
            ChunkList::Inline(chunks) => chunks.len() as u64,
            ChunkList::Object(list) => u64::from(list.count),
        }
    }

    /// How much room the chunks take in their packs. A file with more than 1,024 chunks has them in a list of its own, and then this is the size of
    /// the file: a little too much, and never too little.
    #[must_use]
    pub fn stored_size(&self) -> u64 {
        match &self.pointer.chunks {
            ChunkList::Inline(chunks) => chunks.iter().map(stored_len).sum(),
            ChunkList::Object(list) => list.total_raw.get(),
        }
    }

    /// The same bytes as another version of a file, with this time in seconds since 1970: what a copy is.
    ///
    /// # Errors
    ///
    /// As [`ChunkedFile::new`].
    pub fn dated(&self, now: u64) -> Result<ChunkedFile, DriveError> {
        let mut pointer = self.pointer.duplicate();
        pointer.mtime = time_of(now);
        pointer.created_at = UnixTime::from_secs(now);
        ChunkedFile::new(pointer)
    }
}

/// The time in seconds since 1970 as a pointer has it. A clock beyond the year 9999 gives the last second that a pointer takes.
pub(crate) fn time_of(now: u64) -> FileTime {
    let secs = i64::try_from(now.min(azlin_content::pointer::MAX_TIME_SECS)).unwrap_or(0);
    FileTime::new(secs, 0).unwrap_or(FileTime::UNIX_EPOCH)
}

fn stored_len(chunk: &ChunkRef) -> u64 {
    u64::from(chunk.stored_len.get())
}

fn version_of(bytes: &[u8]) -> ObjectId {
    let hash = blake3_256(bytes);
    let mut id = [0; 16];
    for (to, from) in id.iter_mut().zip(hash) {
        *to = from;
    }
    ObjectId(id)
}

/// Whether these are the bytes of a pointer with chunks. The other pointers are text.
#[must_use]
pub fn is_one(bytes: &[u8]) -> bool {
    // A map with at most 23 fields, which is what a pointer has.
    bytes.first().is_some_and(|first| (0xa0..=0xb8).contains(first))
}

/// The number of the format when a newer version of the app wrote this pointer.
#[must_use]
pub fn newer_format(bytes: &[u8]) -> Option<u32> {
    match PointerV2::from_cbor(bytes, &Limits::OBJECT) {
        Ok(Decoded::Newer(format)) => Some(u32::from(format)),
        Ok(Decoded::Current(_)) | Err(_) => None,
    }
}

/// One pointer has one encoding, so the bytes say everything.
impl PartialEq for ChunkedFile {
    fn eq(&self, other: &ChunkedFile) -> bool {
        self.bytes == other.bytes
    }
}

impl Eq for ChunkedFile {}

/// Prints no hash of a chunk: it is the key of the chunk.
impl fmt::Debug for ChunkedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChunkedFile").field("id", &self.id).field("pointer", &self.pointer).finish_non_exhaustive()
    }
}

#[cfg(test)]
#[path = "file_test.rs"]
mod tests;
