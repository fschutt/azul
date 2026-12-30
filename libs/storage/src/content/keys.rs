//! The keys of the chunks of a drive.
//!
//! One key makes the names and the keys of the chunks from their content, and the places at which files are cut. It stays the same for as long as the
//! drive lives: with another one no chunk would be found again, and every file would go up anew. The other keys seal the lists of the packs. There is a new
//! one after each change of the drive's key, so whoever has only the keys from before cannot see what new packs hold.

use azlin_content::{identity, pack::SealKey, prune::SealKeys, Chunker, ChunkId, GearTable, KChunk};
use azlin_keys::SpaceId;

use crate::DriveError;

/// Two drives have the same key of the chunks when this text gets the same name.
const WHICH: &[u8] = b"which key makes the names of the chunks?";

/// The keys of the chunks of a drive, and the space that is in the name of each pack.
pub struct ContentKeys {
    space: SpaceId,
    chunk: KChunk,
    chunker: Chunker,
    /// The newest one first.
    seal: Vec<SealKey>,
    which: ChunkId,
}

impl ContentKeys {
    /// `seal` are the keys for the lists of the packs, the newest one first.
    ///
    /// # Errors
    ///
    /// There is none, so no pack could be made.
    pub fn new(space: SpaceId, chunk: KChunk, seal: Vec<SealKey>) -> Result<ContentKeys, DriveError> {
        if seal.is_empty() {
            return Err(DriveError::Protocol(String::from("a drive without a key for its packs")));
        }
        let chunker = Chunker::new(GearTable::keyed(&chunk));
        let (_, which) = identity(&chunk, WHICH);
        Ok(ContentKeys {
            space,
            chunk,
            chunker,
            seal,
            which,
        })
    }

    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    pub(crate) const fn chunk(&self) -> &KChunk {
        &self.chunk
    }

    pub(crate) const fn chunker(&self) -> &Chunker {
        &self.chunker
    }

    /// The key for new packs.
    pub(crate) fn newest(&self) -> Result<SealKey, DriveError> {
        let newest = self.seal.first().map(SealKey::duplicate);
        newest.ok_or_else(|| DriveError::Protocol(String::from("a drive without a key for its packs")))
    }

    pub(crate) fn seal_keys(&self) -> Result<SealKeys, DriveError> {
        let older = self.seal.iter().skip(1).map(SealKey::duplicate);
        Ok(SealKeys::new(self.newest()?, older))
    }

    /// Whether a chunk that was made with the one is found with the other.
    pub(crate) fn are_for_the_same_chunks(&self, other: &ContentKeys) -> bool {
        self.space == other.space && self.which == other.which
    }
}

/// Prints no key.
impl std::fmt::Debug for ContentKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContentKeys").field("space", &self.space).finish_non_exhaustive()
    }
}
