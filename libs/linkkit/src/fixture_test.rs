//! Files and packs for the tests of this crate.

use std::collections::BTreeMap;

use azlin_content::{
    pack::{AddOutcome, PackBuilder, PackGeometry, Padding, SealKey},
    seal_chunk, ChunkRef, Codec, CompressPolicy, Compressed, Compressor, FileSize, KChunk,
    PackClass, PackId, StoredOnly,
};
use azlin_keys::{Entropy, Epoch, Secret, SpaceId};
use azul_crypto::hash::blake3_256;
use zeroize::Zeroizing;

use crate::list::{Changed, SharedFile, SharedList, Source, Unpack};

pub(crate) const SPACE: SpaceId = SpaceId::from_bytes([9; 16]);
/// The length of a piece in these packs.
pub(crate) const PIECE: usize = 1000;

/// The packs of a storage, by their id.
pub(crate) type Packs = BTreeMap<PackId, Vec<u8>>;

/// A list with these files, whose pieces lie one behind the other in one pack.
pub(crate) fn shared(files: &[(&str, &[u8])], entropy: &mut dyn Entropy) -> (SharedList, Packs) {
    let key = KChunk::from_secret(Secret::from_bytes([5; 32]));
    let trailer = SealKey {
        epoch: Epoch::FIRST,
        key: Secret::from_bytes([6; 32]),
    };
    let mut pack = PackBuilder::new(
        SPACE,
        PackClass::Content,
        trailer,
        PackGeometry::DEFAULT,
        Padding::None,
    );
    let mut pieces = Vec::new();
    for (_, bytes) in files {
        let mut of_file = Vec::new();
        for plain in bytes.chunks(PIECE) {
            let (meta, blob) =
                seal_chunk(&SPACE, &key, plain, &StoredOnly, CompressPolicy::default()).unwrap();
            assert_eq!(pack.add(meta.id, &blob).unwrap(), AddOutcome::Fits);
            of_file.push(meta);
        }
        pieces.push(of_file);
    }
    let pack = pack.finish(true, entropy).unwrap();
    let files = files
        .iter()
        .zip(pieces)
        .map(|((name, bytes), pieces)| SharedFile {
            name: (*name).to_string(),
            size: FileSize::new(bytes.len() as u64),
            blake3: blake3_256(bytes),
            transform: None,
            chunks: pieces
                .into_iter()
                .map(|meta| {
                    let entry = pack
                        .entries()
                        .iter()
                        .find(|entry| entry.id == meta.id)
                        .unwrap();
                    ChunkRef {
                        full: meta.full,
                        raw_len: meta.raw_len,
                        pack: pack.id(),
                        offset: entry.offset,
                        stored_len: entry.length,
                    }
                })
                .collect(),
        });
    let list = SharedList {
        space: SPACE,
        made: 1_800_000_000,
        source: Source::Storage,
        files: files.collect(),
    };
    let packs = Packs::from([(pack.id(), pack.into_bytes())]);
    (list, packs)
}

/// What a test unpacks with: nothing is packed, and the one transform, number 7, turns the bytes around.
pub(crate) struct TurnedAround;

impl Compressor for TurnedAround {
    fn compress(&self, plain: &[u8]) -> Result<Option<Compressed>, azlin_content::CodecError> {
        StoredOnly.compress(plain)
    }

    fn decompress(
        &self,
        codec: Codec,
        stored: &[u8],
        most: azlin_content::ChunkLen,
    ) -> Result<Zeroizing<Vec<u8>>, azlin_content::CodecError> {
        StoredOnly.decompress(codec, stored, most)
    }
}

impl Unpack for TurnedAround {
    fn undo(
        &self,
        transform: &azlin_content::pointer::TransformRef,
        pieces: &[u8],
        size: FileSize,
    ) -> Result<Zeroizing<Vec<u8>>, Changed> {
        let file: Vec<u8> = pieces.iter().rev().copied().collect();
        if transform.id == 7 && file.len() as u64 == size.get() {
            Ok(Zeroizing::new(file))
        } else {
            Err(Changed)
        }
    }
}
