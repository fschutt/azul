//! The compression of one chunk.
//!
//! A chunk is compressed like a part of a file in the format from before, with the same bytes for the same methods. So whoever reads a link needs one set of
//! decoders.

use std::cell::RefCell;

use azlin_compress::{segment, Error};
use azlin_content::{limits::AVG_CHUNK, ChunkLen, Codec, CodecError, Compressed, Compressor};
use zeroize::Zeroizing;

use crate::crypto::codec::{Compression, Encoded, Encoder};

/// The compressor of one file. It looks at the first chunk to see what kind of file this is, and gives up on a file that does not get smaller.
pub(super) struct Squeeze {
    encoder: RefCell<Encoder>,
}

/// About so many bytes come at once: the usual size of a chunk. The time that the compression may take is counted in such parts.
pub(super) const PART: u32 = AVG_CHUNK.get();

impl Squeeze {
    /// `extension` is that of the name of the file, for example `pdf`. `len` is how long the file is, when that is known.
    pub(super) fn new(how: Compression, extension: Option<&str>, len: Option<u64>) -> Squeeze {
        Squeeze::with(Encoder::new(how.options(PART, extension), None, len))
    }

    pub(super) fn with(encoder: Encoder) -> Squeeze {
        Squeeze {
            encoder: RefCell::new(encoder),
        }
    }

    /// For a file that was changed as a whole before it was cut ([`super::whole`]). `kind` is what the bytes are now.
    pub(super) fn of_kind(how: Compression, extension: Option<&str>, kind: azlin_compress::Kind, len: u64) -> Squeeze {
        Squeeze::with(Encoder::new(how.options(PART, extension), Some(kind), Some(len)))
    }

    /// For reading, and for chunks that are stored as they are.
    pub(super) fn none() -> Squeeze {
        Squeeze::with(Encoder::new(None, None, None))
    }
}

impl Compressor for Squeeze {
    fn compress(&self, plain: &[u8]) -> Result<Option<Compressed>, CodecError> {
        let encoded = self.encoder.borrow_mut().encode(plain).map_err(|_| CodecError::Failed)?;
        match encoded {
            Encoded::Stored => Ok(None),
            Encoded::Compressed { codec, data } => Ok(Some((Codec::from_byte(codec.byte())?, data))),
        }
    }

    fn decompress(&self, codec: Codec, stored: &[u8], most: ChunkLen) -> Result<Zeroizing<Vec<u8>>, CodecError> {
        // It gives exactly so many bytes, or an error: the length of a chunk stands in the pointer.
        segment::decode_segment(codec.byte(), stored, most.as_usize()).map_err(|why| match why {
            Error::Unsupported(_) => CodecError::Unsupported(codec.byte()),
            Error::Damaged(_) | Error::Limit(_) | Error::Io(_) | Error::Codec(_) => CodecError::Damaged,
        })
    }
}

#[cfg(test)]
#[path = "squeeze_test.rs"]
mod tests;
