//! The name of an entry of the log: its hash.

use std::fmt;

use azul_crypto::hash::sha384_parts;

use crate::text::{hex, unhex};

/// What the hash starts with, so that it is the hash of an entry and of no other thing.
const DOMAIN: &[u8] = b"azlin-meta-entry-1\0";

/// SHA-384 over the bytes of one entry as they stand in the log. The number of an entry says where it stands, its hash says which one it
/// is: after a restore another entry can stand at number 50.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntryHash([u8; EntryHash::LEN]);

impl EntryHash {
    /// The bytes of the hash.
    pub const LEN: usize = 48;

    /// The hash of the entry with these bytes.
    ///
    /// Caller: the apply of a server, with the bytes that the log holds.
    #[must_use]
    pub fn of(entry: &[u8]) -> EntryHash {
        EntryHash(sha384_parts(&[DOMAIN, entry]))
    }

    /// Reads 96 hexadecimal digits in lower case, the one way it is written. Other text gives `None`.
    ///
    /// Caller: the server that reads back which entries it passed over, and `azctl`, which takes the
    /// hash out of the status of a server.
    #[must_use]
    pub fn parse(text: &str) -> Option<EntryHash> {
        unhex(text)
            .and_then(|bytes| <[u8; EntryHash::LEN]>::try_from(bytes).ok())
            .map(EntryHash)
    }

    /// The first eight digits: enough for a person to compare two lines.
    #[must_use]
    pub fn short(&self) -> String {
        hex(self.0.iter().take(4))
    }
}

/// 96 hexadecimal digits in lower case.
impl fmt::Display for EntryHash {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&hex(&self.0))
    }
}

impl fmt::Debug for EntryHash {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "EntryHash({}..)", self.short())
    }
}
