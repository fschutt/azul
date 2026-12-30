//! Key proofs: somebody shows that he holds a key, on this connection and on no other.
//!
//! A device proves that it holds its keys in two places: it opens a connection and says `hello` with
//! a credential ([`HelloProof`]), and it asks for a new credential ([`KeyProof`]), a new device for its
//! first one. An app principal does the same. Somebody without a working device does it with the key
//! that comes out of the code on his paper ([`AsksFrom::Recovery`]).
//!
//! What is signed is the account, the id of the one who signs, and the [`Exporter`] of the connection,
//! a value that only the two ends of this one connection know. Example: a server in between has one
//! connection to Anna's laptop and one to the real node. It passes on what the laptop signed, and the
//! real node sees another exporter and refuses it. So no node has to draw a challenge and remember it.
//!
//! A device that asks for a credential also signs which one it got last, and how often it has asked since
//! ([`AsksFrom::Device`]). The registry does not see the connection itself, it hears from a server which one it
//! was. Without the two numbers a hacked server that once got a question of Anna's laptop could send it again as
//! a new one. With them it can only repeat the old one, and that changes nothing.
//!
//! The registry checks a [`KeyProof`] against the keys in the device's row ([`ProofKeys`]). A node has no
//! such row at `hello`. The device brings the public key in the [`HelloProof`], and the credential,
//! which the metadata group signed, names that key by its [`SignerId`] (azlin-creds'
//! `verify_credential`). The checks are PURE: signature verifications and nothing else.
//!
//! The message is `signing_input(domain, account || subject || exporter)`, and for the question of a device
//! `signing_input(domain, account || device || last || attempt || exporter)`. Each purpose has a domain of its
//! own, so a proof made for one is no proof for another, with one exception: a person who comes back into
//! her account signs `azlin-recovery-v1` both for `hello` ([`HelloFrom::Recovery`]) and for the refresh of
//! that short credential ([`AsksFrom::Recovery`]). It is the same key, the same person and the same
//! connection, and both answers are the same right, so nobody gains anything by using one for the other.
//! The domain is NUL-free ASCII and the preimage is `domain || 0x00 || bytes`: two domains never give equal
//! preimages.
//!
//! A proof is a [`SignatureSet`]: every algorithm of the suite signs (Ed25519 and ML-DSA-87 for the
//! suite of today) and every one must verify. A device whose row names a hardware key signs the same
//! message a second time inside its chip ([`crate::hardware`]). That signature stands beside the set
//! and never replaces it.
//!
//! `subject` is the 16 bytes of the id of the one who signs: of the device, or of the member (an app principal, a
//! person who comes back).

use core::fmt;

use azlin_keys::{Entropy, EntropyError};

use crate::document::{document_verifier, DocumentKey, SignatureSet, SignerId, SignerPublic};
use crate::error::{KeyFault, ProofError};
use crate::hardware::{check_hardware, HardwareKey, HardwareSignature};
use crate::ids::{AccountId, CredentialNonce, DeviceId, MemberId};
use crate::sign::{
    signing_input, Domain, APP_HELLO_V1, APP_REFRESH_V2, HELLO_V1, RECOVERY_V1, REFRESH_V2,
};

/// A challenge somebody gives another one to sign: 16 random bytes. Public data.
///
/// Between a client and a node it is not needed, because the connection has its [`Exporter`]. A service
/// that runs behind the program of somebody else, for example the server of a meeting, sees no
/// exporter and draws a challenge.
///
/// Caller: azlin-creds (`ShownTo::Service`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Challenge([u8; 16]);

impl Challenge {
    /// The number of bytes of a challenge.
    pub const LEN: usize = 16;

    /// The challenge with these bytes.
    pub const fn from_bytes(bytes: [u8; 16]) -> Challenge {
        Challenge(bytes)
    }

    /// The bytes of the challenge.
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    /// A fresh challenge from the entropy seam; on a failure there is none (never a challenge of
    /// zeroes).
    pub fn generate(ent: &mut dyn Entropy) -> Result<Challenge, EntropyError> {
        let mut bytes = [0u8; 16];
        ent.fill(&mut bytes)?;
        Ok(Challenge(bytes))
    }
}

