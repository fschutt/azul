//! What the token server and its stand-in in the payment sandbox share, so that the stand-in
//! cannot drift from it: who signed a request ([`request`]), who belongs to an account
//! ([`roster`]), the hold ticket ([`ticket`]), the stored form of a ledger ([`snapshot`]), the
//! server's settings ([`config`]), what a body asks ([`orders`]) and the answers ([`answer`]). No
//! I/O and no clock.

pub mod answer;
pub mod config;
pub mod orders;
pub mod request;
pub mod roster;
pub mod snapshot;
pub mod ticket;

pub use answer::{refusal_answer, status_answer, Viewer};
pub use config::{Config, Role, Service};
pub use request::{Caller, Claim, Denied};
pub use roster::{Machine, Roster};

/// The lower-case hex of `bytes`.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        // writing to a String does not fail
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// The bytes of a hex text of at most `most` bytes.
#[must_use]
pub fn unhex(text: &str, most: usize) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 || text.len() / 2 > most {
        return None;
    }
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    text.as_bytes().chunks_exact(2).map(|p| Some(digit(p[0])? << 4 | digit(p[1])?)).collect()
}

/// The hex of the hash an id of `parts` is made from: each part after its length, so no two lists
/// of parts give one id.
#[must_use]
pub fn id_of(parts: &[&[u8]]) -> String {
    use azul_crypto::hash::{hash_role, HashRole};
    let mut data = Vec::new();
    for p in parts {
        data.extend_from_slice(&(p.len() as u64).to_be_bytes());
        data.extend_from_slice(p);
    }
    hex(&hash_role(HashRole::Id, &data).bytes)
}

#[cfg(test)]
#[path = "../server_test.rs"]
mod tests;
