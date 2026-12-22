//! Who gets which copy of an encrypted message.
//!
//! The recipients of an encrypted message can be read from it: the key IDs stand in front of the data.
//! So a Bcc recipient never shares a copy with the others: each gets one of its own, encrypted to
//! that recipient and to the sender. Hiding the key IDs in one common copy was the other way; it
//! still tells the number of recipients, and it makes every program of every recipient try all its
//! keys. A copy for each costs one more message on the wire and tells nothing.

use crate::{address, engine::Cert};

/// A recipient and the key for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Party {
    pub address: String,
    pub cert: Option<Cert>,
}

/// What a copy is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// To and Cc.
    Main,
    /// One Bcc recipient.
    Bcc,
    /// The sender's own, for Sent. It names the Bcc recipients, inside.
    Own,
}

/// One copy: whom it goes to and which keys open it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub purpose: Use,
    /// The addresses it is delivered to; none for the own copy.
    pub deliver_to: Vec<String>,
    /// The keys it is encrypted to, each once, the own one always.
    pub encrypt_to: Vec<Cert>,
}

/// The copies of a message to `to_and_cc` and `bcc`, written by `own`. A recipient who is in To and in
/// Bcc gets the main copy only.
///
/// # Errors
///
/// The addresses that have no key. Nothing is sent then.
pub fn copies(to_and_cc: &[Party], bcc: &[Party], own: &Cert) -> Result<Vec<Copy>, Vec<String>> {
    let missing: Vec<String> = to_and_cc.iter().chain(bcc).filter(|p| p.cert.is_none()).map(|p| p.address.clone()).collect();
    if !missing.is_empty() {
        return Err(missing);
    }
    let copy = |purpose, parties: &[&Party]| {
        let mut out = Copy { purpose, deliver_to: Vec::new(), encrypt_to: Vec::new() };
        for party in parties {
            if !out.deliver_to.iter().any(|a| address::same(a, &party.address)) {
                out.deliver_to.push(party.address.clone());
            }
        }
        for cert in parties.iter().filter_map(|p| p.cert.as_ref()).chain([own]) {
            if !out.encrypt_to.iter().any(|c| c.fingerprint == cert.fingerprint) {
                out.encrypt_to.push(cert.clone());
            }
        }
        out
    };
    let mut out = Vec::new();
    if !to_and_cc.is_empty() {
        out.push(copy(Use::Main, &to_and_cc.iter().collect::<Vec<_>>()));
    }
    let mut hidden: Vec<&Party> = Vec::new();
    for party in bcc {
        if !to_and_cc.iter().chain(hidden.iter().copied()).any(|p| address::same(&p.address, &party.address)) {
            hidden.push(party);
            out.push(copy(Use::Bcc, &[party]));
        }
    }
    out.push(copy(Use::Own, &[]));
    Ok(out)
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod plan_test;
