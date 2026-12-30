//! The proofs of a program that cannot read its own key.
//!
//! In a browser the Ed25519 half of the key lies in WebCrypto. It signs there and is never given out, so a
//! script that somebody has smuggled into the page can use the key as long as the page is open, and cannot
//! take it home. WebCrypto answers later (with a promise), therefore a proof is made in two steps: first
//! the bytes that each half signs, then the signatures of the halves.
//!
//! ```no_run
//! # use azlin_regbase::{AlgId, Exporter, Half, SignerPublic};
//! # fn in_the_browser(_: AlgId, _: &[u8]) -> Vec<u8> { Vec::new() }
//! # fn says(me: &azlin_session::Me, exporter: &Exporter, public: &SignerPublic) -> Option<()> {
//! let hello = me.hello_outside(exporter, public).ok()?;
//! let made: Vec<(AlgId, Vec<u8>)> = hello
//!     .algorithms()
//!     .map(|alg| (alg, in_the_browser(alg, hello.bytes())))
//!     .collect();
//! let halves: Vec<Half> = made
//!     .iter()
//!     .map(|(alg, signature)| Half { alg: *alg, signature })
//!     .collect();
//! let proof = hello.signed(&halves).ok()?;
//! # Some(()) }
//! ```

use azlin_creds::RefreshRequest;
use azlin_regbase::{
    hello_message, proof_message, AlgId, ClientVersion, CredentialNonce, Exporter, Half,
    HelloProof, KeyProof, NotWhole, SignerPublic, ToSign,
};

use crate::{
    keep::Keep,
    session::{request, Turn},
    who::{Me, NotSigned},
};

/// A `hello` that is not signed yet.
#[derive(Clone, Debug)]
#[must_use]
pub struct HelloToSign {
    public: SignerPublic,
    to_sign: ToSign,
}

/// A question for a new credential that is not signed yet. It is good as long as the [`Turn`] from which it
/// comes.
#[derive(Clone, Debug)]
#[must_use]
pub struct QuestionToSign {
    me: Me,
    last: Option<CredentialNonce>,
    client: ClientVersion,
    to_sign: ToSign,
}

impl Me {
    /// What the halves of the key sign for `hello`. `public` is the public half of the whole key. Otherwise
    /// as [`Me::hello`].
    ///
    /// # Errors
    ///
    /// [`NotSigned::OtherKey`], and [`NotSigned::Key`] for a suite that nobody signs with any more.
    pub fn hello_outside(
        &self,
        exporter: &Exporter,
        public: &SignerPublic,
    ) -> Result<HelloToSign, NotSigned> {
        let message = hello_message(&self.who.greets(), &self.account, exporter);
        Ok(HelloToSign {
            public: public.clone(),
            to_sign: self.outside(public, message)?,
        })
    }

    fn outside(&self, public: &SignerPublic, message: Vec<u8>) -> Result<ToSign, NotSigned> {
        if public.id() != *self.who.key() {
            return Err(NotSigned::OtherKey);
        }
        Ok(ToSign::new(public, message)?)
    }
}

impl<K: Keep> Turn<K> {
    /// What the halves of the key sign for the question. Otherwise as [`Turn::question`].
    ///
    /// # Errors
    ///
    /// As [`Me::hello_outside`].
    pub fn question_outside(
        &self,
        exporter: &Exporter,
        client: ClientVersion,
        public: &SignerPublic,
    ) -> Result<QuestionToSign, NotSigned> {
        let me = *self.me();
        let (purpose, subject) = me.who.asks_as();
        let message = proof_message(purpose, &me.account, subject, exporter);
        Ok(QuestionToSign {
            me,
            last: self.last(),
            client,
            to_sign: me.outside(public, message)?,
        })
    }
}

impl HelloToSign {
    /// The bytes that each half signs.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.to_sign.bytes()
    }

    /// The algorithms that have to sign them.
    pub fn algorithms(&self) -> impl Iterator<Item = AlgId> + '_ {
        self.to_sign.algorithms()
    }

    /// The proof for `hello`, out of the signatures of the halves.
    ///
    /// # Errors
    ///
    /// [`NotWhole`]: one half alone makes no proof.
    pub fn signed(self, halves: &[Half<'_>]) -> Result<HelloProof, NotWhole> {
        Ok(HelloProof {
            signature: self.to_sign.signed(halves)?,
            public: self.public,
            hardware: None,
        })
    }
}

impl QuestionToSign {
    /// The bytes that each half signs.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.to_sign.bytes()
    }

    /// The algorithms that have to sign them.
    pub fn algorithms(&self) -> impl Iterator<Item = AlgId> + '_ {
        self.to_sign.algorithms()
    }

    /// The question, out of the signatures of the halves.
    ///
    /// # Errors
    ///
    /// [`NotWhole`]: one half alone makes no question.
    pub fn signed(self, halves: &[Half<'_>]) -> Result<RefreshRequest, NotWhole> {
        let proof = KeyProof {
            signature: self.to_sign.signed(halves)?,
            hardware: None,
        };
        Ok(request(&self.me, self.last, self.client, proof))
    }
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod tests;
