//! The chunk lists of long files.
//!
//! A pointer holds up to 1,024 chunks itself, which is a file of about 1 GB. The list of a longer file is a file of its own in `.azlin/lists`, so the pointer
//! stays small and a folder with films opens fast. The name of the list is the BLAKE3 of its bytes.
//!
//! The tree in which the lists lie is sealed with the key of the drive. So a list is not sealed a second time, and only gets a checksum with the space in it.

use azlin_content::{
    pointer::{decode_chunk_list, encode_chunk_list, ChunkList, ChunkListRef, ObjectSealer, SealError, INLINE_MAX_CHUNKS},
    ChunkRef,
};
use azlin_keys::SpaceId;
use azul_crypto::{ct::ct_eq, hash::Blake3Hasher};
use zeroize::Zeroizing;

use super::places;
use crate::DriveError;

/// Writes a checksum in front of a list.
struct Checksum;

const LEN: usize = 32;

impl Checksum {
    fn of(context: &[u8], list: &[u8]) -> [u8; LEN] {
        let mut hash = Blake3Hasher::new();
        // The length goes first, so no other division of the bytes has the same checksum.
        hash.update(&(context.len() as u64).to_le_bytes());
        hash.update(context);
        hash.update(list);
        hash.snapshot()
    }
}

impl ObjectSealer for Checksum {
    fn seal(&self, context: &[u8], list: &[u8]) -> Result<Vec<u8>, SealError> {
        Ok([Checksum::of(context, list).as_slice(), list].concat())
    }

    fn open(&self, context: &[u8], bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, SealError> {
        let (sum, list) = bytes.split_first_chunk::<LEN>().ok_or(SealError::Auth)?;
        if ct_eq(sum, &Checksum::of(context, list)) {
            Ok(Zeroizing::new(list.to_vec()))
        } else {
            Err(SealError::Auth)
        }
    }
}

/// The chunks of a file as its pointer has them, and the list that lies beside it when there are too many.
pub(super) fn written(chunks: Vec<ChunkRef>, space: SpaceId) -> Result<(ChunkList, Option<places::Note>), DriveError> {
    if chunks.len() <= INLINE_MAX_CHUNKS as usize {
        return Ok((ChunkList::Inline(chunks), None));
    }
    let (bytes, list) = encode_chunk_list(&chunks, &space, &Checksum).map_err(|why| DriveError::Unsupported(format!("a file like this: {why}")))?;
    let note = places::Note {
        path: places::of_list(&list.name),
        bytes: Some(bytes),
    };
    Ok((ChunkList::Object(list), Some(note)))
}

/// Reads a list. `path` is the file, for the error.
pub(crate) fn read(bytes: &[u8], list: &ChunkListRef, space: SpaceId, path: &str) -> Result<Vec<ChunkRef>, DriveError> {
    decode_chunk_list(bytes, list, &space, &Checksum).map_err(|why| DriveError::Corrupt {
        key: path.to_string(),
        reason: format!("the list of its chunks: {why}"),
    })
}

#[cfg(test)]
#[path = "lists_test.rs"]
mod tests;
