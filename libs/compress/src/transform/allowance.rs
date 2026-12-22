//! What the decoders of one file may cost, in steps of a few nanoseconds.
//!
//! The numbers in a record are its writer's word: how far the rebuild of a deflate stream looks back,
//! how often Lepton writes a picture (once for every scan its header names). A few kilobytes could
//! ask for days, and the reader works on two such files at a time, so two of them stopped a drive.
//! Every record pays for what it makes a decoder do. The allowance grows with the bytes the records
//! stand for, up to a limit for the whole file. The writer's own check has the same allowance, so what
//! it accepts a reader never refuses.
//!
//! Measured (22 December 2026): the heaviest deflate streams of real files took 265 steps for a byte of
//! plain text; a step on a hash chain takes 3 to 10 ns; Lepton writes a scan of 26 million pixels in
//! 24 ms, which are 6.5 million steps here.

use super::scan::JpegSpan;
use crate::error::Error;

/// What every file may cost.
const PER_FILE: u64 = 1 << 32;
/// What a byte of plain text adds.
const PER_BYTE: u64 = 256;
/// What a byte of a rebuilt JPEG adds. The fixed part pays for the rest of a poor picture: 64 MiB full of
/// progressive ones of 12 million pixels in 300 KB fit.
const PER_JPEG_BYTE: u64 = 64;
/// The most that all bytes of one file add (128 MiB of plain text): records inside records can stand
/// for more bytes than anything holds.
const MOST_ADDED: u64 = 1 << 35;

/// The tables of a rebuild are made anew for every stream, and those of Lepton for every picture.
const DEFLATE_RECORD: u64 = 20_000;
const LEPTON_RECORD: u64 = 50_000;
/// A segment of a JPEG's header: its Huffman trees are built again.
const JPEG_SEGMENT: u64 = 2048;
/// The pixels Lepton works on in a step.
const PIXELS_PER_STEP: u64 = 4;

/// The steps a file has left.
#[derive(Debug)]
pub(crate) struct Allowance {
    left: u64,
    added: u64,
}

impl Allowance {
    pub(crate) fn of_a_file() -> Allowance {
        Allowance {
            left: PER_FILE,
            added: 0,
        }
    }

    /// A deflate stream of `plain` bytes is about to be rebuilt; the rest pays for its search.
    pub(crate) fn deflate(&mut self, plain: u64) -> Result<(), Error> {
        self.add(plain, PER_BYTE);
        self.pay(DEFLATE_RECORD.saturating_add(plain))
    }

    /// A picture of `jpeg_len` bytes is about to be decoded, which costs `steps`
    /// ([`lepton_steps`]).
    pub(crate) fn lepton(&mut self, jpeg_len: u64, steps: u64) -> Result<(), Error> {
        self.add(jpeg_len, PER_JPEG_BYTE);
        self.pay(steps)
    }

    /// The steps that are left, for a decoder that counts by itself.
    pub(crate) fn left(&mut self) -> &mut u64 {
        &mut self.left
    }

    fn add(&mut self, bytes: u64, steps: u64) {
        let more = bytes.saturating_mul(steps).min(MOST_ADDED - self.added);
        self.added += more;
        self.left = self.left.saturating_add(more);
    }

    fn pay(&mut self, steps: u64) -> Result<(), Error> {
        match self.left.checked_sub(steps) {
            Some(left) => {
                self.left = left;
                Ok(())
            }
            None => {
                self.left = 0;
                Err(too_much_work())
            }
        }
    }
}

/// The steps Lepton takes for a picture of `pixels` whose header has `header_len` bytes, `segments`
/// segments and `scans` scans. The coefficients are read once and every scan is written from them.
pub(crate) fn lepton_steps(pixels: u64, scans: u64, segments: u64, header_len: u64) -> u64 {
    pixels
        .saturating_mul(scans.saturating_add(2))
        .div_ceil(PIXELS_PER_STEP)
        .saturating_add(segments.saturating_mul(JPEG_SEGMENT))
        .saturating_add(header_len)
        .saturating_add(LEPTON_RECORD)
}

/// Whether a reader would take the picture at `span` of a file; the writer asks before it gives a
/// stranger's picture to Lepton's encoder, which works through the same scans.
pub(crate) fn takes_picture(span: &JpegSpan) -> bool {
    let steps = lepton_steps(
        span.pixels(),
        u64::from(span.scans),
        u64::from(span.scans),
        0,
    );
    Allowance::of_a_file()
        .lepton(span.len() as u64, steps)
        .is_ok()
}

/// Not "damaged": a newer version may take more.
pub(crate) fn too_much_work() -> Error {
    Error::Unsupported(String::from(
        "a stored transform that takes more work than this version gives a file",
    ))
}

#[cfg(test)]
#[path = "allowance_test.rs"]
mod tests;
