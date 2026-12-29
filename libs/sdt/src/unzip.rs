//! A reader for the zip files that others make: the packages of WordPress and of its plugins and languages, which `azproxy template init
//! --download` puts into the folder of a site. The reader of a `.sdt` file ([`crate::zip`]) takes the shape of its own packager only.
//!
//! The files are handed out one after the other and are never all in memory. The central directory says what is there; a name that leaves the
//! folder, a link, an encrypted file, another method than stored and deflate, a checksum that is wrong and a file over the caps are errors.

use std::io::Read;

use flate2::{bufread::DeflateDecoder, Crc};

use crate::{
    error::{Result, SdtError},
    path::check_path,
};

/// What a zip file may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub files: usize,
    pub file_bytes: u64,
    /// All files together.
    pub bytes: u64,
}

/// Enough for WordPress and for each of its plugins and languages.
pub const CAPS: Caps = Caps { files: 20_000, file_bytes: 64 << 20, bytes: 512 << 20 };

const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;
const END: u32 = 0x0605_4b50;
const END_LEN: usize = 22;
/// The longest comment of a zip file.
const COMMENT: usize = 65_535;
const PATH_BYTES: usize = 1024;

fn bad(why: impl Into<String>) -> SdtError {
    SdtError::unzip(why)
}

fn u16_at(bytes: &[u8], at: usize) -> Result<usize> {
    bytes.get(at..at + 2).map(|two| usize::from(u16::from_le_bytes([two[0], two[1]]))).ok_or_else(|| bad("the zip file ends early"))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    bytes.get(at..at + 4).map(|four| u32::from_le_bytes([four[0], four[1], four[2], four[3]])).ok_or_else(|| bad("the zip file ends early"))
}

fn size_at(bytes: &[u8], at: usize) -> Result<usize> {
    usize::try_from(u32_at(bytes, at)?).map_err(|_| bad("a size of the zip file is too large"))
}

/// Hands each file of the zip file `bytes` to `take`: its path without a slash at the front, and what is in it. Folders are left out. Returns
/// how many files there were.
///
/// # Errors
///
/// `unzip` for a file that is damaged, over the caps or not taken, and what `take` answers.
pub fn each(bytes: &[u8], caps: Caps, take: &mut dyn FnMut(&str, Vec<u8>) -> Result<()>) -> Result<usize> {
    let from = bytes.len().saturating_sub(END_LEN + COMMENT);
    let end = (from..=bytes.len().saturating_sub(END_LEN)).rev().find(|at| u32_at(bytes, *at) == Ok(END)).ok_or_else(|| bad("this is no zip file"))?;
    let entries = u16_at(bytes, end + 10)?;
    if entries > caps.files || entries == usize::from(u16::MAX) {
        return Err(bad(format!("the zip file holds more than {} files", caps.files)));
    }
    let mut at = size_at(bytes, end + 16)?;
    let (mut files, mut total) = (0usize, 0u64);
    for _ in 0..entries {
        if u32_at(bytes, at)? != CENTRAL {
            return Err(bad("the list of the zip file is damaged"));
        }
        let (made_by, flags, method) = (u16_at(bytes, at + 4)?, u16_at(bytes, at + 8)?, u16_at(bytes, at + 10)?);
        let (crc, packed, size) = (u32_at(bytes, at + 16)?, size_at(bytes, at + 20)?, size_at(bytes, at + 24)?);
        let (name_len, extra, comment) = (u16_at(bytes, at + 28)?, u16_at(bytes, at + 30)?, u16_at(bytes, at + 32)?);
        let (attributes, local) = (u32_at(bytes, at + 38)?, size_at(bytes, at + 42)?);
        let name = bytes.get(at + 46..at + 46 + name_len).and_then(|name| std::str::from_utf8(name).ok()).ok_or_else(|| bad("a name in the zip file is not UTF-8"))?;
        at += 46 + name_len + extra + comment;
        if name.ends_with('/') {
            continue;
        }
        check_path(&format!("/{name}"), PATH_BYTES)?;
        if flags & 1 != 0 {
            return Err(bad(format!("{name} is encrypted")));
        }
        // A link that a Unix wrote: its mode is in the upper half.
        if made_by >> 8 == 3 && (attributes >> 28) == 0xA {
            return Err(bad(format!("{name} is a link")));
        }
        let size = size as u64;
        total += size;
        if size > caps.file_bytes || total > caps.bytes {
            return Err(bad(format!("{name} is over the cap of what is unpacked")));
        }
        if u32_at(bytes, local)? != LOCAL {
            return Err(bad(format!("{name} is not where the list says")));
        }
        let start = local + 30 + u16_at(bytes, local + 26)? + u16_at(bytes, local + 28)?;
        let data = start.checked_add(packed).and_then(|stop| bytes.get(start..stop)).ok_or_else(|| bad(format!("{name} ends early")))?;
        let mut out = Vec::new();
        match method {
            0 => out.extend_from_slice(data),
            8 => {
                // One byte more than the list says is enough to see that the list lies.
                DeflateDecoder::new(data).take(size + 1).read_to_end(&mut out).map_err(|error| bad(format!("{name}: {error}")))?;
            }
            other => return Err(bad(format!("{name} is packed with the method {other}, which is not read"))),
        }
        let mut sum = Crc::new();
        sum.update(&out);
        if out.len() as u64 != size || sum.sum() != crc {
            return Err(bad(format!("{name} is damaged")));
        }
        take(name, out)?;
        files += 1;
    }
    Ok(files)
}

#[cfg(test)]
#[path = "unzip_test.rs"]
pub(crate) mod tests;
