//! Whole-file transforms: a file is rewritten into another byte stream that compresses better,
//! and back, bit for bit. They run before the file is cut into segments, because the formats
//! they reach (a whole JPEG image) cross segment boundaries.
//!
//! | id | transform | versions |
//! |---|---|---|
//! | 0 | none | 0 |
//! | 1 | JPEG images through Lepton ([`jpeg`]) | 1 |
//! | 2 | reserved: deflate reconstruction (PDF, ZIP, PNG, gzip); never written, refused by name |
//!
//! A forward transform is only ever returned after its output was decoded and compared with
//! the input; anything else (an error, a mismatch, the budget, the memory cap) means no
//! transform, and the file is compressed per segment as it is.

use std::io::{Read, Write};

use zeroize::Zeroizing;

use crate::{
    detect::Kind,
    error::Error,
    options::{Limits, Options},
};

pub mod jpeg;
pub(crate) mod scan;

pub use jpeg::JpegStats;

/// The id byte of no transform.
pub const TRANSFORM_NONE: u8 = 0;
/// The id byte of the JPEG (Lepton) transform, and the version this build writes.
pub const TRANSFORM_JPEG: u8 = 1;
pub const JPEG_VERSION: u8 = 1;
/// Kept for deflate reconstruction; not written or read by this version.
pub const TRANSFORM_DEFLATE: u8 = 2;

/// A transform, as a container names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformId {
    None,
    Jpeg,
}

impl TransformId {
    /// The id byte and the version this build writes.
    #[must_use]
    pub fn bytes(self) -> (u8, u8) {
        match self {
            TransformId::None => (TRANSFORM_NONE, 0),
            TransformId::Jpeg => (TRANSFORM_JPEG, JPEG_VERSION),
        }
    }

    /// The transform of an id byte and version, if this build reads it.
    pub fn from_bytes(id: u8, version: u8) -> Result<TransformId, Error> {
        match (id, version) {
            (TRANSFORM_NONE, 0) => Ok(TransformId::None),
            (TRANSFORM_JPEG, JPEG_VERSION) => Ok(TransformId::Jpeg),
            (TRANSFORM_JPEG, v) => Err(Error::Unsupported(format!(
                "JPEG transform version {v}"
            ))),
            (TRANSFORM_DEFLATE, _) => Err(Error::Unsupported(String::from(
                "the deflate reconstruction transform (id 2)",
            ))),
            (TRANSFORM_NONE, v) => Err(Error::Unsupported(format!("transform 0 version {v}"))),
            (other, _) => Err(Error::Unsupported(format!("transform {other}"))),
        }
    }
}

/// A file's transform, verified.
#[derive(Debug)]
pub struct Transformed {
    pub id: TransformId,
    /// The transformed stream: what gets cut into segments.
    pub bytes: Zeroizing<Vec<u8>>,
    pub jpeg: JpegStats,
}

/// What [`forward`] did.
#[derive(Debug)]
pub enum Forward {
    Applied(Transformed),
    /// No transform: why (none applies, it did not pay, it failed or did not verify, a cap).
    NotApplied(String),
}

/// Whether a file of `kind` and `len` bytes goes through a whole-file transform under
/// `options` (the caller must then hold the whole file in memory).
#[must_use]
pub fn wanted(kind: Kind, len: u64, options: &Options) -> Option<TransformId> {
    (options.transforms && kind.may_hold_jpegs() && len <= options.limits.max_transform_input)
        .then_some(TransformId::Jpeg)
}

/// The transform of `input` (a file of `kind`), already decoded and compared with `input`.
#[must_use]
pub fn forward(input: &[u8], kind: Kind, options: &Options) -> Forward {
    match wanted(kind, input.len() as u64, options) {
        None => Forward::NotApplied(String::from("no transform for this kind or size")),
        Some(TransformId::None) => Forward::NotApplied(String::from("no transform")),
        Some(TransformId::Jpeg) => match jpeg::forward(input, kind, options) {
            Ok((bytes, stats)) => Forward::Applied(Transformed {
                id: TransformId::Jpeg,
                bytes,
                jpeg: stats,
            }),
            Err(why) => Forward::NotApplied(why),
        },
    }
}

/// Decodes the transformed stream of `reader` (transform `id`) into `writer`; returns the bytes
/// written. `threads` is what Lepton may use.
pub fn inverse<R: Read, W: Write>(
    id: TransformId,
    reader: &mut R,
    writer: &mut W,
    limits: &Limits,
    threads: usize,
) -> Result<u64, Error> {
    match id {
        TransformId::None => {
            let copied = std::io::copy(&mut reader.take(limits.max_decoded_len.saturating_add(1)), writer)?;
            if copied > limits.max_decoded_len {
                return Err(Error::Limit(String::from(
                    "the decoded file would be larger than the cap",
                )));
            }
            Ok(copied)
        }
        TransformId::Jpeg => jpeg::inverse(reader, writer, limits, threads),
    }
}
