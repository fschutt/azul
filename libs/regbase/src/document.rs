//! The keys and the signatures of the registry's documents: a credential, the certificate of a
//! credential key, a member assertion, an entitlement, the proof of a device (planning/architecture.md
//! section 2.4 "The metadata group and the session plane", section 2.5 "Signed structures, each with
//! its own domain string"; crypto audit 2026-12-09, CRYPTO-41).
//!
//! A document carries a SIGNATURE SET: one signature for each algorithm of a suite. The suite of today
//! has two, a classical one (Ed25519) and a post-quantum one (ML-DSA-87). Both must verify. A document
//! with one of the two is no document: [`SignatureSet::from_bytes`] refuses it before a key is looked
//! up, so no caller can forget the check.
//!
//! Nothing here names a suite. A new key is made under the strongest suite of azlin-crypto for ordinary
//! records, and a key or a set of a weaker suite, of a suite for root keys only or of an unknown suite
//! is refused. When a stronger suite is added to azlin-crypto, new keys use it and the keys of today
//! stay readable, with no change here.
//!
//! | item | what | size under the suite of today |
//! |---|---|---|
//! | [`SignerPublic`] | the public key of a signer: the suite and the public keys of its algorithms | 2 + 2,624 bytes |
//! | [`SignerId`] | the name of such a key: SHA-384 over the suite and the public keys | 48 bytes |
//! | [`SignatureSet`] | the signatures of one document | 4,765 bytes |
//! | [`DocumentKey`] | the secret half | 2 + 64 bytes of seeds |
//!
//! A certificate and an entitlement name the key that signed them by its [`SignerId`], and the verifier
//! takes the 2,624 bytes from its own anchors. The id is a hash of the whole key, so it cannot name two.
//!
//! What a signature covers is `domain || 0x00 || bytes` ([`crate::sign::signing_input`]), for every
//! algorithm of the set.

use core::fmt;
use std::sync::Arc;

use azlin_keys::{Entropy, EntropyError};
use azlin_seams::verify::{sign_set, SetVerifier, SigAlg, SignatureVerifier, VerifyError};
use azul_crypto::hash::sha384_parts;
use azul_crypto::registry::{self, Suite};
use azul_crypto::sig::{
    default_suite, sig_keygen, sig_public_len, sigset_len, SigSet, SigningKeys,
};
use azul_crypto::{CryptoError, Policy, Rng, RngError};
use zeroize::Zeroizing;

pub use azul_crypto::SuiteId;

use crate::error::{BoundError, KeyFault, SetError};
use crate::sign::{signing_input, Domain};

/// The bytes of the suite id in front of a stored key.
const SUITE_ID_LEN: usize = 2;

/// What the hash of a [`SignerId`] starts with, so that it is the hash of nothing else.
const SIGNER_ID_DOMAIN: &[u8] = b"azlin-signer-id-v1\0";

/// The suite `id` when a document may be signed under it: the policy for our own ends allows it, it
/// signs, and it is not kept for root keys. `None` for any other.
pub(crate) fn document_suite(id: SuiteId) -> Option<&'static Suite> {
    let Ok(suite) = registry::suite(id) else {
        return None;
    };
    let allowed = Policy::strongest().admit_produce(suite, None).is_ok();
    (allowed && suite.can_sign() && !suite.root_only).then_some(suite)
}

/// The suite a key made today is of: the strongest for ordinary records. The bundles beside a new signing
/// key (a device's KEM bundle) are made under the same suite, because a row holds one suite for both.
///
/// Caller: a new device, the testkit of azlin-registry.
pub fn new_key_suite() -> SuiteId {
    default_suite(false)
}

/// The first bytes of a value in a log line: enough to tell two apart, never the whole.
fn write_short(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    for byte in bytes.iter().take(4) {
        write!(f, "{byte:02x}")?;
    }
    f.write_str("..")
}

/// The name of a signer's public key: SHA-384 over the suite and the public keys of all its
/// algorithms. Public data. Two keys never have the same name, so a certificate names the identity key
/// with these 48 bytes and need not carry the key.
///
/// Caller: `SignerPublic::id`, azlin-creds' certificates and entitlements, the key rows of
/// azlin-registry.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SignerId([u8; SignerId::LEN]);

impl SignerId {
    /// The number of bytes of an id.
    pub const LEN: usize = 48;

