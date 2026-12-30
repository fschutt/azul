//! Signed time over the network: the client side of Roughtime, version 1 (RFC 10049).
//!
//! A server signs "it was this time when I saw your question". The question holds a random number, so an old answer does not fit a new
//! question. Somebody on the way can throw answers away but cannot change them.
//!
//! What the RFC fixes, and where it says so:
//!
//! | What | Value | Section |
//! |---|---|---|
//! | version number | 1 | 5, 12.2 |
//! | packet | `ROUGHTIM`, the length, the message; all numbers with the least significant byte first | 5 |
//! | message | the number of values, their places, their tags in ascending order, the values | 4.2 |
//! | question | at least 1024 bytes; an answer is never longer than its question | 5.1, 9.7 |
//! | random number | 32 bytes | 5.1.2 |
//! | hash | the first 32 bytes of SHA-512 | 5.3 |
//! | signature | Ed25519, over a text that names its purpose and the signed value | 5.2.1, 5.2.6 |
//! | port | 5319 | 12.1 |
//!
//! The RFC allows Ed25519 only (section 9.5). It is a signature of other people about the time: we neither sign nor
//! read data of our own with it, and more than half of the operators would have to be broken at once to move the time.
//!
//! - [`message`]: the form of a message; [`packet`]: the frame around it.
//! - [`request`]: a question. [`response`]: an answer, checked against its question and the key of the server.
//! - [`measure`]: a whole round, in the order that section 8.2 asks for: each question holds the answer before it, so the order of the
//!   answers can be proven later.
//! - [`servers`]: the list of servers, and who runs them.
//!
//! The example in appendix B of the RFC is signed in the way of an earlier draft and does not verify under the text of the RFC. The
//! corrected example (erratum 9238) does. The tests read both.
//!
//! This module sends no packet: the server hands the bytes to its own UDP code.

pub mod fuzz_body;
pub mod measure;
pub mod message;
pub mod packet;
pub mod request;
pub mod response;
pub mod servers;

pub use measure::{Answered, Contradiction, Measurement, Next};
pub use request::{Nonce, Request, ServerKey};
pub use response::{verify, ResponseFault, Verified};
pub use servers::{ListFault, ServerEntry, ServerList};

/// The version that is asked for and accepted.
pub const VERSION: u32 = 1;

/// SHA-512, of which the first 32 bytes are used.
pub(crate) type Hash32 = [u8; 32];

/// The hash of the RFC over several parts, one after the other.
pub(crate) fn hash(parts: &[&[u8]]) -> Hash32 {
    let mut all = Vec::with_capacity(parts.iter().map(|part| part.len()).sum());
    parts.iter().for_each(|part| all.extend_from_slice(part));
    let long = azul_crypto::hash::sha512(&all);
    let mut short = [0u8; 32];
    short.iter_mut().zip(long).for_each(|(to, from)| *to = from);
    short
}

#[cfg(test)]
mod testing;
#[cfg(test)]
mod vectors_test;
