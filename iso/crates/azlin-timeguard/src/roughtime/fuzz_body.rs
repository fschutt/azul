//! What the fuzzer runs on each input: every reader of this module, on bytes that somebody else chose. None of them may panic, and no
//! input may pass as an answer.

use super::message::Message;
use super::packet::unframe;
use super::request::{Nonce, Request, ServerKey};
use super::response::verify;

/// The key of RFC 8032, section 7.1, test 1.
const SOME_KEY: [u8; 32] = [
    0xd7, 0x5a, 0x98, 0x01, 0x82, 0xb1, 0x0a, 0xb7, 0xd5, 0x4b, 0xfe, 0xd3, 0xc9, 0x64, 0x07, 0x3a,
    0x0e, 0xe1, 0x72, 0xf3, 0xda, 0xa6, 0x23, 0x25, 0xaf, 0x02, 0x1a, 0x68, 0xf7, 0x07, 0x51, 0x1a,
];

/// Whether an input behaved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fuzzed {
    /// It was refused.
    Refused,
    /// It passed as a signed answer. The fuzz target stops here: somebody forged a signature, or the check has a hole.
    Forged,
}

/// Reads `data` as a message, as a packet and as an answer.
#[must_use]
pub fn fuzz_one(data: &[u8]) -> Fuzzed {
    // drop: any answer is right here, and only a panic would be a fault
    let _: Result<Message<'_>, _> = Message::parse(data);
    if let Ok(message) = unframe(data) {
        // drop: the same as above, for what stands in the packet
        let _: Result<Message<'_>, _> = Message::parse(message);
    }
    let Ok(key) = ServerKey::new(SOME_KEY) else {
        return Fuzzed::Refused;
    };
    match verify(data, &Request::new(Nonce::drawn([7; 32]), key)) {
        Ok(_) => Fuzzed::Forged,
        Err(_) => Fuzzed::Refused,
    }
}

#[cfg(test)]
#[path = "fuzz_body_test.rs"]
mod fuzz_body_test;