    /// The id with these bytes.
    pub const fn from_bytes(bytes: [u8; SignerId::LEN]) -> SignerId {
        SignerId(bytes)
    }

    /// The bytes of the id.
    pub const fn as_bytes(&self) -> &[u8; SignerId::LEN] {
        &self.0
    }
}

/// The first four bytes and `..`.
impl fmt::Debug for SignerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SignerId(")?;
        write_short(f, &self.0)?;
        f.write_str(")")
    }
}

/// The public key of a signer of documents: the suite and the public keys of all its algorithms.
/// Public data. A copy is cheap (the bytes are shared). `Debug` prints the suite and the id, no key.
///
/// The LENGTH is checked when the value is made. Whether the bytes are usable keys shows at the first
/// signature: a signature under bytes that are no key does not verify.
///
/// Caller: `KeyWindow`, azlin-creds' `Certificate::cred_pub`, the key rows of azlin-registry.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SignerPublic {
    id: SignerId,
    suite: SuiteId,
    keys: Arc<[u8]>,
}

impl SignerPublic {
    /// The key of these public keys under `suite`.
    ///
    /// # Errors
    ///
    /// [`BoundError::UnknownSuite`] for a suite no document may be signed under (an unknown one, a
    /// weaker one, one for root keys), [`BoundError::WrongLength`] for bytes that are not as long as
    /// the suite says.
    ///
    /// Caller: `SignerPublic::from_bytes`, the registry (the `sig_pub` column of a row).
    pub fn new(suite: SuiteId, keys: &[u8]) -> Result<SignerPublic, BoundError> {
        let unknown = BoundError::UnknownSuite {
            what: "SignerPublic",
            suite: suite.0,
        };
        if document_suite(suite).is_none() {
            return Err(unknown);
        }
        let want = sig_public_len(suite).map_err(|_| unknown)?;
        if keys.len() != want {
            return Err(BoundError::WrongLength {
                what: "SignerPublic",
                len: keys.len(),
                want,
            });
        }
        let digest = sha384_parts(&[SIGNER_ID_DOMAIN, &suite.0.to_be_bytes(), keys]);
        Ok(SignerPublic {
            id: SignerId(digest),
            suite,
            keys: Arc::from(keys),
        })
    }

    /// Reads [`SignerPublic::to_bytes`]: the suite (two bytes, big endian) and the public keys, and
    /// nothing after them.
    ///
    /// # Errors
    ///
    /// The refusals of [`SignerPublic::new`].
    ///
    /// Caller: azlin-creds (the credential key inside a certificate), the registry's snapshot.
    pub fn from_bytes(bytes: &[u8]) -> Result<SignerPublic, BoundError> {
        let Some((suite, keys)) = bytes.split_first_chunk::<SUITE_ID_LEN>() else {
            return Err(BoundError::WrongLength {
                what: "SignerPublic",
                len: bytes.len(),
                want: SUITE_ID_LEN,
            });
        };
        SignerPublic::new(SuiteId(u16::from_be_bytes(*suite)), keys)
    }

    /// The stored form: the suite (two bytes, big endian) and the public keys.
    ///
    /// Caller: azlin-creds (inside a certificate), the registry's rows.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(SUITE_ID_LEN.saturating_add(self.keys.len()));
        out.extend_from_slice(&self.suite.0.to_be_bytes());
        out.extend_from_slice(&self.keys);
        out
    }

    /// The name of this key.
    pub fn id(&self) -> SignerId {
        self.id
    }

    /// The suite of the key.
    pub fn suite(&self) -> SuiteId {
        self.suite
    }

    /// The public keys without the suite: the `sig_pub` column of a row.
    pub fn keys(&self) -> &[u8] {
        &self.keys
    }

    /// Whether `set` signs exactly these framed bytes (`signing_input(domain, message)`) with every
    /// algorithm of this key's suite. `verifier` is the scheme: production passes
    /// [`document_verifier`], a test that counts verifications passes its own.
    ///
    /// # Errors
    ///
    /// The verifier's refusal; a set of another suite is [`VerifyError::BadSignature`].
    ///
    /// Caller: azlin-creds (every document), [`crate::proof`].
    pub fn check(
        &self,
        verifier: &dyn SignatureVerifier,
        preimage: &[u8],
        set: &SignatureSet,
    ) -> Result<(), VerifyError> {
        if set.suite != self.suite {
            return Err(VerifyError::BadSignature);
        }
        verifier.verify(SigAlg::Set(self.suite), &self.keys, preimage, &set.bytes)
    }
}

