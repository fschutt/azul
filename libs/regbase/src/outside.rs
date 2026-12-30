//! Signing with a key that this program cannot read.
//!
//! A key has one half for each algorithm of its suite, and [`DocumentKey`](crate::DocumentKey) holds all of
//! them. In a browser that is not so. The Ed25519 half lies in WebCrypto, which signs with it and never
//! gives it out, not even to the page that made it. So whoever can read everything that the page can read
//! still has no whole key.
//!
//! Signing takes two steps then, because WebCrypto answers later:
//!
//! 1. [`ToSign::bytes`] are the bytes that each half signs, all of them the same ones.
//! 2. [`ToSign::signed`] puts the signatures together. It checks the result with the public key, so a half
//!    that is missing or belongs to another key is found here and not by a server.

use azlin_seams::verify::SET_DOMAIN;
use azul_crypto::sig::{preimage, SigRecord, SigSet, VerifyKeys};
use azul_crypto::{Component, KeyId};

pub use azul_crypto::AlgId;

use crate::document::{document_verifier, SignatureSet, SignerPublic};
use crate::error::KeyFault;

/// The signature of one half of a key.
///
/// Caller: a program in a browser.
#[derive(Clone, Copy, Debug)]
pub struct Half<'a> {
    /// Its algorithm.
    pub alg: AlgId,
    /// The signature over [`ToSign::bytes`], as the algorithm writes it.
    pub signature: &'a [u8],
}

/// The halves do not make a signature. Nothing was sent.
///
/// Caller: [`ToSign::signed`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotWhole {
    /// This algorithm of the suite has not signed.
    #[error("a half of the key has not signed")]
    Missing(AlgId),
    /// Two signatures of one algorithm, or one of an algorithm that the key does not have.
    #[error("a signature belongs to no half of this key")]
    TooMany,
    /// The signatures are all there, and at least one of them is not of this key over these bytes.
    #[error("the signatures are not of this key")]
    Wrong,
}

/// Something that is to be signed with a key that lies outside.
///
/// Caller: azlin-session, for `hello` and for the question for a new credential.
#[derive(Clone, Debug)]
pub struct ToSign {
    public: SignerPublic,
    parts: Vec<(Component, KeyId)>,
    /// What the document signs.
    framed: Vec<u8>,
    /// What each half signs. The names of all halves stand in it, so the signature of one half is worth
    /// nothing beside a half of another key.
    bytes: Vec<u8>,
}

impl ToSign {
    /// What the key with the public half `public` signs to sign `framed`, which is a
    /// [`signing_input`](crate::signing_input).
    ///
    /// # Errors
    ///
    /// [`KeyFault::Refused`] when azlin-crypto does not know the suite.
    ///
    /// Caller: azlin-session.
    pub fn new(public: &SignerPublic, framed: Vec<u8>) -> Result<ToSign, KeyFault> {
        let keys =
            VerifyKeys::from_bytes(public.suite(), public.keys()).map_err(|_| KeyFault::Refused)?;
        let parts: Vec<(Component, KeyId)> = keys
            .parts
            .iter()
            .map(|half| (Component::new(half.alg, half.ver), half.key_id()))
            .collect();
        let bytes = preimage(SET_DOMAIN, public.suite(), &parts, &framed);
        Ok(ToSign {
            public: public.clone(),
            parts,
            framed,
            bytes,
        })
    }

    /// The bytes that each half signs. ML-DSA signs them with an empty context.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The algorithms that have to sign.
    pub fn algorithms(&self) -> impl Iterator<Item = AlgId> + '_ {
        self.parts.iter().map(|(component, _)| component.alg)
    }

    /// The signature that all halves make together.
    ///
    /// # Errors
    ///
    /// [`NotWhole`].
    pub fn signed(&self, halves: &[Half<'_>]) -> Result<SignatureSet, NotWhole> {
        if halves.len() > self.parts.len() {
            return Err(NotWhole::TooMany);
        }
        let mut records = Vec::with_capacity(self.parts.len());
        for (component, key_id) in &self.parts {
            let mut of_this = halves.iter().filter(|half| half.alg == component.alg);
            let half = of_this.next().ok_or(NotWhole::Missing(component.alg))?;
            if of_this.next().is_some() {
                return Err(NotWhole::TooMany);
            }
            records.push(SigRecord {
                alg: component.alg,
                ver: component.ver,
                key_id: *key_id,
                bytes: half.signature.to_vec(),
            });
        }
        let set = SigSet {
            suite: self.public.suite(),
            records,
        };
        let set = SignatureSet::from_bytes(&set.to_bytes()).map_err(|_| NotWhole::Wrong)?;
        self.public
            .check(&document_verifier(), &self.framed, &set)
            .map_err(|_| NotWhole::Wrong)?;
        Ok(set)
    }
}
