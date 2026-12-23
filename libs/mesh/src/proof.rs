//! How a server proves on a connection which one it is.
//!
//! TLS below gives the secrecy: hybrid key exchange, and a value that only the two ends of this one connection know (the exporter of TLS 1.3).
//! It says nothing about who is there. So each side then sends its public keys and a signature of suite 3 over
//!
//! ```text
//! its part (caller or answerer) | the network | its own id | the id of the other | the exporter
//! ```
//!
//! Somebody in the middle has two connections with two exporters, so a proof that he passes on is good on neither. The two parts keep a proof from
//! being sent back to the one who made it, and the id of the other keeps it from being shown to a third server.
//!
//! No socket and no TLS here: bytes in, bytes out, so the same proof works over TCP and inside a QUIC stream.

use std::fmt;

use azul_crypto::{
    policy::Policy,
    sig::{self, sig_public_len, sigset_len, SigSet, SigningKeys, VerifyKeys},
    CryptoError, Rng,
};

use crate::{valid_name, Id, SUITE};

/// The domain of the signature.
pub const DOMAIN: &str = "azlin-mesh-link-1";
/// The label of the exporter; its context is the empty text.
pub const EXPORTER: &[u8] = b"EXPORTER-azlin-mesh-link-1";
pub const EXPORTER_BYTES: usize = 64;
/// The number of this form of the first message, its first byte.
pub const FORM: u8 = 1;

/// Which end of the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Caller,
    Answerer,
}

impl Part {
    const fn word(self) -> &'static str {
        match self {
            Part::Caller => "caller",
            Part::Answerer => "answerer",
        }
    }
}

/// Why a proof is none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoProof {
    /// It has the number of another form of the first message: the other side is another version.
    OtherForm,
    /// It is not written as one.
    Malformed,
    /// The signature is not one of these keys for this connection.
    NotSigned,
}

impl fmt::Display for NoProof {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            NoProof::OtherForm => "its proof is one of another version",
            NoProof::Malformed => "its proof cannot be read",
            NoProof::NotSigned => "its proof does not hold for this connection",
        })
    }
}

impl std::error::Error for NoProof {}

/// The most bytes of a proof.
#[must_use]
pub fn most_bytes() -> usize {
    2 + 64 + sig_public_len(SUITE).unwrap_or(0) + sigset_len(SUITE).unwrap_or(0)
}

fn message(part: Part, network: &str, own: &Id, other: &Id, exporter: &[u8; EXPORTER_BYTES]) -> Vec<u8> {
    // The name of a network has no `|`, and what follows has a fixed length: there is one way to read this.
    let mut message = format!("{}|{network}|", part.word()).into_bytes();
    message.extend_from_slice(own.bytes());
    message.extend_from_slice(other.bytes());
    message.extend_from_slice(exporter);
    message
}

/// The proof of the server with `keys` to the server `other`, on the connection with this `exporter`.
///
/// # Errors
///
/// Keys of another suite, or a system without randomness.
pub fn make(keys: &SigningKeys, part: Part, network: &str, other: &Id, exporter: &[u8; EXPORTER_BYTES], rng: &mut dyn Rng) -> Result<Vec<u8>, CryptoError> {
    let public = keys.verify_keys();
    let set = sig::sign(&Policy::strongest(), keys, DOMAIN, &message(part, network, &Id::of(&public), other, exporter), rng)?;
    let mut proof = vec![FORM, network.len().try_into().unwrap_or(u8::MAX)];
    proof.extend_from_slice(network.as_bytes());
    proof.extend_from_slice(&public.to_bytes());
    proof.extend_from_slice(&set.to_bytes());
    Ok(proof)
}

/// A proof as it came. Until [`Claim::check`] it is what somebody says, and it cost no more than a hash to read.
#[derive(Clone, Debug)]
pub struct Claim {
    pub network: String,
    pub id: Id,
    keys: VerifyKeys,
    signature: Vec<u8>,
}

impl Claim {
    /// # Errors
    ///
    /// [`NoProof::OtherForm`] or [`NoProof::Malformed`].
    pub fn read(proof: &[u8]) -> Result<Claim, NoProof> {
        if proof.first().is_some_and(|form| *form != FORM) {
            return Err(NoProof::OtherForm);
        }
        let read = || {
            let (head, rest) = proof.split_first_chunk::<2>()?;
            let (network, rest) = rest.split_at_checked(usize::from(head[1]))?;
            let network = std::str::from_utf8(network).ok().filter(|name| valid_name(name))?.to_string();
            let (keys, signature) = rest.split_at_checked(sig_public_len(SUITE).ok()?)?;
            let keys = VerifyKeys::from_bytes(SUITE, keys).ok()?;
            (signature.len() == sigset_len(SUITE).ok()?).then(|| Claim { network, id: Id::of(&keys), keys, signature: signature.to_vec() })
        };
        read().ok_or(NoProof::Malformed)
    }

    /// Whether the server that sent this holds the keys it names, as the end `part` of the connection with this `exporter`, and meant the server `own`.
    ///
    /// # Errors
    ///
    /// [`NoProof::NotSigned`].
    pub fn check(&self, part: Part, own: &Id, exporter: &[u8; EXPORTER_BYTES]) -> Result<(), NoProof> {
        let policy = Policy::strongest();
        let set = SigSet::from_bytes(&self.signature, &policy.limits).map_err(|_| NoProof::NotSigned)?;
        let good = set.suite == SUITE && sig::verify(&policy, &self.keys, DOMAIN, &message(part, &self.network, &self.id, own, exporter), &set).is_verified();
        if good { Ok(()) } else { Err(NoProof::NotSigned) }
    }
}

#[cfg(test)]
#[path = "proof_test.rs"]
mod tests;
