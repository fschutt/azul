//! How a server proves on a connection which one it is.
//!
//! TLS below gives the secrecy: hybrid key exchange, and a value that only the two ends of this one connection know (the exporter of TLS 1.3).
//! It says nothing about who is there. So each side then sends its public keys and a signature of suite 3 over
//!
//! ```text
//! its part (caller or answerer) | the kind of the network | the name of the network | its own id | the id of the other | the exporter
//! ```
//!
//! Somebody in the middle has two connections with two exporters, so a proof that he passes on is good on neither. The two parts keep a proof from
//! being sent back to the one who made it, and the id of the other keeps it from being shown to a third server.
//! The kind keeps the proof of a server of one network from counting in a network of another kind that has the same name and the same keys.
//!
//! A client of the storage server is no server and has no id. It knows only which server it wants, and it wants to know before it says anything
//! about itself. For it a server makes a proof with a part and an exporter of their own ([`make_for_client`]). The kind is the
//! one of the storage server, the client does not know the name of the network and gets [`CLIENT_NETWORK`] in its place, and the place of the other has the
//! server's own id once more. Such a proof opens no link between servers, and the proof of a link is none for a client.
//!
//! No socket and no TLS here: bytes in, bytes out, so the same proof works over TCP and inside a QUIC stream.

use std::fmt;

use azul_crypto::{
    policy::Policy,
    sig::{self, sig_public_len, sigset_len, SigSet, SigningKeys, VerifyKeys},
    CryptoError, Rng,
};

use crate::{fault::Fault, valid_name, Id, Me, NetworkKind, SUITE};

/// The domain of the signature.
pub const DOMAIN: &str = "azlin-mesh-link-1";
/// The label of the exporter; its context is the empty text.
pub const EXPORTER: &[u8] = b"EXPORTER-azlin-mesh-link-1";
pub const EXPORTER_BYTES: usize = 64;
/// The label of the exporter of a connection between a client and a server; its context is the empty text.
pub const CLIENT_EXPORTER: &[u8] = b"EXPORTER-azlin-storage-1";
/// What stands in the place of the name of the network in a proof for a client, who does not know that name.
pub const CLIENT_NETWORK: &str = "not-named";
/// The number of this form of the first message, its first byte.
pub const FORM: u8 = 2;

/// Which end of the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Caller,
    Answerer,
    /// A server that proves itself to a client, see [`make_for_client`].
    ForClient,
}

impl Part {
    const fn word(self) -> &'static str {
        match self {
            Part::Caller => "caller",
            Part::Answerer => "answerer",
            Part::ForClient => "for-client",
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
    /// It is the one of a server in a network of this other kind.
    OtherKind(NetworkKind),
    /// The signature is not one of these keys for this connection.
    NotSigned,
}

impl fmt::Display for NoProof {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoProof::OtherForm => out.write_str("its proof is one of another version"),
            NoProof::Malformed => out.write_str("its proof cannot be read"),
            NoProof::OtherKind(kind) => write!(out, "it is a server of a network of the kind {kind}"),
            NoProof::NotSigned => out.write_str("its proof does not hold for this connection"),
        }
    }
}

impl std::error::Error for NoProof {}

/// Why a client does not talk to the server that answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotWanted {
    /// It says itself that it is another one. After a change of an address that is no attack, so a person hears it in other words.
    OtherServer,
    /// It says that it is the wanted one and does not prove it.
    NoProof(NoProof),
}

impl fmt::Display for NotWanted {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotWanted::OtherServer => out.write_str("another server answered"),
            NotWanted::NoProof(why) => why.fmt(out),
        }
    }
}

impl std::error::Error for NotWanted {}

impl From<NoProof> for NotWanted {
    fn from(why: NoProof) -> NotWanted {
        NotWanted::NoProof(why)
    }
}

/// The second byte of a proof.
const fn byte_of(kind: NetworkKind) -> u8 {
    match kind {
        NetworkKind::Ci => 1,
        NetworkKind::Proxy => 2,
        NetworkKind::Storage => 3,
    }
}

/// The most bytes of a proof.
#[must_use]
pub fn most_bytes() -> usize {
    3 + 64 + sig_public_len(SUITE).unwrap_or(0) + sigset_len(SUITE).unwrap_or(0)
}

