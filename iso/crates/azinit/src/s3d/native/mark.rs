//! What the node remembers of an object beside its bytes: the text in `ObjectMeta::etag`.
//!
//! ```text
//!  pack-<BLAKE3 of the pack, 64 digits>-<the upload, 32 digits>
//!  head-<number>-<hash of the head, 96 digits>
//! ```
//!
//! The metadata group compares this text when it replaces an object: "only if what is there now has this
//! mark". So two versions of one object never have the same mark. A pack has its upload in it, because the
//! same bytes can be sent twice, and a head has its number, which only rises.
//!
//! The old door writes an MD5 there, 32 digits without a `-`. What it wrote is no mark, and an MD5 is never
//! taken for one.

use std::fmt;

use azlin_content::PackName;
use azlin_wire::ids::{HeadHash, HeadNumber, UploadId};

/// The mark of an object that came through this door.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// The bytes of a pack, or of a part of the repository.
    Pack {
        hash: PackName,
        upload: UploadId,
    },
    Head {
        number: HeadNumber,
        hash: HeadHash,
    },
}

impl Mark {
    /// `None`: this door did not write it.
    #[must_use]
    pub fn parse(text: &str) -> Option<Mark> {
        let mut parts = text.split('-');
        let mark = match (parts.next()?, parts.next()?, parts.next()?) {
            ("pack", hash, upload) => Mark::Pack {
                hash: hash.parse().ok()?,
                upload: UploadId::from_bytes(bytes(upload)?),
            },
            ("head", number, hash) => Mark::Head {
                number: HeadNumber::new(number.parse().ok()?)?,
                hash: HeadHash::from_bytes(bytes(hash)?),
            },
            _ => return None,
        };
        // one mark has one text, so whoever compares the texts compares the marks
        (parts.next().is_none() && mark.to_string() == text).then_some(mark)
    }
}

impl fmt::Display for Mark {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Mark::Pack { hash, upload } => write!(out, "pack-{hash}-{upload}"),
            Mark::Head { number, hash } => write!(out, "head-{number}-{hash}"),
        }
    }
}

fn bytes<const N: usize>(digits: &str) -> Option<[u8; N]> {
    azlin_proto::hex_decode(digits)?.try_into().ok()
}

#[cfg(test)]
#[path = "mark_test.rs"]
mod tests;
