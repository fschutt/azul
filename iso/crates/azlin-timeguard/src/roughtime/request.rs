//! A question to a time server (RFC 10049, section 5.1).

use azul_crypto::compat::{ed25519_public_check, Ed25519Public};

use super::message::{pack, Tag};
use super::packet::frame;
use super::{hash, Hash32, VERSION};

/// The length of a question without its frame. Shorter ones need not be answered (section 5.1).
pub const REQUEST: usize = 1024;

/// The value of `TYPE` in a question.
const QUESTION: u32 = 0;

/// The table of a message with five values, and the values `VER`, `SRV`, `NONC` and `TYPE`.
const FILLED: usize = 5 * 8 + 4 + 32 + 32 + 4;

/// The random number of a question. The caller draws the first one of a round; [`super::measure`] makes the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nonce(pub(super) Hash32);

impl Nonce {
    /// A number that was just drawn from the random source of the server.
    #[must_use]
    pub const fn drawn(random: [u8; 32]) -> Nonce {
        Nonce(random)
    }

    /// The number after an answer (section 8.2): the hash of the whole answer with its frame and of 32 new random bytes. So a question
    /// proves that it was asked after that answer.
    #[must_use]
    pub fn after(answer: &[u8], random: &[u8; 32]) -> Nonce {
        Nonce(hash(&[answer, random]))
    }
}

/// The long-term key of a time server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ServerKey([u8; 32]);

/// Why a key was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyFault {
    /// The bytes are not a public key.
    #[error("these bytes are not a public key")]
    NotAKey,
    /// The key fits signatures that anybody can make.
    #[error("anybody can sign for this key")]
    Weak,
}

impl ServerKey {
    /// The key with these bytes, from the server list.
    pub fn new(bytes: [u8; 32]) -> Result<ServerKey, KeyFault> {
        match ed25519_public_check(&bytes) {
            Ed25519Public::Usable => Ok(ServerKey(bytes)),
            Ed25519Public::SmallOrder => Err(KeyFault::Weak),
            Ed25519Public::NotAPoint => Err(KeyFault::NotAKey),
        }
    }

    /// The bytes of the key.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The value of `SRV`: which of its keys a server should answer with (section 5.1.4).
    fn name(&self) -> Hash32 {
        hash(&[&[0xff], &self.0])
    }
}

/// A question that was made for one server. An answer is checked against it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    packet: Vec<u8>,
    nonce: Nonce,
    server: ServerKey,
}

impl Request {
    /// The question with this random number to this server.
    #[must_use]
    pub fn new(nonce: Nonce, server: ServerKey) -> Request {
        let message = pack(&[
            (Tag::VER, &VERSION.to_le_bytes()),
            (Tag::SRV, &server.name()),
            (Tag::NONC, &nonce.0),
            (Tag::TYPE, &QUESTION.to_le_bytes()),
            (Tag::ZZZZ, &[0u8; REQUEST - FILLED]),
        ]);
        Request {
            packet: frame(&message),
            nonce,
            server,
        }
    }

    /// What is sent, in one UDP packet.
    #[must_use]
    pub fn packet(&self) -> &[u8] {
        &self.packet
    }

    /// The random number in it.
    #[must_use]
    pub const fn nonce(&self) -> Nonce {
        self.nonce
    }

    /// Whom it is for.
    #[must_use]
    pub const fn server(&self) -> ServerKey {
        self.server
    }
}

#[cfg(test)]
#[path = "request_test.rs"]
mod request_test;
