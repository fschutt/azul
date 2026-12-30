//! Reads the QR codes in a grey picture.
//!
//! The method is that of rqrr 0.11.0 (Moritz Wanzenböck, MIT or Apache-2.0), a translation of quirc (Daniel Beer, ISC);
//! `version_db.rs` is its file as it was. The rest is written anew after it, because a camera sees pictures that somebody
//! prepared: rqrr has no bound on its work (a few hundred corner marks keep it busy for minutes) and ends the program at
//! three points on one line. Here:
//!
//! - all work is paid for from one purse ([`Picture`]), so a picture takes a time that depends on its size alone;
//! - at most [`STONES_MAX`] corner marks and [`CODES_MAX`] codes of a picture are looked at;
//! - what cannot be is `None`, never a panic. The crate has no unsafe code and no dependency.
//!
//! [`read`] takes a grey picture. An app with a camera on a page takes [`frame`]: it makes such a picture out of a frame of the camera, and
//! reads it on a thread of its own.

#![forbid(unsafe_code)]

mod decode;
mod field;
pub mod frame;
mod geometry;
mod grid;
mod picture;
mod stones;
mod version_db;
#[cfg(feature = "azul")]
mod video;

use picture::Picture;

/// The longest side of a picture, px.
pub const SIDE_MAX: usize = 4096;
/// The smallest code has 21 modules, and a module needs a pixel.
pub const SIDE_MIN: usize = 21;
/// The most corner marks of one picture that are tried, as in quirc.
pub const STONES_MAX: usize = 32;
/// The most codes of one picture that are read, as in quirc.
pub const CODES_MAX: usize = 8;

/// The texts of the QR codes in a picture of `width` x `height`, one byte a pixel (0 is black), rows without a gap. Codes
/// that cannot be read, or whose content is no text, are left out. Nothing for a picture whose size is no size.
#[must_use]
pub fn read(width: usize, height: usize, luma: &[u8]) -> Vec<String> {
    let sides = SIDE_MIN..=SIDE_MAX;
    if !sides.contains(&width) || !sides.contains(&height) {
        return Vec::new();
    }
    let Some(luma) = luma.get(..width * height) else {
        return Vec::new();
    };
    let mut picture = Picture::new(width, height, luma);
    let stones = stones::find(&mut picture);
    let mut texts = Vec::new();
    for group in grid::groups(&mut picture, &stones) {
        let Some(place) = grid::Place::of(&mut picture, group) else {
            continue;
        };
        let bits = grid::Bits::read(&picture, &place);
        if let Some(text) = decode::text(&bits) {
            if !text.is_empty() && !texts.contains(&text) {
                texts.push(text);
            }
        }
    }
    texts
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