/// The exporter of one connection (RFC 8446 section 7.5): 64 bytes that the two ends of a TLS 1.3
/// connection compute from its keys. Somebody between them has two connections with two exporters, so a
/// signature over one is worth nothing on the other. It is no key, and it is not printed.
///
/// Caller: the connection handler and the client (`hello`), azlin-creds' `Shown`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Exporter([u8; Exporter::LEN]);

impl Exporter {
    /// The number of bytes of an exporter, the same as between two servers.
    pub const LEN: usize = 64;

    /// The exporter with these bytes.
    pub const fn from_bytes(bytes: [u8; Exporter::LEN]) -> Exporter {
        Exporter(bytes)
    }

    /// The bytes of the exporter.
    pub const fn as_bytes(&self) -> &[u8; Exporter::LEN] {
        &self.0
    }
}

/// Prints `Exporter(..)`.
impl fmt::Debug for Exporter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Exporter(..)")
    }
}

/// Who asks for a credential, and what he says beside his name. A [`KeyProof`] signs all of it.
///
/// Implements planning/architecture.md section 2.4 and section 5.3.
///
/// Caller: the registry (what a question says), azlin-session (what a device signs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsksFrom {
    /// A device asks for a credential, also for its first one.
    Device {
        /// Which device.
        device: DeviceId,
        /// The credential that it got last; `None` when it has none.
        last: Option<CredentialNonce>,
        /// How often the device has asked with this `last`, this question included. Example: the answer to the
        /// first question is lost, and the laptop asks again. That question has the number 2.
        attempt: u32,
    },
    /// An app principal (a member of kind `app`) asks for a new credential.
    App(MemberId),
    /// Somebody who has lost his devices asks for a credential with the key of a recovery way. The key
    /// says which way it is: each way of a person has its own.
    Recovery(MemberId),
}

impl AsksFrom {
    /// The signature domain: `azlin-refresh-v2`, `azlin-app-refresh-v2` or `azlin-recovery-v1`.
    pub const fn domain(&self) -> Domain {
        match self {
            AsksFrom::Device { .. } => REFRESH_V2,
            AsksFrom::App(_) => APP_REFRESH_V2,
            AsksFrom::Recovery(_) => RECOVERY_V1,
        }
    }

    /// What stands between the domain and the end of the message. Each part has a fixed length, and which parts
    /// there are follows from the domain, so there is one way to read it.
    fn body(&self, account: &AccountId, exporter: &Exporter) -> Vec<u8> {
        match self {
            AsksFrom::Device {
                device,
                last,
                attempt,
            } => {
                let (has_one, nonce) = match last {
                    Some(nonce) => (1, *nonce.as_bytes()),
                    None => (0, [0; 16]),
                };
                [
                    account.as_bytes().as_slice(),
                    device.as_bytes(),
                    &[has_one],
                    &nonce,
                    &attempt.to_be_bytes(),
                    exporter.as_bytes(),
                ]
                .concat()
            }
            AsksFrom::App(member) | AsksFrom::Recovery(member) => {
                body(account, member.as_bytes(), exporter)
            }
        }
    }
}

/// The keys a proof must be made with, as the registry's row has them: the signing key of the device or
/// app and, when the row names one, the device's hardware key.
///
/// Caller: S9b and S9c build it from a row, [`verify_hello_proof`] from what the credential names.
#[derive(Clone, Copy, Debug)]
pub struct ProofKeys<'a> {
    /// The signing key (the `sig_pub` column).
    pub public: &'a SignerPublic,
    /// The hardware key the row names.
    pub hardware: Option<&'a HardwareKey>,
}

impl ProofKeys<'_> {
    /// Whether both signatures are there and good over `preimage`. The device's own is checked first:
    /// a refusal of the hardware key is an answer to the device and to nobody else.
    fn check(
        &self,
        preimage: &[u8],
        signature: &SignatureSet,
        hardware: Option<&HardwareSignature>,
    ) -> Result<(), ProofError> {
        self.public
            .check(&document_verifier(), preimage, signature)
            .map_err(|_| ProofError::Bad)?;
        check_hardware(self.hardware, hardware, preimage)?;
        Ok(())
    }
}

