//! The network between the servers of one owner: azproxy, azci and the storage server use this one.
//!
//! - [`list`]: which servers are in it, signed by the owner. Text in, a decision out: no file, no socket, no clock.
//! - [`kept`]: that list as a file, changed by one program at a time.
//! - [`proof`]: how a server proves on a connection which one it is. Bytes in, bytes out.
//! - [`link`]: a connection between two servers over TCP, for programs that work with threads.
//!
//! **What a member can do.** A server of the list is trusted with what the program gives to members, and with nothing else here: it cannot
//! change the list, bring back an older one, speak for another server, or pass the proof of another server on. It can hold a newer
//! list back; every other server that has it gives it too.
//!
//! The crate knows servers, not what they talk about: which server runs an app, a job or a vote is the business of the program.

#![forbid(unsafe_code)]

use std::fmt;

use azul_crypto::{
    hash::{hash_role, HashRole},
    registry::SUITE_STRONG_1024,
    sig::VerifyKeys,
    SuiteId,
};

pub mod kept;
pub mod link;
pub mod list;
pub mod proof;

/// The suite of every signature here: a classical and a post-quantum one, and both must verify.
pub const SUITE: SuiteId = SUITE_STRONG_1024;

/// Which server: the hash of its public signing keys. Whoever has the id can check the keys, so the list needs no more than this.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id([u8; 32]);

impl Id {
    #[must_use]
    pub fn of(keys: &VerifyKeys) -> Id {
        let mut data = b"azlin-mesh-id-1\0".to_vec();
        data.extend_from_slice(&keys.to_bytes());
        let digest = hash_role(HashRole::Id, &data);
        let mut id = [0u8; 32];
        for (to, from) in id.iter_mut().zip(&digest.bytes) {
            *to = *from;
        }
        Id(id)
    }

    #[must_use]
    pub const fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Reads 64 hexadecimal digits in lower case, the one way an id is written.
    #[must_use]
    pub fn parse(text: &str) -> Option<Id> {
        <[u8; 32]>::try_from(unhex(text)?).ok().map(Id)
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
