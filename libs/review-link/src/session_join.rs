//! How two computers that have never met know that nobody is between them. The transport says which KEY is at the other end; that the key
//! is Anna's computer, and not one that calls itself so, only Anna can say. Both screens show six digits made from both keys and a random
//! number of each side, and the two people compare them.
//!
//! Six digits are few: somebody between the two could try keys until the digits agree on both sides. So the one that asks first sends a
//! PROMISE of its number (its hash), gets the other's number, and only then shows its own. Whoever is in between has to choose before it
//! knows, and is found out in all but one of a million tries. (And there are few tries: `limits::MAX_TRIES`.)

use azul_crypto::ct::ct_eq;
use azul_crypto::hash::{hash_parts, HashAlg};

use crate::pairing::{Entropy, EntropyError};

/// The random number of one side.
pub type Number = [u8; 32];

/// A new number.
///
/// # Errors
/// The system gave no random bytes: there is no joining then.
pub fn new_number(entropy: &mut dyn Entropy) -> Result<Number, EntropyError> {
    let mut number = [0u8; 32];
    entropy.fill(&mut number)?;
    Ok(number)
}

/// The promise of `number` by the computer `asker` to the computer `asked`: it is good between these two only.
#[must_use]
pub fn promise_of(number: &Number, asker: &str, asked: &str) -> [u8; 32] {
    digest(&[b"azreview-join-promise-v1", &[0], number, asker.as_bytes(), &[0], asked.as_bytes()])
}

/// Whether `number` is the one that was promised.
#[must_use]
pub fn keeps_promise(promise: &[u8; 32], number: &Number, asker: &str, asked: &str) -> bool {
    ct_eq(promise, &promise_of(number, asker, asked))
}

/// The six digits both screens show (0 to 999 999; `pairing::format_code` writes them).
#[must_use]
pub fn code_of(asker_number: &Number, asked_number: &Number, asker: &str, asked: &str) -> u32 {
    let d = digest(&[b"azreview-join-code-v1", &[0], asker_number, asked_number, asker.as_bytes(), &[0], asked.as_bytes()]);
    u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000
}

fn digest(parts: &[&[u8]]) -> [u8; 32] {
    let bytes = hash_parts(HashAlg::Sha256, parts).bytes;
    let mut out = [0u8; 32];
    for (to, from) in out.iter_mut().zip(bytes.iter()) {
        *to = *from;
    }
    out
}

#[cfg(test)]
#[path = "session_join_test.rs"]
mod session_join_test;
