//! Key proofs: "device key or token" (planning/architecture.md section 2.4 "refresh: device key or
//! token -> short-lived credentials"; DRIFT X-D-07 of S9b; build unit S9, lane W1-S9a).
//!
//! A device proves that it holds its keys in two places:
//!
//! - It lost its token (or its family was revoked by a reuse) and refreshes with its device KEY. The
//!   node gives it a [`Challenge`], the device signs a message that names the purpose, the account, the
//!   subject and that challenge: a [`KeyProof`].
//! - It opens a connection and says `hello` with a credential. It signs the account, its own id and the
//!   [`Exporter`] of the connection, a value only the two ends of this one connection know: a
//!   [`HelloProof`]. Whoever copied the credential, or passes it on from another connection, cannot make
//!   this signature.
//!
//! The registry checks a [`KeyProof`] against the keys in the device's row ([`ProofKeys`]). A node has no
//! such row. Its device brings the public key in the [`HelloProof`], and the credential, which the
//! metadata group signed, names that key by its [`SignerId`] (azlin-creds' `verify_credential`). The
//! checks are PURE: signature verifications and nothing else (no clock, no randomness, no registry
//! read). Whether the challenge is fresh is the caller's (S9b, S9c).
//!
//! The message is `signing_input(domain, account || subject || fresh value)` with one domain per
//! purpose, so a proof made for one purpose is no proof for another. The domain is NUL-free ASCII and
//! the preimage is `domain || 0x00 || bytes` (R4): two purposes never give equal preimages.
//!
//! A proof is a [`SignatureSet`]: every algorithm of the suite signs (Ed25519 and ML-DSA-87 for the
//! suite of today) and every one must verify. A device whose row names a hardware key signs the same
//! message a second time inside its chip ([`crate::hardware`]). That signature stands beside the set
//! and never replaces it.
//!
//! `subject` is the 16 bytes of the id the purpose is about: the DEVICE id for
//! [`ProofPurpose::Refresh`] and [`ProofPurpose::EnrollFinish`], the MEMBER id of the app principal
//! for [`ProofPurpose::AppRefresh`].

use core::fmt;

use azlin_keys::{Entropy, EntropyError};

use crate::document::{document_verifier, DocumentKey, SignatureSet, SignerId, SignerPublic};
use crate::error::{KeyFault, ProofError};
use crate::hardware::{check_hardware, HardwareKey, HardwareSignature};
use crate::ids::{AccountId, DeviceId, MemberId};
use crate::sign::{
    signing_input, Domain, APP_HELLO_V1, APP_REFRESH_V1, ENROLL_FINISH_V1, HELLO_V1, REFRESH_V1,
};

/// A challenge a node gives a device to sign: 16 random bytes, drawn by the node (the registry
/// draws nothing). Public data.
///
/// Implements planning/architecture.md section 2.4 (device key proof); the challenge travels in the
/// `hello` answer (X-D-07).
///
/// Caller: S6 (the `hello` answer draws it), S9b and S9c (the proof's message), S9h (the client
/// signs it).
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

/// What a key proof is for: each purpose has its own signature domain.
///
/// Implements planning/architecture.md section 2.4 and section 5.3 (app principals refresh with a
/// key pair, never a rotating token).
///
/// Caller: S9b (`Refresh` for devices, `AppRefresh` for app principals), S9c (`EnrollFinish`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProofPurpose {
    /// A device refreshes with its key instead of its token.
    Refresh,
    /// A new device claims its first token.
    EnrollFinish,
    /// An app principal refreshes with its key pair.
    AppRefresh,
}

impl ProofPurpose {
    /// Every purpose.
    pub const ALL: [ProofPurpose; 3] = [
        ProofPurpose::Refresh,
        ProofPurpose::EnrollFinish,
        ProofPurpose::AppRefresh,
    ];

