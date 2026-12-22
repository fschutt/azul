//! The pictures the window shows: the people's faces and the pictures that came inside a message. Each is decoded once, when its row is
//! built, and kept small. A picture whose header names more points than [`MAX_POINTS`] is never decoded: a file of a few kilobytes can
//! claim gigabytes.

use std::collections::{HashMap, VecDeque};

use azul::{image::{ImageRef, RawImage}, vec::U8VecRef};
use azul_pim::data_uri::decode_base64;
use azul_room_core::entry::Attachment;

/// The most points a picture may have to be decoded.
const MAX_POINTS: u64 = 24_000_000;
/// The most points somebody's face may have to be decoded: the ones this program makes have [`FACE_PX`] each way.
const MAX_FACE_POINTS: u64 = 512 * 512;
/// The box a picture of a message is shown in, px.
pub(crate) const BOX: (u32, u32) = (400, 236);
/// The points a face is kept with, each way.
pub(crate) const FACE_PX: u32 = 96;
/// The most pictures of messages that are kept decoded.
const MAX_KEPT: usize = 120;

/// The size a picture's own header names: PNG, JPEG, GIF and WebP.
pub(crate) fn size_of(bytes: &[u8]) -> Option<(u32, u32)> {
    let be16 = |at: usize| Some(u32::from(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])));
    let le16 = |at: usize| Some(u32::from(u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])));
    let size = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") {
        ((be16(16)? << 16) | be16(18)?, (be16(20)? << 16) | be16(22)?)
    } else if bytes.starts_with(b"GIF8") {
        (le16(6)?, le16(8)?)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        match bytes.get(12..16)? {
            b"VP8 " => (le16(26)? & 0x3fff, le16(28)? & 0x3fff),
            b"VP8L" => {
                let bits = le16(21)? | (le16(23)? << 16);
                ((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1)
            }
            b"VP8X" => (le16(24)? + (u32::from(*bytes.get(26)?) << 16) + 1, le16(27)? + (u32::from(*bytes.get(29)?) << 16) + 1),
            _ => return None,
        }
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        let mut at = 2;
        loop {
            while *bytes.get(at)? == 0xff && *bytes.get(at + 1)? == 0xff {
                at += 1;
            }
            if *bytes.get(at)? != 0xff {
                return None;
            }
            let marker = *bytes.get(at + 1)?;
            // a frame header: every C0 to CF but the tables (C4), the extension (C8) and the arithmetic conditions (CC)
            if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                break (be16(at + 7)?, be16(at + 5)?);
            }
            at += 2 + be16(at + 2)? as usize;
        }
    } else {
        return None;
    };
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// `size` made to fit the box: never bigger than it is, never thinner than a finger.
pub(crate) fn shown_size(size: (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let scale = (f64::from(room.0) / f64::from(size.0.max(1))).min(f64::from(room.1) / f64::from(size.1.max(1))).min(1.0);
    let side = |v: u32| (f64::from(v) * scale).round().max(24.0) as u32;
    (side(size.0), side(size.1))
}

/// Whether a picture's header names a size of at most `most` points.
fn is_within(bytes: &[u8], most: u64) -> bool {
    size_of(bytes).is_some_and(|(w, h)| u64::from(w) * u64::from(h) <= most)
}

/// Decodes `bytes` into a picture that fits `room` (twice, for a sharp screen). None: it is none, or it has more than `most` points.
fn decode(bytes: &[u8], room: (u32, u32), most: u64) -> Option<ImageRef> {
    if !is_within(bytes, most) {
        return None;
    }
    let (w, h) = size_of(bytes)?;
    let raw = RawImage::decode_image_bytes_any(U8VecRef::from(bytes)).into_result().ok()?;
    let raw = if w > room.0 * 2 || h > room.1 * 2 { raw.thumbnail(room.0 * 2, room.1 * 2).into_option().unwrap_or(raw) } else { raw };
    ImageRef::raw_image(raw).into_option()
}

/// A picture of a message as its row shows it.
#[derive(Clone)]
pub(crate) struct Shown {
    pub image: ImageRef,
    pub size: (u32, u32),
}

/// The decoded pictures.
#[derive(Default)]
pub(crate) struct Pictures {
    /// By the person's device: the length and the end of the data it was made of, and the face (none: it does not decode).
    faces: HashMap<String, (usize, String, Option<ImageRef>)>,
    /// By message and place among its files.
    shown: HashMap<(String, usize), Option<Shown>>,
    order: VecDeque<(String, usize)>,
}

impl Pictures {
    /// The face of `device` is `data` (base64) from now on.
    pub(crate) fn keep_face(&mut self, device: &str, data: &str) {
        let end = data.get(data.len().saturating_sub(48)..).unwrap_or_default();
        if self.faces.get(device).is_some_and(|(len, was, _)| *len == data.len() && was == end) {
            return;
        }
        let image = decode_base64(data).and_then(|bytes| decode(&bytes, (FACE_PX, FACE_PX), MAX_FACE_POINTS));
        self.faces.insert(device.to_string(), (data.len(), end.to_string(), image));
    }

    pub(crate) fn forget_face(&mut self, device: &str) {
        self.faces.remove(device);
    }

    pub(crate) fn face(&self, device: &str) -> Option<&ImageRef> {
        self.faces.get(device).and_then(|(_, _, image)| image.as_ref())
    }

    /// Decodes the pictures among `files` of message `id` that are not here yet.
    pub(crate) fn keep_files(&mut self, id: &str, files: &[Attachment]) {
        for (i, file) in files.iter().enumerate() {
            let key = (id.to_string(), i);
            if !is_picture(&file.name) || file.data.is_empty() || self.shown.contains_key(&key) {
                continue;
            }
            let shown = decode_base64(&file.data).and_then(|bytes| {
                let size = shown_size(size_of(&bytes)?, BOX);
                Some(Shown { image: decode(&bytes, BOX, MAX_POINTS)?, size })
            });
            self.shown.insert(key.clone(), shown);
            self.order.push_back(key);
            if self.order.len() > MAX_KEPT {
                if let Some(old) = self.order.pop_front() {
                    self.shown.remove(&old);
                }
            }
        }
    }

    pub(crate) fn file(&self, id: &str, i: usize) -> Option<&Shown> {
        self.shown.get(&(id.to_string(), i)).and_then(Option::as_ref)
    }
}

/// Whether a file is a picture the window shows, by its name.
pub(crate) fn is_picture(name: &str) -> bool {
    let end = name.rsplit_once('.').map_or("", |(_, end)| end).to_ascii_lowercase();
    matches!(end.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp")
}

/// `bytes` of any picture as a person's face: cut to a square, small, and a JPEG. None: it is no picture, or a bigger one than is read.
pub(crate) fn make_face(bytes: &[u8]) -> Option<Vec<u8>> {
    if !is_within(bytes, MAX_POINTS) {
        return None;
    }
    let raw = RawImage::decode_image_bytes_any(U8VecRef::from(bytes)).into_result().ok()?;
    let small = raw.resized(FACE_PX, FACE_PX).into_option()?;
    let jpeg = small.encode_jpeg(85).into_result().ok()?;
    Some(jpeg.as_ref().to_vec())
}

#[cfg(test)]
#[path = "pictures_test.rs"]
mod pictures_test;
