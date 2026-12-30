//! Whole-file transforms: a file is rewritten into another byte stream that compresses better,
//! and back, bit for bit. They run before the file is cut into segments, because what they
//! reach (a whole JPEG image, a whole deflate stream) crosses segment boundaries.
//!
//! | id | transform | versions |
//! |---|---|---|
//! | 0 | none | 0 |
//! | 1 | JPEG images through Lepton ([`jpeg`]) | 1 |
//! | 2 | containers: deflate streams rebuilt by azlin-preflate, JPEG images through Lepton ([`deflate`]) | 1 |
//!
//! Both write the record stream of [`records`]. A forward transform is only ever returned after
//! its output was decoded and compared with the input; anything else (an error, a mismatch,
//! the budget, the memory cap) means no transform, and the file is compressed per segment as
//! it is.
//!
//! A program built without the feature `pictures` has neither Lepton nor azlin-preflate. It knows
//! the ids above, but makes no transform ([`wanted`] is `None` for every file) and undoes none:
//! [`inverse`] of 1 or 2 is [`Error::Unsupported`].

use std::io::{Read, Write};

use zeroize::Zeroizing;

use crate::{
    detect::Kind,
    error::Error,
    options::{Limits, Options},
};

#[cfg(feature = "pictures")]
mod allowance;
#[cfg(feature = "pictures")]
pub(crate) mod deflate;
#[cfg(feature = "pictures")]
pub(crate) mod jpeg;
#[cfg(feature = "pictures")]
mod lepton;
#[cfg(feature = "pictures")]
mod lepton_header;
pub(crate) mod marker;
#[cfg(feature = "pictures")]
pub(crate) mod records;
#[cfg(feature = "pictures")]
pub(crate) mod scan;
pub(crate) mod wall;
#[cfg(feature = "pictures")]
mod work;

/// Removes the poison pill's markers in a folder that expired ([`marker`]'s module doc); the
/// application runs it when it names the folder ([`crate::Options::poison_dir`]).
pub use marker::sweep as sweep_markers;

/// The id byte of no transform.
pub const TRANSFORM_NONE: u8 = 0;
/// The id byte of the JPEG (Lepton) transform, and the version this build writes.
pub const TRANSFORM_JPEG: u8 = 1;
pub const JPEG_VERSION: u8 = 1;
/// The id byte of the container (deflate and Lepton) transform, and its version.
pub const TRANSFORM_CONTAINERS: u8 = 2;
pub const CONTAINERS_VERSION: u8 = 1;

/// The most plain text one byte of deflate data can stand for (a 258-byte match in under two
/// bits, RFC 1951).
pub(crate) const MAX_DEFLATE_EXPANSION: u64 = 1032;

/// What a program without the feature `pictures` says about a file with transform 1 or 2.
#[cfg(not(feature = "pictures"))]
const NOT_IN_THIS_PROGRAM: &str = "the part that rebuilds recompressed pictures and documents is \
                                   not in this program (feature `pictures`)";

/// A transform, as a container names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformId {
    None,
    Jpeg,
    Containers,
}

impl TransformId {
    /// The id byte and the version this build writes.
    #[must_use]
    pub fn bytes(self) -> (u8, u8) {
        match self {
            TransformId::None => (TRANSFORM_NONE, 0),
            TransformId::Jpeg => (TRANSFORM_JPEG, JPEG_VERSION),
            TransformId::Containers => (TRANSFORM_CONTAINERS, CONTAINERS_VERSION),
        }
    }

    /// The transform of an id byte and version, if this build reads it.
    pub fn from_bytes(id: u8, version: u8) -> Result<TransformId, Error> {
        match (id, version) {
            (TRANSFORM_NONE, 0) => Ok(TransformId::None),
            (TRANSFORM_JPEG, JPEG_VERSION) => Ok(TransformId::Jpeg),
            (TRANSFORM_CONTAINERS, CONTAINERS_VERSION) => Ok(TransformId::Containers),
            (other, v) => Err(Error::Unsupported(format!("transform {other} version {v}"))),
        }
    }
}