fn message(part: Part, kind: NetworkKind, network: &str, own: &Id, other: &Id, exporter: &[u8; EXPORTER_BYTES]) -> Vec<u8> {
    // No word and no name of a network has a `|`, and what follows has a fixed length: there is one way to read this.
    let mut message = format!("{}|{kind}|{network}|", part.word()).into_bytes();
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
pub fn make(keys: &SigningKeys, part: Part, kind: NetworkKind, network: &str, other: &Id, exporter: &[u8; EXPORTER_BYTES], rng: &mut dyn Rng) -> Result<Vec<u8>, CryptoError> {
    let public = keys.verify_keys();
    let set = sig::sign(&Policy::strongest(), keys, DOMAIN, &message(part, kind, network, &Id::of(&public), other, exporter), rng)?;
    let mut proof = vec![FORM, byte_of(kind), network.len().try_into().unwrap_or(u8::MAX)];
    proof.extend_from_slice(network.as_bytes());
    proof.extend_from_slice(&public.to_bytes());
    proof.extend_from_slice(&set.to_bytes());
    Ok(proof)
}

/// The proof of the server with `keys` to a client, on the connection with this exporter ([`CLIENT_EXPORTER`]).
///
/// # Errors
///
/// Keys of another suite, or a system without randomness.
pub fn make_for_client(keys: &SigningKeys, exporter: &[u8; EXPORTER_BYTES], rng: &mut dyn Rng) -> Result<Vec<u8>, CryptoError> {
    make(keys, Part::ForClient, NetworkKind::Storage, CLIENT_NETWORK, &Id::of(&keys.verify_keys()), exporter, rng)
}

impl Me {
    /// The proof of this server to somebody who has no id as a server, see [`make_for_client`].
    ///
    /// # Errors
    ///
    /// [`Fault::Own`].
    pub fn prove_to_client(&self, exporter: &[u8; EXPORTER_BYTES]) -> Result<Vec<u8>, Fault> {
        self.prove(Part::ForClient, CLIENT_NETWORK, self.id(), exporter)
    }
}

/// A proof as it came. Until [`Claim::check`] it is what somebody says, and it cost no more than a hash to read.
#[derive(Clone, Debug)]
pub struct Claim {
    /// The kind of the network that it says.
    pub kind: NetworkKind,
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
            let (head, rest) = proof.split_first_chunk::<3>()?;
            let kind = NetworkKind::ALL.into_iter().find(|kind| byte_of(*kind) == head[1])?;
            let (network, rest) = rest.split_at_checked(usize::from(head[2]))?;
            let network = std::str::from_utf8(network).ok().filter(|name| valid_name(name))?.to_string();
            let (keys, signature) = rest.split_at_checked(sig_public_len(SUITE).ok()?)?;
            let keys = VerifyKeys::from_bytes(SUITE, keys).ok()?;
            (signature.len() == sigset_len(SUITE).ok()?).then(|| Claim { kind, network, id: Id::of(&keys), keys, signature: signature.to_vec() })
        };
        read().ok_or(NoProof::Malformed)
    }

    /// Whether the server that sent this holds the keys it names, as the end `part` of the connection with this `exporter`, and meant the server `own` in a
    /// network of this `kind`.
    ///
    /// # Errors
    ///
    /// [`NoProof::OtherKind`], [`NoProof::NotSigned`].
    pub fn check(&self, part: Part, kind: NetworkKind, own: &Id, exporter: &[u8; EXPORTER_BYTES]) -> Result<(), NoProof> {
        if self.kind != kind {
            return Err(NoProof::OtherKind(self.kind));
        }
        let policy = Policy::strongest();
        let set = SigSet::from_bytes(&self.signature, &policy.limits).map_err(|_| NoProof::NotSigned)?;
        let good = set.suite == SUITE && sig::verify(&policy, &self.keys, DOMAIN, &message(part, kind, &self.network, &self.id, own, exporter), &set).is_verified();
        if good { Ok(()) } else { Err(NoProof::NotSigned) }
    }

    /// Whether the server that sent this is the one that the client wanted, on the connection with this exporter ([`CLIENT_EXPORTER`]).
    ///
    /// Example: a client wants the server `a`, and somebody in the middle answers with the proof that `a` gave him. It names `a`, and it does not
    /// verify: it has the exporter of his own connection to `a` in it.
    ///
    /// # Errors
    ///
    /// [`NotWanted::OtherServer`], or [`NoProof::OtherKind`] or [`NoProof::NotSigned`] in [`NotWanted::NoProof`].
    pub fn check_for_client(&self, wanted: &Id, exporter: &[u8; EXPORTER_BYTES]) -> Result<(), NotWanted> {
        if self.id != *wanted {
            return Err(NotWanted::OtherServer);
        }
        if self.network != CLIENT_NETWORK {
            return Err(NoProof::NotSigned.into());
        }
        Ok(self.check(Part::ForClient, NetworkKind::Storage, wanted, exporter)?)
    }
}

#[cfg(test)]
#[path = "proof_test.rs"]
mod tests;