/// The suite and the id: no byte of a key.
impl fmt::Debug for SignerPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SignerPublic(suite {}, {:?})", self.suite.0, self.id)
    }
}

/// The verifier of documents: every algorithm of the suite must verify, and only the suites the policy
/// for our own ends accepts are read.
///
/// Caller: azlin-creds' `verify_*` functions, [`crate::proof`].
pub fn document_verifier() -> SetVerifier {
    SetVerifier::new(Policy::strongest())
}

/// The signatures of one document: exactly one for each algorithm of its suite, in the suite's order,
/// and nothing beside them. Public data. A copy is cheap (the bytes are shared). `Debug` prints the
/// length only.
///
/// Because a set has ONE form, a document that is sent twice has the same bytes, and nobody can add a
/// record to a signed document or take one away.
///
/// Caller: every signed structure of azlin-creds, [`crate::proof`].
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SignatureSet {
    suite: SuiteId,
    bytes: Arc<[u8]>,
}

impl SignatureSet {
    /// The set of these bytes. Whether the signatures VERIFY is the question of
    /// [`SignerPublic::check`]; this asks whether they are all there.
    ///
    /// # Errors
    ///
    /// [`SetError::Malformed`] for bytes that are no signature set or have the signatures in another
    /// order, [`SetError::Suite`] for a suite no document may be signed under, [`SetError::Missing`]
    /// when an algorithm of the suite has no signature (one signature of two), [`SetError::Length`]
    /// when the set is longer or shorter than the suite says (a third signature, a cut one).
    ///
    /// Caller: the decoders of azlin-creds and azlin-wire.
    pub fn from_bytes(bytes: &[u8]) -> Result<SignatureSet, SetError> {
        let set = SigSet::from_bytes(bytes, &Policy::strongest().limits)
            .map_err(|_| SetError::Malformed)?;
        let suite = document_suite(set.suite).ok_or(SetError::Suite(set.suite.0))?;
        for component in suite.sig {
            let there = set
                .records
                .iter()
                .any(|record| record.alg == component.alg && record.ver == component.ver);
            if !there {
                return Err(SetError::Missing);
            }
        }
        let want = sigset_len(suite.id).map_err(|_| SetError::Suite(suite.id.0))?;
        if set.records.len() != suite.sig.len() || bytes.len() != want {
            return Err(SetError::Length {
                len: bytes.len(),
                want,
            });
        }
        let in_order = set
            .records
            .iter()
            .zip(suite.sig)
            .all(|(record, component)| record.alg == component.alg && record.ver == component.ver);
        if !in_order {
            return Err(SetError::Malformed);
        }
        Ok(SignatureSet {
            suite: suite.id,
            bytes: Arc::from(bytes),
        })
    }

    /// The bytes of the set: what a document carries.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The suite of the set.
    pub fn suite(&self) -> SuiteId {
        self.suite
    }
}

/// The suite and the length: no byte of a signature.
impl fmt::Debug for SignatureSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SignatureSet(suite {}, len {})",
            self.suite.0,
            self.bytes.len()
        )
    }
}

/// The random source of azlin-crypto over the [`Entropy`] seam. It keeps the seam's own error, so the
/// caller learns WHY there were no random bytes.
struct SeamRng<'a> {
    ent: &'a mut dyn Entropy,
    failure: Option<EntropyError>,
}

impl<'a> SeamRng<'a> {
    fn new(ent: &'a mut dyn Entropy) -> SeamRng<'a> {
        SeamRng { ent, failure: None }
    }

    /// What to tell the caller for a failure of azlin-crypto.
    fn explain(&self, error: &CryptoError) -> KeyFault {
        match (error, self.failure) {
            (CryptoError::Rng, Some(failure)) => KeyFault::Entropy(failure),
            _ => KeyFault::Refused,
        }
    }
}

impl Rng for SeamRng<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        self.ent.fill(out).map_err(|failure| {
            self.failure = Some(failure);
            RngError
        })
    }
}

