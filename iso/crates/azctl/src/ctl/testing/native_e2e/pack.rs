//! The packs of the test: sealed as an app seals them, and made from a number.
//!
//! The same number gives the same bytes, so a client that was started again goes on with the same pack and
//! needs no copy of it. The keys come from the number too, and what is in the packs is worth nothing.

use azlin_content::pack::{AddOutcome, PackBuilder, PackGeometry, SealKey, SealedPack};
use azlin_content::{seal_chunk, CompressPolicy, KChunk, PackClass, StoredOnly};
use azlin_keys::{Entropy, EntropyError, Epoch, Secret, SpaceId};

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
pub fn seal(space: SpaceId, pack: u32, bytes: u64) -> Result<SealedPack, String> {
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

#[cfg(test)]
#[path = "pack_tests.rs"]
mod tests;
