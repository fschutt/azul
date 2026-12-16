//! The encoding of one part of a file in the shared cache. A file of an entry is cut into parts of at most 1 MiB (`PART_BYTES`) and each
//! part is stored on its own, `identity` (the bytes as they are) or `zstd` (one frame), with the encoding named in the row of the part.
//! A part decodes on its own: a reader that wants one part reads one row. The id of the file and the signature of the entry are over
//! the PLAIN bytes, so a reader decodes first and checks the digest of the plain file after.
//!
//! The decoder never writes more than the part says it holds: the size is in the row of the part, the output buffer has that size, and
//! a frame that decodes to more (or to less) is refused with one line, so a part of a few bytes cannot become a gigabyte.

use std::io;

/// The longest part, in plain bytes.
pub const PART_BYTES: usize = 1 << 20;

pub const IDENTITY: &str = "identity";
pub const ZSTD: &str = "zstd";

/// The level of zstd the writer uses. Writes are rare and reads many; a read costs the same at every level (the decoder does not
/// depend on it).
pub const LEVEL: i32 = 9;

/// A part as it is stored.
#[derive(Debug, PartialEq, Eq)]
pub struct Part {
    pub encoding: &'static str,
    /// The bytes of the plain part.
    pub plain: usize,
    /// The bytes that are stored.
    pub bytes: Vec<u8>,
}

fn failed(e: io::Error) -> String {
    format!("zstd: {e}")
}

/// The part as it is stored: zstd when that is shorter, else the plain bytes.
pub fn encode(plain: &[u8], level: i32) -> Result<Part, String> {
    if plain.len() > PART_BYTES {
        return Err(format!("a part of {} bytes (at most {PART_BYTES})", plain.len()));
    }
    let packed = zstd::bulk::Compressor::new(level).map_err(failed)?.compress(plain).map_err(failed)?;
    if packed.len() < plain.len() {
        Ok(Part { encoding: ZSTD, plain: plain.len(), bytes: packed })
    } else {
        Ok(Part { encoding: IDENTITY, plain: plain.len(), bytes: plain.to_vec() })
    }
}

/// The plain bytes of a stored part that says it holds `plain` bytes. An encoding this program does not know, a part that decodes to
/// another size, and a size over [`PART_BYTES`] are refused.
pub fn decode(encoding: &str, stored: &[u8], plain: usize) -> Result<Vec<u8>, String> {
    if plain > PART_BYTES {
        return Err(format!("the part says it holds {plain} bytes (at most {PART_BYTES})"));
    }
    match encoding {
        IDENTITY => {
            if stored.len() != plain {
                return Err(format!("the part says it holds {plain} bytes and has {}", stored.len()));
            }
            Ok(stored.to_vec())
        }
        ZSTD => {
            // the buffer of the output is as big as the part says, so a frame that holds more fails and never allocates more
            let out = zstd::bulk::Decompressor::new().map_err(failed)?.decompress(stored, plain).map_err(|e| {
                format!("the part says it holds {plain} bytes and its zstd frame holds more or is not a frame ({e})")
            })?;
            if out.len() != plain {
                return Err(format!("the part says it holds {plain} bytes and its zstd frame holds {}", out.len()));
            }
            Ok(out)
        }
        other => Err(format!("the part is stored as {other:?}, an encoding this AzCI does not read (identity, zstd)")),
    }
}

/// The size of part `seq` of a file of `size` bytes: [`PART_BYTES`] for all but the last.
pub fn plain_of(size: u64, seq: usize) -> usize {
    let start = (seq as u64).saturating_mul(PART_BYTES as u64);
    size.saturating_sub(start).min(PART_BYTES as u64) as usize
}

#[cfg(test)]
#[path = "cache_encoding_test.rs"]
mod tests;