/// What the Lepton part of a transform did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JpegStats {
    /// Images the scan found.
    pub found: u32,
    /// Images stored as Lepton data, and their bytes before and after.
    pub recompressed: u32,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// Images left as they were: over the time budget, over the memory cap, or refused by
    /// Lepton (it failed, saved under 5 %, or its output did not decode to the image).
    pub over_budget: u32,
    pub over_memory: u32,
    pub refused: u32,
}

/// What the deflate part of a transform did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeflateStats {
    /// Deflate streams found.
    pub found: u32,
    /// Streams stored as plain text and reconstruction data: their bytes in the file and the
    /// plain text's bytes.
    pub recompressed: u32,
    pub bytes_in: u64,
    pub plain_bytes: u64,
    /// Streams left as they were: over the time budget, over the memory cap, not analysable
    /// (or not rebuilt bit-exact), or not worth it (zstd does not beat the deflate stream).
    pub over_budget: u32,
    pub over_memory: u32,
    pub refused: u32,
    pub not_worth: u32,
}

/// A file's transform, verified.
#[derive(Debug)]
pub struct Transformed {
    pub id: TransformId,
    /// The transformed stream: what gets cut into segments.
    pub bytes: Zeroizing<Vec<u8>>,
    pub jpeg: JpegStats,
    pub deflate: DeflateStats,
}

/// What [`forward`] did.
#[derive(Debug)]
pub enum Forward {
    Applied(Transformed),
    /// No transform: why (none applies, it did not pay, it failed or did not verify, a cap).
    NotApplied(String),
}

/// Whether a file of `kind` and `len` bytes goes through a whole-file transform under
/// `options` (the caller must then hold the whole file in memory), and which. Always `None` in a
/// program without the feature `pictures`.
#[must_use]
pub fn wanted(kind: Kind, len: u64, options: &Options) -> Option<TransformId> {
    if !cfg!(feature = "pictures")
        || !options.transforms
        || len > options.limits.max_transform_input
    {
        return None;
    }
    if kind.holds_deflate_streams() {
        Some(TransformId::Containers)
    } else if kind.may_hold_jpegs() {
        Some(TransformId::Jpeg)
    } else {
        None
    }
}

/// The most bytes the transformed stream of a file of at most `max_decoded_len` bytes may hold
/// under transform `id`: a decoder stops reading segments past it. Without a transform it is the
/// file; Lepton data is smaller than its image (a little more is allowed for the records of a
/// file Lepton barely shrank); the plain text of a deflate stream may be up to 1032 times the
/// stream (deflate's largest ratio).
#[must_use]
pub fn max_transformed_len(id: TransformId, max_decoded_len: u64) -> u64 {
    match id {
        TransformId::None => max_decoded_len,
        TransformId::Jpeg => max_decoded_len.saturating_add(max_decoded_len / 16 + 4096),
        TransformId::Containers => max_decoded_len
            .saturating_mul(MAX_DEFLATE_EXPANSION)
            .saturating_add(4096),
    }
}

/// The kind the codec stage treats a transformed stream as. Lepton's output is as dense as the
/// JPEG it came from; the containers transform turns deflated bytes into plain text, which the
/// codecs then compress even when the file's own kind is dense (PNG, gzip).
#[must_use]
pub fn codec_kind(kind: Kind, id: TransformId) -> Kind {
    match id {
        TransformId::Containers if kind.is_dense() => Kind::Binary,
        _ => kind,
    }
}

/// The transform of `input` (a file of `kind`), already decoded and compared with `input`.
///
/// The analysis runs behind a wall ([`wall`]): a file that makes it panic is stored as it is. With
/// [`Options::poison_dir`] it is bracketed by a marker too ([`marker`]): a file whose analysis never
/// came back [`marker::ANALYSIS_TRIES`] times (it ended the program some other way) is not analysed
/// again; one that was only interrupted is.
#[must_use]
pub fn forward(input: &[u8], kind: Kind, options: &Options) -> Forward {
    if wanted(kind, input.len() as u64, options).is_some() && marker::has_stopped(input) {
        return Forward::NotApplied(String::from(
            "the analysis of this file has stopped before: it is stored as it is",
        ));
    }
    // Held until the analysis is over, then removed; a process that ends inside it leaves it.
    let marker = match wanted(kind, input.len() as u64, options) {
        None | Some(TransformId::None) => None,
        Some(_) => match options.poison_dir.as_deref() {
            Some(dir) => match marker::Marker::enter(dir, input) {
                marker::Entered::Clear(marker) => Some(marker),
                marker::Entered::Left => {
                    return Forward::NotApplied(format!(
                        "the analysis of this file has ended the program {} times: it is stored as it is",
                        marker::ANALYSIS_TRIES
                    ))
                }
                marker::Entered::Unavailable => None,
            },
            None => None,
        },
    };
    if wanted(kind, input.len() as u64, options).is_none() {
        return forward_here(input, kind, options);
    }
    match wall::forward_contained(input, kind, options) {
        Ok(forward) => forward,
        Err(fault) => {
            if matches!(fault, azlin_contain::Fault::Panicked(_)) {
                marker::stopped(input, marker);
            }
            Forward::NotApplied(format!("the analysis: {fault}"))
        }
    }
}

