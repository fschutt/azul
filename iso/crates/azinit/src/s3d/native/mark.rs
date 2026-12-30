//! What the node remembers of an object beside its bytes: the text in `ObjectMeta::etag`.
//!
//! ```text
//!  pack-<BLAKE3 of the bytes, 64 digits>       a pack, a part of the repository, a file from a file request
//!  records-<BLAKE3 of the bytes, 64 digits>    a pack with the records of a conversation
//! ```
//!
//! An object never changes. So the hash is all that has to be compared when somebody sends the same name again: the same
//! bytes are there already, and other bytes are refused.
//!
//! The old door writes an MD5 there, 32 digits without a `-`. What it wrote is no mark, and an MD5 is never
//! taken for one.

use std::fmt;

use azlin_content::PackName;
use azlin_wire::verbs::ObjectClass;

/// Which of the two an object with the name of a pack is. The client said it when he sent the bytes; the node cannot see
/// it in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    Files,
    /// The records of a conversation. They lie here and not in the metadata any more.
    Records,
}

impl Holds {
    #[must_use]
    pub const fn of(class: ObjectClass) -> Holds {
        match class {
            ObjectClass::Pack | ObjectClass::Repository | ObjectClass::Drop => Holds::Files,
            ObjectClass::Records => Holds::Records,
        }
    }
}

/// The mark of an object that came through this door.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub holds: Holds,
    pub hash: PackName,
}

impl Mark {
    /// `None`: this door did not write it.
    #[must_use]
    pub fn parse(text: &str) -> Option<Mark> {
        let (holds, hash) = match text.split_once('-')? {
            ("pack", hash) => (Holds::Files, hash),
            ("records", hash) => (Holds::Records, hash),
            _ => return None,
        };
        let hash = hash.parse().ok()?;
        let mark = Mark { holds, hash };
        // one mark has one text, so whoever compares the texts compares the marks
        (mark.to_string() == text).then_some(mark)
    }
}

impl fmt::Display for Mark {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let holds = match self.holds {
            Holds::Files => "pack",
            Holds::Records => "records",
        };
        write!(out, "{holds}-{}", self.hash)
    }
}

#[cfg(test)]
#[path = "mark_test.rs"]
mod tests;
