//! The packs of the test: sealed as an app seals them, and made from a number.
//!
//! The same number gives the same bytes, so a client that was started again goes on with the same pack and
//! needs no copy of it. The keys come from the number too, and what is in the packs is worth nothing.
//!
//! An entry of the log lies in a pack of its own ([`seal_entry`]). Its keys come from the value of the head that
//! names it, which every reader has.

use azlin_content::chunk::blob;
use azlin_content::pack::{
    chunk_range, rebuild_entries, AddOutcome, PackBuilder, PackGeometry, PackHeader, SealKey,
    SealedPack,
};
use azlin_content::{
    open_chunk, seal_chunk, seal_stored, ChunkLen, Codec, CompressPolicy, Full, KChunk, OpenAs,
    PackClass, PackLen, StoredOnly,
};
use azlin_keys::{Entropy, EntropyError, Epoch, Secret, SpaceId};
use azlin_proto::units::ByteSize;
use azlin_space_log::EntryRef;

/// The length of a chunk of the test.
const CHUNK: u64 = 256 * 1024;

/// The bytes that belong to one pack, in the order in which they are asked for.
struct FromNumber(blake3::OutputReader);

impl FromNumber {
    fn of(pack: u32, what: &str) -> FromNumber {
        let mut hash = blake3::Hasher::new_derive_key("azctl test native, bytes of a pack");
        hash.update(&pack.to_le_bytes()).update(what.as_bytes());
        FromNumber(hash.finalize_xof())
    }

    /// The same for the pack of an entry.
    fn of_entry(entry: &EntryRef, what: &str) -> FromNumber {
        let mut hash = blake3::Hasher::new_derive_key("azctl test native, keys of an entry");
        hash.update(&entry.to_head_value()).update(what.as_bytes());
        FromNumber(hash.finalize_xof())
    }

    fn secret(mut self) -> Secret<32> {
        let mut bytes = [0; 32];
        self.0.fill(&mut bytes);
        Secret::from_bytes(bytes)
    }
}

impl Entropy for FromNumber {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.0.fill(out);
        Ok(())
    }
}

/// Seals the pack with the number `pack`, about `bytes` long.
///
/// # Errors
/// The sentence of libs/content: more bytes than one pack holds, for example.
pub fn seal(space: SpaceId, pack: u32, bytes: ByteSize) -> Result<SealedPack, String> {
    let bytes = bytes.get();
    let fault = |why: &dyn std::fmt::Debug| format!("pack {pack} of {bytes} bytes: {why:?}");
    let mut content = FromNumber::of(pack, "content");
    let chunk_key = KChunk::from_secret(FromNumber::of(pack, "chunk key").secret());
    let seal_key = SealKey {
        epoch: Epoch::FIRST,
        key: FromNumber::of(pack, "seal key").secret(),
    };
    let geometry = PackGeometry::DEFAULT;
    let class = PackClass::Content;
    let mut builder = PackBuilder::new(space, class, seal_key, geometry, Default::default());
    let mut left = bytes;
    while left > 0 {
        let length = left.min(CHUNK);
        left -= length;
        let mut plain = vec![0; usize::try_from(length).map_err(|e| fault(&e))?];
        content.0.fill(&mut plain);
        let policy = CompressPolicy::plan();
        let (meta, sealed) =
            seal_chunk(&space, &chunk_key, &plain, &StoredOnly, policy).map_err(|e| fault(&e))?;
        match builder.add(meta.id, &sealed).map_err(|e| fault(&e))? {
            AddOutcome::Fits => {}
            full @ (AddOutcome::Full | AddOutcome::TooBigForAnyPack) => return Err(fault(&full)),
        }
    }
    builder
        .finish(true, &mut FromNumber::of(pack, "nonce"))
        .map_err(|e| fault(&e))
}

fn entry_seal(entry: &EntryRef) -> SealKey {
    SealKey {
        epoch: Epoch::FIRST,
        key: FromNumber::of_entry(entry, "seal key").secret(),
    }
}

/// Seals an entry of the log as it was `written`. The hash of these bytes stands in `entry`, so the same entry
/// gives the same pack and no key is used for two contents.
///
/// # Errors
/// The sentence of libs/content.
pub fn seal_entry(space: SpaceId, entry: &EntryRef, written: &[u8]) -> Result<SealedPack, String> {
    let fault = |why: &dyn std::fmt::Debug| format!("the entry {entry:?}: {why:?}");
    let full = Full::from_secret(FromNumber::of_entry(entry, "chunk key").secret());
    let id = full.chunk_id();
    let sealed = seal_stored(&space, &full, &id, Codec::Stored, written).map_err(|e| fault(&e))?;
    let class = PackClass::Repository;
    let geometry = PackGeometry::DEFAULT;
    let seal_key = entry_seal(entry);
    let mut builder = PackBuilder::new(space, class, seal_key, geometry, Default::default());
    match builder.add(id, &sealed).map_err(|e| fault(&e))? {
        AddOutcome::Fits => {}
        full @ (AddOutcome::Full | AddOutcome::TooBigForAnyPack) => return Err(fault(&full)),
    }
    builder
        .finish(true, &mut FromNumber::of_entry(entry, "nonce"))
        .map_err(|e| fault(&e))
}

/// Opens [`seal_entry`].
///
/// # Errors
/// These bytes are not the pack of this entry in this space.
pub fn open_entry(space: SpaceId, entry: &EntryRef, pack: &[u8]) -> Result<Vec<u8>, String> {
    let fault = |why: &dyn std::fmt::Debug| format!("the entry {entry:?}: {why:?}");
    let chunks = rebuild_entries(pack, &space, &entry_seal(entry)).map_err(|e| fault(&e))?;
    let [chunk] = chunks.as_slice() else {
        return Err(fault(&chunks.len()));
    };
    let length = PackLen::from_len(pack.len()).ok_or_else(|| fault(&pack.len()))?;
    let header = PackHeader::parse(pack, length).map_err(|e| fault(&e))?;
    let range = chunk_range(chunk, &header).map_err(|e| fault(&e))?;
    let range = range.start.as_usize()..range.end.as_usize();
    let sealed = pack.get(range).ok_or_else(|| fault(&chunk.length))?;
    let full = Full::from_secret(FromNumber::of_entry(entry, "chunk key").secret());
    let plain = sealed.len().checked_sub(blob::OVERHEAD);
    let plain = plain.and_then(ChunkLen::from_len);
    let plain = plain.ok_or_else(|| fault(&sealed.len()))?;
    // the hash of the bytes is compared by the client library
    let who = OpenAs::Share;
    let opened = open_chunk(&space, &full, &chunk.id, sealed, plain, who, &StoredOnly);
    opened.map(|bytes| bytes.to_vec()).map_err(|e| fault(&e))
}

#[cfg(test)]
#[path = "pack_tests.rs"]
mod tests;