    /// The signature domain of the purpose: `azlin-refresh-v1`, `azlin-enroll-finish-v1` or
    /// `azlin-app-refresh-v1`.
    pub const fn domain(self) -> Domain {
        match self {
            ProofPurpose::Refresh => REFRESH_V1,
            ProofPurpose::EnrollFinish => ENROLL_FINISH_V1,
            ProofPurpose::AppRefresh => APP_REFRESH_V1,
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

/// A key proof as it arrives: the challenge it answers, the device's signature set over the proof
/// message, and the signature of its hardware key when it has one.
///
/// Caller: S9b (`DeviceProof::Key`), S9c (`EnrollFinish`), azlin-creds' `RefreshProof::Key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyProof {
    /// The challenge the signatures answer.
    pub challenge: Challenge,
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

/// `account || subject || fresh value`: every part has a fixed length, so there is one way to read it.
fn body(account: &AccountId, subject: &[u8; 16], fresh: &[u8]) -> Vec<u8> {
    [account.as_bytes().as_slice(), subject.as_slice(), fresh].concat()
}

/// The bytes a device signs for a proof: `signing_input(purpose's domain, account || subject ||
/// challenge)`.
///
/// Caller: `verify_key_proof`; a device's chip (it signs exactly these bytes).
pub fn proof_message(
    purpose: ProofPurpose,
    account: &AccountId,
    subject: &[u8; 16],
    challenge: &Challenge,
) -> Vec<u8> {
    signing_input(
        &purpose.domain(),
        &body(account, subject, challenge.as_bytes()),
    )
}

/// Whether `proof` is made with `keys` over exactly this purpose, account, subject and the proof's own
/// challenge. A proof for another purpose, account, subject or challenge, a changed signature and
/// another key are all [`ProofError::Bad`]; nothing panics on any input.
///
/// Pure: whether the challenge is fresh and `keys` are the registered ones is the caller's.
///
/// Implements planning/architecture.md section 2.4 ("refresh: device key or token").
///
/// # Errors
///
/// [`ProofError::Bad`]; [`ProofError::Hardware`] when the device's own signature is good and the one of
/// its hardware key is missing, wrong or not expected.
///
/// Caller: S9b (`apply_refresh` with `DeviceProof::Key`, app principals), S9c (`EnrollFinish`).
pub fn verify_key_proof(
    purpose: ProofPurpose,
    account: &AccountId,
    subject: &[u8; 16],
    keys: &ProofKeys<'_>,
    proof: &KeyProof,
) -> Result<(), ProofError> {
    let message = proof_message(purpose, account, subject, &proof.challenge);
    keys.check(&message, &proof.signature, proof.hardware.as_ref())
}

/// The proof a device makes: its signature set over [`proof_message`] for `challenge`, without a
/// hardware signature ([`KeyProof::with_hardware`] adds it).
///
/// # Errors
///
/// [`KeyFault::Entropy`] when the random source fails: there is no proof without fresh random bytes.
///
/// Seam: S9h (azlin-session signs the node's challenge with the device key) and the tests of S9b
/// and S9c.
pub fn sign_key_proof(
    purpose: ProofPurpose,
    account: &AccountId,
    subject: &[u8; 16],
    challenge: &Challenge,
    key: &DocumentKey,
    ent: &mut dyn Entropy,
) -> Result<KeyProof, KeyFault> {
    let message = body(account, subject, challenge.as_bytes());
    Ok(KeyProof {
        challenge: *challenge,
        signature: key.sign(&purpose.domain(), &message, ent)?,
        hardware: None,
    })
}

/// Who says `hello`: a device or an app principal. A link has no key of its own; it says `hello`
/// without a proof, and its credential names no key and carries the scopes of the link.
///
/// Caller: the connection handler (from the verified credential), azlin-creds' `verify_credential`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelloFrom {
    /// The device of the credential.
    Device(DeviceId),
    /// The app principal (a member of kind `app`) of the credential.
    App(MemberId),
}

impl HelloFrom {
    fn parts(&self) -> (Domain, &[u8; 16]) {
        match self {
            HelloFrom::Device(device) => (HELLO_V1, device.as_bytes()),
            HelloFrom::App(member) => (APP_HELLO_V1, member.as_bytes()),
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
    signing_input(&domain, &body(account, subject, exporter.as_bytes()))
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
    let message = body(account, subject, exporter.as_bytes());
    Ok(HelloProof {
        public: key.public().clone(),
        signature: key.sign(&domain, &message, ent)?,
        hardware: None,
    })
}
