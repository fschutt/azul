//! The packed header of a Lepton stream, checked before Lepton reads it.
//!
//! Lepton 0.5.8 believes what this header says: it reserves the length of the JPEG's header, of the
//! restart errors and of the bytes after the image (4 GiB each) before it reads one of them, and it
//! unpacks the header without a limit. Memory that cannot be had ends a program, and no wall inside it
//! ([`super::wall`]) holds that. It also takes for granted that the image is cut into at least one
//! part, that the parts follow each other and that the JPEG's header comes to a scan, and it writes the
//! whole picture once for every scan the header names. A stream our writer made passes: this reads the
//! same fields in the same order, asks that they are there, and counts the scans for the bill
//! ([`super::allowance`]).
//!
//! ```text
//! 0..28   fixed header; 24..28: the length of the packed header
//! packed  zlib: "HDR" u32 length, the JPEG's header, then any of
//!         "P0D" u8 | "HH" u8 parts, 16 bytes each: first row u16, length u32, the byte before it
//!         and how many of its bits count (u8, u8), four last values i16
//!         "FRS" u32 length, bytes | "GRB" u32 length, bytes | "EEE" 7 u32
//! ```
//!
//! Lepton also reads "CRS" (restart markers of each scan). Versions 0.5.8 and 0.5.9, the only ones we ever wrote
//! with, never fill it when they read a JPEG, and a wrong one made its decoder panic with the whole
//! picture in memory: it is refused.

use std::io::{self, Read};

use crate::error::{damaged, Error};

/// The bytes before the packed header.
const FIXED: usize = 28;
/// The bytes of one part's description after "HH" and the count.
const PART: usize = 16;
/// The most parts an image has (`MAX_THREADS_SUPPORTED_BY_LEPTON_FORMAT`).
const MOST_PARTS: usize = 16;
/// What a header may hold beside the JPEG's own bytes: the names, the counts, the parts.
const SPARE: u64 = 64 * 1024;

/// What the header says that costs time ([`super::allowance::lepton_steps`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    /// The scans of the JPEG, and all segments of its header.
    pub scans: u64,
    pub segments: u64,
    /// The bytes that were unpacked.
    pub len: u64,
}

/// Reads the unpacked header and counts what is left of its allowance.
struct Unpacked<R: Read> {
    reader: io::Take<R>,
}

impl<R: Read> Unpacked<R> {
    /// Exactly `N` bytes; `None` at the end (Lepton takes a cut name for the end, too).
    fn array<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
        let mut bytes = [0u8; N];
        match self.reader.read_exact(&mut bytes) {
            Ok(()) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
            Err(_) => Err(refused("does not unpack")),
        }
    }

    fn number(&mut self) -> Result<u32, Error> {
        self.array()?
            .map(u32::from_le_bytes)
            .ok_or_else(|| refused("is cut off"))
    }

    /// Reads over `len` bytes, which have to be there.
    fn skip(&mut self, len: u64) -> Result<(), Error> {
        let skipped = io::copy(&mut (&mut self.reader).take(len), &mut io::sink())
            .map_err(|_| refused("does not unpack"))?;
        if skipped == len {
            Ok(())
        } else {
            Err(refused("names more bytes than it has"))
        }
    }
}

const EOI: u8 = 0xD9;
const SOS: u8 = 0xDA;

/// Goes through the JPEG's own header, `len` bytes, segment by segment as Lepton does: a marker that is
/// no end has a length. Its scans and segments. After the first scan Lepton may take the rest as
/// it is, so from there on something odd only ends the count.
fn jpeg_header<R: Read>(header: &mut Unpacked<R>, len: u64) -> Result<(u64, u64), Error> {
    let (mut left, mut scans, mut segments) = (len, 0u64, 0u64);
    while left >= 4 {
        let [mark, name, high, low] = header.array::<4>()?.ok_or_else(|| refused("is cut off"))?;
        left -= 4;
        let size = u64::from(u16::from_be_bytes([high, low]));
        if mark != 0xFF || name == EOI || size < 2 || size - 2 > left {
            break;
        }
        header.skip(size - 2)?;
        left -= size - 2;
        segments += 1;
        scans += u64::from(name == SOS);
    }
    header.skip(left)?;
    if scans == 0 {
        return Err(refused("has no image in it"));
    }
    Ok((scans, segments))
}

fn refused(why: &str) -> Error {
    damaged(format!("the header of a Lepton record {why}"))
}

/// Whether Lepton may read `lepton`, the data of a record that stands for `jpeg_len` bytes, and what
/// that costs.
pub(crate) fn check(lepton: &[u8], jpeg_len: usize) -> Result<Header, Error> {
    let len = lepton
        .get(FIXED - 4..FIXED)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| refused("is cut off"))?;
    let packed = lepton
        .get(FIXED..)
        .and_then(|rest| rest.get(..usize::try_from(len).ok()?))
        .ok_or_else(|| refused("is cut off"))?;
    // The JPEG's header, the bytes after the image and the restart errors are all parts of the JPEG.
    let most = (jpeg_len as u64).saturating_mul(3).saturating_add(SPARE);
    let mut header = Unpacked {
        reader: flate2::read::ZlibDecoder::new(packed).take(most),
    };
    if header.array()? != Some(*b"HDR") {
        return Err(refused("does not begin as one"));
    }
    let len = header.number()?;
    let (scans, segments) = jpeg_header(&mut header, u64::from(len))?;
    let (mut parts, mut row) = (0usize, 0u16);
    while let Some(name) = header.array::<3>()? {
        match &name {
            b"P0D" => header.skip(1)?,
            b"FRS" | b"GRB" => {
                let len = header.number()?;
                header.skip(u64::from(len))?;
            }
            b"EEE" => header.skip(7 * 4)?,
            [b'H', b'H', count] => {
                for _ in 0..*count {
                    let part = header
                        .array::<PART>()?
                        .ok_or_else(|| refused("is cut off"))?;
                    let first = u16::from_le_bytes([part[0], part[1]]);
                    if first < row {
                        return Err(refused("has the parts of its image out of order"));
                    }
                    row = first;
                    // The bits of the byte between two parts; with more than a byte has, Lepton's
                    // writer panics.
                    if part[7] > 7 {
                        return Err(refused("begins a part of its image outside of a byte"));
                    }
                    parts += 1;
                }
            }
            _ => return Err(refused("has a field nobody knows")),
        }
    }
    if parts == 0 || parts > MOST_PARTS {
        return Err(refused(
            "cuts its image into no part, or into more than there can be",
        ));
    }
    // The allowance is used up, so the end that was read may not be the header's own.
    if header.reader.limit() == 0 {
        return Err(refused("is longer than its image explains"));
    }
    Ok(Header {
        scans,
        segments,
        len: most - header.reader.limit(),
    })
}

#[cfg(test)]
#[path = "lepton_header_test.rs"]
mod tests;
