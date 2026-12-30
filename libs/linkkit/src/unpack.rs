//! The decoders of `azlin-compress` for whoever reads the files of a link ([`Unpack`]).
//!
//! A piece names its codec with the byte that `azlin-compress` uses too. A photo is stored as a whole in a smaller form
//! that gives the same bytes back, and so is a document with photos or packed parts inside. The [`TransformRef`] of such
//! a file has the number `256 * id + version` of the transform, for example 257 for version 1 of the one for photos.
//!
//! Example: a photo of 4,000,000 bytes is stored as 3,100,000 bytes in one piece. [`crate::list::Reading`] opens the
//! piece, and [`Unpacker`] makes the 4,000,000 bytes from it.

use std::path::PathBuf;

use azlin_compress::{
    segment::decode_segment,
    transform::{inverse_guarded, TransformId},
    Error, Limits,
};
use azlin_content::{
    pointer::TransformRef, ChunkLen, Codec, CodecError, Compressed, Compressor, FileSize,
};
use zeroize::Zeroizing;

use crate::list::{Unpack, Unreadable};

/// Unpacks the files of a link, and packs none.
#[derive(Clone, Debug, Default)]
pub struct Unpacker {
    /// A folder in which it notes the bytes it is working on. When they stop the program several times, for example
    /// because the system took its memory away, the file is refused by the next start. `None` in a browser, which has no
    /// such folder.
    pub notes: Option<PathBuf>,
}

impl Compressor for Unpacker {
    /// "Store it as it is": whoever reads a link writes no pieces.
    fn compress(&self, _plaintext: &[u8]) -> Result<Option<Compressed>, CodecError> {
        Ok(None)
    }

    fn decompress(
        &self,
        codec: Codec,
        stored: &[u8],
        most: ChunkLen,
    ) -> Result<Zeroizing<Vec<u8>>, CodecError> {
        // It answers exactly so many bytes: the length of a piece stands in the list.
        decode_segment(codec.byte(), stored, most.as_usize()).map_err(|why| match why {
            Error::Unsupported(_) => CodecError::Unsupported(codec.byte()),
            Error::Damaged(_) | Error::Limit(_) | Error::Io(_) | Error::Codec(_) => {
                CodecError::Damaged
            }
        })
    }
}

impl Unpack for Unpacker {
    fn undo(
        &self,
        transform: &TransformRef,
        pieces: &[u8],
        size: FileSize,
    ) -> Result<Zeroizing<Vec<u8>>, Unreadable> {
        let [id, version] = transform.id.to_be_bytes();
        let id = TransformId::from_bytes(id, version).map_err(unreadable)?;
        let limits = Limits {
            max_decoded_len: size.get(),
            ..Limits::default()
        };
        // The writer grows with the bytes that come, not with what the list says.
        let mut file = Zeroizing::new(Vec::new());
        inverse_guarded(id, pieces, &mut *file, &limits, 1, self.notes.as_deref())
            .map_err(unreadable)?;
        if u64::try_from(file.len()) == Ok(size.get()) {
            Ok(file)
        } else {
            Err(Unreadable::Changed)
        }
    }
}

/// `azlin-compress` says "unsupported" for a transform of a later version, for one that was left out of this program, and for a file that takes
/// more work than this version gives it.
fn unreadable(why: Error) -> Unreadable {
    match why {
        Error::Unsupported(_) => Unreadable::NotInThisProgram,
        Error::Damaged(_) | Error::Limit(_) | Error::Io(_) | Error::Codec(_) => Unreadable::Changed,
    }
}

#[cfg(test)]
#[path = "unpack_test.rs"]
mod unpack_test;