/// A key proof as it arrives: the signature set over the proof message, and the signature of the
/// hardware key of the device when it has one. It does not say for which connection it was made: whoever
/// checks it puts in the exporter of the connection on which it came.
///
/// Caller: the registry's answer to a refresh, azlin-creds' `RefreshFrom`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyProof {
    /// The device's signature set over [`proof_message`].
    pub signature: SignatureSet,
    /// The hardware key's signature over the same message.
    pub hardware: Option<HardwareSignature>,
}

impl KeyProof {
    /// The same proof with the signature of the device's hardware key beside its own. The chip signs
    /// [`proof_message`].
    ///
    /// Caller: S9h (a device with a hardware key).
    pub fn with_hardware(self, signature: HardwareSignature) -> KeyProof {
        KeyProof {
            hardware: Some(signature),
            ..self
        }
    }
}

/// `account || subject || exporter`: every part has a fixed length, so there is one way to read it.
fn body(account: &AccountId, subject: &[u8; 16], exporter: &Exporter) -> Vec<u8> {
    [
        account.as_bytes().as_slice(),
        subject.as_slice(),
        exporter.as_bytes().as_slice(),
    ]
    .concat()
}

/// The bytes that somebody signs to get a credential: `signing_input(domain, account || device || one byte that
/// says whether there is a last credential || its 16 bytes or zeroes || the attempt in 4 bytes, the big end
/// first || exporter)` for a device, and `signing_input(domain, account || member || exporter)` for the others.
///
/// Caller: `verify_key_proof`; a device's chip (it signs exactly these bytes).
pub fn proof_message(from: &AsksFrom, account: &AccountId, exporter: &Exporter) -> Vec<u8> {
    signing_input(&from.domain(), &from.body(account, exporter))
}

/// Whether `proof` is made with `keys` by exactly this one, who says exactly this, for this account and on this
/// connection. A proof for another device, another number, another account or another connection, a changed
/// signature and another key are all [`ProofError::Bad`]; nothing panics on any input.
///
/// Pure: whether `keys` are the registered ones is the caller's, and `exporter` is the one that the node
/// computed itself for the connection on which the proof came, never one that somebody sent.
///
/// Implements planning/architecture.md section 2.4 ("refresh").
///
/// # Errors
///
/// [`ProofError::Bad`]; [`ProofError::Hardware`] when the device's own signature is good and the one of
/// its hardware key is missing, wrong or not expected.
///
/// Caller: the registry (`apply_refresh`).
pub fn verify_key_proof(
    from: &AsksFrom,
    account: &AccountId,
    exporter: &Exporter,
    keys: &ProofKeys<'_>,
    proof: &KeyProof,
) -> Result<(), ProofError> {
    let message = proof_message(from, account, exporter);
    keys.check(&message, &proof.signature, proof.hardware.as_ref())
}

/// The proof of whoever asks: the signature set over [`proof_message`] for this connection, without a
/// hardware signature ([`KeyProof::with_hardware`] adds it).
///
/// # Errors
///
/// [`KeyFault::Entropy`] when the random source fails: there is no proof without fresh random bytes.
///
/// Seam: azlin-session signs with the device key; the tests of the registry.
pub fn sign_key_proof(
    from: &AsksFrom,
    account: &AccountId,
    exporter: &Exporter,
    key: &DocumentKey,
    ent: &mut dyn Entropy,
) -> Result<KeyProof, KeyFault> {
    let message = from.body(account, exporter);
    Ok(KeyProof {
        signature: key.sign(&from.domain(), &message, ent)?,
        hardware: None,
    })
}