/// The secret key of a signer of documents: the seeds of all algorithms of the suite, wiped when the
/// value drops, never printed.
///
/// It signs any bytes under any domain, so it stays inside the process that holds it. What the rest of
/// the code talks to is azlin-creds' `Signer`, which takes a typed document.
///
/// Caller: azlin-creds' `SeedSigner`, a device's own key (azlin-session), the voters of azlin-registry
/// (`keys/`).
pub struct DocumentKey {
    keys: SigningKeys,
    public: SignerPublic,
}

impl DocumentKey {
    fn of(keys: SigningKeys) -> Result<DocumentKey, KeyFault> {
        let public = SignerPublic::new(keys.suite(), &keys.verify_keys().to_bytes())
            .map_err(|_| KeyFault::BadSecret)?;
        Ok(DocumentKey { keys, public })
    }

    /// A new key under the strongest suite for ordinary records. The seeds come from the entropy seam;
    /// when it fails there is no key.
    ///
    /// # Errors
    ///
    /// [`KeyFault::Entropy`] when the random source fails.
    ///
    /// Caller: the rotation of the credential key, a new device.
    pub fn generate(ent: &mut dyn Entropy) -> Result<DocumentKey, KeyFault> {
        let mut rng = SeamRng::new(ent);
        match sig_keygen(new_key_suite(), &mut rng) {
            Ok((_, keys)) => DocumentKey::of(keys),
            Err(error) => Err(rng.explain(&error)),
        }
    }

    /// Reads [`DocumentKey::secret`] back.
    ///
    /// # Errors
    ///
    /// [`KeyFault::BadSecret`] for bytes that are not the seeds of a suite a document may be signed
    /// under.
    ///
    /// Caller: a voter that opened its sealed copy of a key.
    pub fn from_secret(secret: &[u8]) -> Result<DocumentKey, KeyFault> {
        let Some((suite, seeds)) = secret.split_first_chunk::<SUITE_ID_LEN>() else {
            return Err(KeyFault::BadSecret);
        };
        let suite = SuiteId(u16::from_be_bytes(*suite));
        if document_suite(suite).is_none() {
            return Err(KeyFault::BadSecret);
        }
        let keys = SigningKeys::from_bytes(suite, seeds).map_err(|_| KeyFault::BadSecret)?;
        DocumentKey::of(keys)
    }

    /// The suite (two bytes, big endian) and the seeds, in a buffer that is wiped when it drops. It
    /// leaves memory only sealed.
    ///
    /// Caller: the voters of azlin-registry (they seal it to each voter).
    pub fn secret(&self) -> Zeroizing<Vec<u8>> {
        let seeds = self.keys.to_bytes();
        // The room is set aside first: a buffer that grew would leave a copy behind that nobody wipes.
        let room = SUITE_ID_LEN.saturating_add(seeds.len());
        let mut out = Zeroizing::new(Vec::with_capacity(room));
        out.extend_from_slice(&self.public.suite.0.to_be_bytes());
        out.extend_from_slice(&seeds);
        out
    }

    /// The public half.
    pub fn public(&self) -> &SignerPublic {
        &self.public
    }

    /// The signature set of `message` under `domain`. The post-quantum signature takes fresh random
    /// bytes, so two signatures of one message differ and both verify.
    ///
    /// # Errors
    ///
    /// [`KeyFault::BadDomain`] for a domain that is not well formed, [`KeyFault::Entropy`] when the
    /// random source fails, [`KeyFault::Refused`] when azlin-crypto refuses.
    ///
    /// Caller: azlin-creds' `SeedSigner`, [`crate::proof`].
    pub fn sign(
        &self,
        domain: &Domain,
        message: &[u8],
        ent: &mut dyn Entropy,
    ) -> Result<SignatureSet, KeyFault> {
        if !domain.is_wellformed() {
            return Err(KeyFault::BadDomain);
        }
        let mut rng = SeamRng::new(ent);
        let preimage = signing_input(domain, message);
        match sign_set(&Policy::strongest(), &self.keys, &preimage, &mut rng) {
            Ok(bytes) => SignatureSet::from_bytes(&bytes).map_err(|_| KeyFault::Refused),
            Err(error) => Err(rng.explain(&error)),
        }
    }
}

/// Prints `DocumentKey(<redacted>)`: neither the seeds nor the public key.
impl fmt::Debug for DocumentKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DocumentKey(<redacted>)")
    }
}
