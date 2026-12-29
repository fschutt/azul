//! A body with many documents, one behind the other.
//!
//! A `watch` goes on for days, and a list of 1,000 links is too long for one document. Such a body ([`crate::body::BodyLength::Frames`]) is a row
//! of frames: four bytes with a length, the most significant first, and then so many bytes of a document that is written like a header. A reader
//! looks at the length ([`room`]), takes memory for this one document, and is done with it before the next one.
//!
//! The end of the stream is the end of the row. Where a row can break off, the header in front of it says how many documents there are.

use crate::{
    bad::{Bad, NotWritten},
    body::within,
    head::Header,
};

/// The length in front of each document.
pub const FRAME_PREFIX_BYTES: usize = 4;

/// How many bytes to read for the next document of the type `H`.
///
/// # Errors
///
/// It says a longer document than an `H` can be.
pub fn room<H: Header>(prefix: [u8; FRAME_PREFIX_BYTES]) -> Result<usize, Bad> {
    within(u32::from_be_bytes(prefix), H::MOST)
}

/// A document with its length in front.
///
/// # Errors
///
/// See [`Header::encode`].
pub fn frame<H: Header>(document: &H) -> Result<Vec<u8>, NotWritten> {
    let bytes = document.encode()?;
    let length = u32::try_from(bytes.len()).map_err(|_| Bad::TooLong {
        bytes: bytes.len() as u64,
        most: H::MOST,
    })?;
    Ok([&length.to_be_bytes()[..], &bytes[..]].concat())
}
