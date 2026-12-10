//! A contact's photo as the window shows it: the picture of a `data:` URI (vCard 4.0's PHOTO,
//! or 3.0's inline base64 the reader turned into one), decoded once and kept by its key; a
//! link or a picture azul cannot decode shows the initials.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

/// The bytes of a photo azul can decode: a `data:image/...` URI (not SVG, which azul's image
/// decoder does not read); `None` for a link, another type, or broken base64.
#[must_use]
pub fn image_bytes(photo: &str) -> Option<Vec<u8>> {
    let (mime, bytes) = azul_pim::data_uri::parse_data_uri(photo)?;
    (mime.starts_with("image/") && mime != "image/svg+xml" && !bytes.is_empty()).then_some(bytes)
}

/// The key a decoded photo is kept by (the same photo text, the same key).
#[must_use]
pub fn key(photo: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    photo.hash(&mut hasher);
    hasher.finish()
}

/// The decoded photos the window keeps at most (a list scrolled through many cards does not
/// keep every picture).
pub const KEPT: usize = 64;

#[cfg(test)]
#[path = "photo_test.rs"]
mod photo_test;