/// Who says `hello`: a device, an app principal, or a person with a recovery way. A link has no key of its own; it says `hello`
/// without a proof, and its credential names no key and carries the scopes of the link.
///
/// Caller: the connection handler (from the verified credential), azlin-creds' `verify_credential`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelloFrom {
    /// The device of the credential.
    Device(DeviceId),
    /// The app principal (a member of kind `app`) of the credential.
    App(MemberId),
    /// The person who holds a recovery way: the credential names the key of the way.
    Recovery(MemberId),
}

impl HelloFrom {
    fn parts(&self) -> (Domain, &[u8; 16]) {
        match self {
            HelloFrom::Device(device) => (HELLO_V1, device.as_bytes()),
            HelloFrom::App(member) => (APP_HELLO_V1, member.as_bytes()),
            HelloFrom::Recovery(member) => (RECOVERY_V1, member.as_bytes()),
        }
    }
}

/// What a device sends beside its credential in `hello`: its public key, its signature set over
/// [`hello_message`], and the signature of its hardware key when its credential names one.
///
/// On the wire: the bytes of the key (2,626 today, `SignerPublic::to_bytes`), the bytes of the set
/// (4,765 today, `SignatureSet::as_bytes`) and, as a field that may be absent, 64 bytes
/// (`HardwareSignature::as_bytes`).
///
/// Caller: azlin-wire (the body of `hello`), the connection handler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelloProof {
    /// The public key the set is made with. Nobody has vouched for it: it counts only when it is the
    /// key the credential names.
    pub public: SignerPublic,
    /// The device's signature set.
    pub signature: SignatureSet,
    /// The hardware key's signature over the same message.
    pub hardware: Option<HardwareSignature>,
}

impl HelloProof {
    /// The same proof with the signature of the device's hardware key beside its own. The chip signs
    /// [`hello_message`].
    ///
    /// Caller: S9h (a device with a hardware key).
    pub fn with_hardware(self, signature: HardwareSignature) -> HelloProof {
        HelloProof {
            hardware: Some(signature),
            ..self
        }
    }
}

/// The bytes a device signs on a new connection: `signing_input(domain, account || device or member ||
/// exporter)`.
///
/// Caller: `verify_hello_proof`; a device's chip (it signs exactly these bytes).
pub fn hello_message(from: &HelloFrom, account: &AccountId, exporter: &Exporter) -> Vec<u8> {
    let (domain, subject) = from.parts();
    signing_input(&domain, &body(account, subject, exporter))
}

/// Whether `proof` is made with the key `named`, by exactly this device (or app principal) of this
/// account, on the connection with this exporter; and with the hardware key too when there is one.
/// `named` and `hardware` come from a credential whose signature was checked.
///
/// # Errors
///
/// [`ProofError::OtherKey`] when the key the proof brings is not `named`; the rest as
/// [`verify_key_proof`].
///
/// Caller: azlin-creds' `verify_credential`. A connection handler asks that function, not this one.
pub fn verify_hello_proof(
    from: &HelloFrom,
    account: &AccountId,
    exporter: &Exporter,
    named: &SignerId,
    hardware: Option<&HardwareKey>,
    proof: &HelloProof,
) -> Result<(), ProofError> {
    if proof.public.id() != *named {
        return Err(ProofError::OtherKey);
    }
    let keys = ProofKeys {
        public: &proof.public,
        hardware,
    };
    let message = hello_message(from, account, exporter);
    keys.check(&message, &proof.signature, proof.hardware.as_ref())
}

/// The proof a device makes on a new connection, without a hardware signature
/// ([`HelloProof::with_hardware`] adds it).
///
/// # Errors
///
/// As [`sign_key_proof`].
///
/// Seam: S9h (azlin-session says `hello`).
pub fn sign_hello_proof(
    from: &HelloFrom,
    account: &AccountId,
    exporter: &Exporter,
    key: &DocumentKey,
    ent: &mut dyn Entropy,
) -> Result<HelloProof, KeyFault> {
    let (domain, subject) = from.parts();
    let message = body(account, subject, exporter);
    Ok(HelloProof {
        public: key.public().clone(),
        signature: key.sign(&domain, &message, ent)?,
        hardware: None,
    })
}
