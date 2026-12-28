//! The network between the servers of one owner: azproxy, azci and the storage server use this one.
//!
//! What decides something knows no socket and no clock:
//! - [`list`]: which servers are in it, signed by the owner. Text in, a decision out.
//! - [`proof`]: how a server proves on a connection which one it is. Bytes in, bytes out.
//! - [`standing`]: whether another server is up, from its answers and failures.
//! - [`tell`]: the changes of each server by number, so that nobody misses one.
//! - [`files`]: large files in pieces, each with its digest, from every server that has some.
//! - [`answer`]: what came of a command that several servers got, one row for each.
//! - [`heard`]: which servers confirmed a change, and the one way to say that all of them did.
//! - [`fault`]: why a link is none, or ended.
//!
//! What is made of it:
//! - [`kept`]: the list as a file, changed by one program at a time.
//! - [`me`]: this server with its keys, and whom it lets in.
//! - [`link`]: a connection between two servers over TCP, for programs that work with threads; `open` is the same for tokio (feature `tokio`).
//! - [`peer`]: another server with its links; a question to it and its answer.
//! - [`door`]: how many strangers may stand before a server, and what it does before it opens.
//! - [`net`]: all servers of a network as its list names them now, and the questions that the crate answers itself.
//!
//! **What a member can do.** A server of the list is trusted with what the program gives to members, and with nothing else here: it cannot
//! change the list, bring back an older one, speak for another server, or pass the proof of another server on. It can hold a newer
//! list back; every other server that has it gives it too.
//!
//! The crate knows servers, not what they talk about: which server runs an app, a job or a vote is the business of the program.

#![forbid(unsafe_code)]

use std::fmt;

use azul_crypto::{
    hash::{hash_parts, HashRole},
    registry::SUITE_STRONG_1024,
    sig::VerifyKeys,
    SuiteId,
};

pub mod answer;
pub mod door;
pub mod fault;
pub mod files;
pub mod heard;
pub mod kept;
pub mod link;
pub mod list;
pub mod me;
pub mod net;
#[cfg(feature = "tokio")]
pub mod open;
pub mod peer;
pub mod proof;
pub mod record;
pub mod standing;
pub mod tell;

pub use me::{Me, Member, Members};

/// The suite of every signature here: a classical and a post-quantum one, and both must verify.
pub const SUITE: SuiteId = SUITE_STRONG_1024;

/// The digest of something, whole and not cut: SHA-384.
pub type Digest = [u8; 48];

/// The digest of `data` for one use; no two uses have the same `label`.
pub(crate) fn digest(label: &str, data: &[u8]) -> Digest {
    let whole = hash_parts(HashRole::Content.alg(), &[label.as_bytes(), &[0], data]);
    std::array::from_fn(|at| whole.bytes.get(at).copied().unwrap_or(0))
}

/// Which server: the digest of its public signing keys. Whoever has the id can check the keys, so the list needs no more than this.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(Digest);

impl Id {
    #[must_use]
    pub fn of(keys: &VerifyKeys) -> Id {
        Id(digest("azlin-mesh-id-1", &keys.to_bytes()))
    }

    #[must_use]
    pub const fn bytes(&self) -> &Digest {
        &self.0
    }

    /// Reads 96 hexadecimal digits in lower case, the one way an id is written.
    #[must_use]
    pub fn parse(text: &str) -> Option<Id> {
        Digest::try_from(unhex(text)?).ok().map(Id)
    }
}

impl fmt::Display for Id {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&hex(&self.0))
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "Id({self})")
    }
}

/// Whether `name` can name a network or a server: 1 to 64 letters, digits, `.`, `_` and `-`, the first one a letter or a digit.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    name.len() <= 64 && name.bytes().next().is_some_and(|first| first.is_ascii_alphanumeric()) && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    if text.len() % 2 != 0 {
        return None;
    }
    text.as_bytes().chunks(2).map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?)).collect()
}

#[cfg(test)]
#[path = "help_test.rs"]
mod help;
#[cfg(test)]
#[path = "sim_test.rs"]
mod sim_tests;