/// [`forward`] on this thread, without the marker.
fn forward_here(input: &[u8], kind: Kind, options: &Options) -> Forward {
    let applied = match wanted(kind, input.len() as u64, options) {
        None | Some(TransformId::None) => Err(String::from("no transform for this kind or size")),
        #[cfg(not(feature = "pictures"))]
        Some(TransformId::Jpeg | TransformId::Containers) => Err(String::from(NOT_IN_THIS_PROGRAM)),
        #[cfg(feature = "pictures")]
        Some(TransformId::Jpeg) => jpeg::forward(input, kind, options).map(|(bytes, jpeg)| Transformed {
            id: TransformId::Jpeg,
            bytes,
            jpeg,
            deflate: DeflateStats::default(),
        }),
        #[cfg(feature = "pictures")]
        Some(TransformId::Containers) => {
            deflate::forward(input, kind, options).map(|(bytes, jpeg, deflate)| Transformed {
                id: TransformId::Containers,
                bytes,
                jpeg,
                deflate,
            })
        }
    };
    match applied {
        Ok(transformed) => Forward::Applied(transformed),
        Err(why) => Forward::NotApplied(why),
    }
}

/// [`inverse`] of a stream held in memory whole, behind the wall ([`wall`]): the decoders run over
/// bytes any member of the drive can have written, and a stream that makes one panic is a damaged
/// one, not the end of the program. It is not decoded again while the program runs. With
/// `poison_dir` the decode is bracketed by a marker too ([`marker`]): a stream that has ended
/// [`marker::DECODE_TRIES`] decodes, in whatever way, is refused by name (`Error::Unsupported`)
/// also by the next start. No transform (`id` none) needs neither.
pub fn inverse_guarded<W: Write>(
    id: TransformId,
    input: &[u8],
    writer: &mut W,
    limits: &Limits,
    threads: usize,
    poison_dir: Option<&std::path::Path>,
) -> Result<u64, Error> {
    if id == TransformId::None {
        return inverse(id, &mut &*input, writer, limits, threads);
    }
    let marker = marker::enter_decode(poison_dir, input)?;
    match wall::inverse_contained(id, &mut &*input, writer, limits, threads) {
        Ok(decoded) => decoded,
        Err(fault) => {
            if matches!(fault, azlin_contain::Fault::Panicked(_)) {
                marker::stopped(input, marker);
            }
            Err(wall::error_of(fault))
        }
    }
}

/// Decodes the transformed stream of `reader` (transform `id`) into `writer`; returns the bytes
/// written. `threads` is what Lepton may use. The decoders run on the calling thread: a panic in
/// them ends a program that aborts on panics. [`inverse_guarded`] and [`crate::decode_to`] are for
/// bytes of others.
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
        #[cfg(feature = "pictures")]
        TransformId::Jpeg => records::decode_records(
            reader,
            &mut records::WriterSink { writer },
            records::Allowed::Jpeg,
            limits,
            threads,
        ),
        #[cfg(feature = "pictures")]
        TransformId::Containers => records::decode_records(
            reader,
            &mut records::WriterSink { writer },
            records::Allowed::Containers,
            limits,
            threads,
        ),
        #[cfg(not(feature = "pictures"))]
        TransformId::Jpeg | TransformId::Containers => {
            // Neither the stream nor the threads are of use here: the decoder is not in this program.
            let _ = threads;
            Err(Error::Unsupported(String::from(NOT_IN_THIS_PROGRAM)))
        }
    }
}
