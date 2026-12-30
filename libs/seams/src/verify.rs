//! The signature verifier seam: `SignatureVerifier`, the strict Ed25519 verifier, and a test
//! double (planning/architecture.md section 2.5 "Signed structures, each with its own domain
//! string", section 5.9 "every entry is signed by a device whose role allows it", section 12 E4;
//! build unit S17, lane W1-S17a).
//!
//! THE PREIMAGE IS ALREADY FRAMED (COMMON-W1R R4, ARCH29 9.13 decision 2): the `preimage` every
//! method takes is `azlin_keys::sign::signing_input(domain, bytes)`, that is `domain || 0x00 ||
//! bytes`, built by the CALLER. The verifier checks the signature over those bytes exactly as they
//! are and never frames, so a structure is never framed twice and no verifier can be talked into
//! another domain.
//!
//! - [`Ed25519Verifier`] is `azlin_keys::sign::verify_preimage` (strict verification: canonical `S`,
//!   no small-order `R` or key) with the failure told apart: a key that is no usable curve point
//!   is [`VerifyError::BadKey`], a signature of the wrong length is [`VerifyError::Malformed`],
//!   and a signature that does not verify is [`VerifyError::BadSignature`]. Whether it verifies
//!   is decided by `azlin-keys` alone.
//! - [`SetVerifier`] checks a signature SET of azlin-crypto (`SigAlg::Set(suite)`): every component
//!   of the suite must verify, so a suite 3 signature is Ed25519 and ML-DSA-87 together. The key is
//!   the bundle of the suite's public keys and the signature is the binary form of the set, so no
//!   length is fixed here: both come from the suite. [`sign_set`] makes such a signature.
//! - A signature algorithm this crate cannot check is `Unsupported(alg)`, never a pass: a bare
//!   ML-DSA (`MlDsa65`, a post-quantum signature is never accepted alone) and ECDSA P-256
//!   (`EcdsaP256`, WebAuthn is S17d) fail closed. A chain that requires one of them fails closed
//!   too (DRIFT 3 of the brief).
//! - [`FakeScheme`] is a keyed-hash "signature" for tests: it verifies only what
//!   `FakeScheme::sign` made for the same key and preimage. It is NOT a signature scheme and
//!   anybody can forge it: it never appears in a production composition.
//! - [`FakeSets`] is the same for signature sets: the tests of a log whose keys are bundles of suite 3 sign
//!   with it, because a real set takes a hundred times as long.

use azlin_keys::sign::verify_preimage;
use azlin_keys::{KeyId, Signature, VerifyKey};
use azul_crypto::compat::{ed25519_public_check, Ed25519Public};
use azul_crypto::ct::ct_eq;
use azul_crypto::kdf::Blake3Derive;
use azul_crypto::policy::Policy;
use azul_crypto::sig::{self, sigset_len_max, SigSet, SigningKeys, Verdict, VerifyKeys};
use azul_crypto::{CryptoError, Rng, SuiteId};

/// The signature algorithms the engine's formats name.
///
/// Implements planning/architecture.md section 5.9 (`sig` Ed25519, `pq_sig` ML-DSA, `webauthn`
/// passkey assertions, which are ECDSA P-256 in practice).
///
/// Caller: every `SignatureVerifier` call (S17c entries, S16a records, S17d assertions, azlin-chain
/// restore records).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SigAlg {
    /// Ed25519 (RFC 8032), checked with `verify_strict`.
    Ed25519,
    /// A bare ML-DSA-65 signature: `Unsupported` here, on purpose. A post-quantum signature is
    /// only ever checked as one component of a signature set ([`SigAlg::Set`]), never alone.
    MlDsa65,
    /// ECDSA over P-256: the passkey assertions of S17d, so it is `Unsupported` here.
    EcdsaP256,
    /// A signature set of azlin-crypto under this suite (suite 3 is Ed25519 and ML-DSA-87). The
    /// public key is the bundle of the suite's public keys, the signature is the binary set. Only
    /// [`SetVerifier`] checks it.
    Set(SuiteId),
}

/// Why a signature is not accepted. One small `Copy` enum, no data that could carry a secret.
///
/// Implements planning/architecture.md section 5.9 ("a bad signature" is a reason the group gives).
///
/// Caller: every `SignatureVerifier` implementation and its callers (azlin-chain `HeadVerifier`,
/// S17c `Refusal::BadSignature`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum VerifyError {
    /// The signature does not verify: a wrong message, key, domain or signature, or a
    /// non-canonical signature.
    #[error("the signature does not verify")]
    BadSignature,
    /// The public key is unusable: of the wrong length, no curve point, or of small order.
    #[error("the public key is unusable")]
    BadKey,
    /// The signature has the wrong shape (for Ed25519: not exactly 64 bytes).
    #[error("the signature has the wrong shape")]
    Malformed,
    /// The algorithm cannot be checked here: a refusal, never a pass.
    #[error("the signature algorithm {0:?} is not supported here")]
    Unsupported(SigAlg),
}

/// The seam through which the pure crates check a signature: algorithm, public key, the framed
/// preimage and the signature bytes. See the module for the framing rule.
///
/// Implements planning/architecture.md section 2.5 and section 5.9.
///
/// Seam: S17c (`verify_signatures`), S16a (`AppendLog::append`), S16f (`WriterProof`), S45c, the
/// restore and head verifiers of azlin-chain; production passes [`Ed25519Verifier`], tests pass
/// [`FakeScheme`] or the real one.
pub trait SignatureVerifier {
    /// `Ok(())` when `sig` is a valid signature of `preimage` under `public_key` with `alg`;
    /// otherwise why not. `preimage` is the framed bytes (`signing_input`), checked as they are.
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError>;
}

/// The strict Ed25519 verifier: a thin wrapper over `azlin_keys::sign::verify_preimage`.
///
/// Implements planning/architecture.md section 2.5 and section 5.9 (every entry is signed by a
/// device whose role allows it).
///
/// Caller: the production compositions of S17c, S16a and azlin-chain's verifiers (through the
/// glue units CHAIN-GLUE and TEAMLOG-APPLY).
#[derive(Clone, Copy, Debug, Default)]
pub struct Ed25519Verifier;

impl Ed25519Verifier {
    /// Why a signature that `verify_preimage` refused was refused: an unusable key is `BadKey`
    /// (decided by the curve library's own parsing and its small-order test, only to NAME the
    /// refusal), anything else is `BadSignature`.
    fn refusal(key: &[u8; 32]) -> VerifyError {
        match ed25519_public_check(key) {
            Ed25519Public::Usable => VerifyError::BadSignature,
            Ed25519Public::SmallOrder | Ed25519Public::NotAPoint => VerifyError::BadKey,
        }
    }
}

impl SignatureVerifier for Ed25519Verifier {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        if alg != SigAlg::Ed25519 && !mutant!("seams_verifier_any_alg") {
            return Err(VerifyError::Unsupported(alg));
        }
        let key = <[u8; 32]>::try_from(public_key).map_err(|_| VerifyError::BadKey)?;
        let sig = <[u8; 64]>::try_from(sig).map_err(|_| VerifyError::Malformed)?;
        match verify_preimage(
            preimage,
            &VerifyKey::from_bytes(key),
            &Signature::from_bytes(sig),
        ) {
            Ok(()) => Ok(()),
            Err(_) => Err(Ed25519Verifier::refusal(&key)),
        }
    }
}

/// The context of the fake scheme's keyed hash: a string no production hash uses.
const FAKE_CONTEXT: &str = "azlin-seams fake scheme v1 (tests only, forgeable by anyone)";

/// The length of a fake signature.
const FAKE_SIG_LEN: usize = 32;

/// A keyed hash of `(key, preimage)`, length-framed.
fn fake_tag(key: &[u8], preimage: &[u8]) -> [u8; FAKE_SIG_LEN] {
    let mut hasher = Blake3Derive::new(FAKE_CONTEXT);
    if !mutant!("seams_fake_scheme_ignores_key") {
        hasher.update(&(key.len() as u64).to_le_bytes());
        hasher.update(key);
    }
    hasher.update(&(preimage.len() as u64).to_le_bytes());
    hasher.update(preimage);
    *hasher.finish()
}

/// A test double of the signature scheme: `FakeScheme::sign(key_id, preimage)` makes a 32-byte tag
/// and the verifier accepts exactly the tags it made, for the same key and preimage. The "public
/// key" of a fake key is the bytes of its `KeyId` ([`FakeScheme::public_key`]). It poses as
/// `SigAlg::Ed25519` and answers `Unsupported` for the other algorithms, like the real verifier.
///
/// It is NOT a signature scheme: the "signing key" is the public key, so anybody can forge a
/// signature. It exists so that the tests of the chain, the sync guard and the team log can sign
/// and tamper without real keys, and it must never be wired into a production composition.
///
/// Implements planning/architecture.md section 5.9 (signed heads and entries, tested without
/// key material) and section 12 E4 (restore announcements are tested with a fake map key and a
/// fake group key).
///
/// Caller: the tests of azlin-chain, S17c, S16a, S47a and S47c (a test double: no production
/// caller).
#[derive(Clone, Copy, Debug, Default)]
pub struct FakeScheme;

impl FakeScheme {
    /// The length of a fake signature, in bytes.
    pub const SIG_LEN: usize = FAKE_SIG_LEN;

    /// The fake "public key" of a key id: the id's own bytes.
    pub fn public_key(key_id: &KeyId) -> [u8; 32] {
        *key_id.as_bytes()
    }

    /// The fake signature of `preimage` by the key `key_id`.
    pub fn sign(key_id: &KeyId, preimage: &[u8]) -> Vec<u8> {
        fake_tag(key_id.as_bytes(), preimage).to_vec()
    }
}

impl SignatureVerifier for FakeScheme {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        if alg != SigAlg::Ed25519 {
            return Err(VerifyError::Unsupported(alg));
        }
        if public_key.len() != KeyId::LEN {
            return Err(VerifyError::BadKey);
        }
        let tag = <[u8; FAKE_SIG_LEN]>::try_from(sig).map_err(|_| VerifyError::Malformed)?;
        if ct_eq(&fake_tag(public_key, preimage), &tag) {
            Ok(())
        } else {
            Err(VerifyError::BadSignature)
        }
    }
}

/// A test double of signature sets: `FakeSets::sign(public_key, preimage)` makes a 32-byte tag, and the verifier
/// accepts exactly the tags it made, for the same bundle of public keys and the same preimage. It poses as
/// `SigAlg::Set` of every suite and answers `Unsupported` for a single algorithm, like [`SetVerifier`]. So an
/// entry that the code under test checks with an Ed25519 key alone is refused here.
///
/// It is NOT a signature scheme, exactly as [`FakeScheme`].
///
/// Implements planning/architecture.md section 5.9 (every entry is signed by a device, with a signature of the
/// strongest suite).
///
/// Caller: the tests of the logs (azlin-teamlog, azlin-escalate-e1); no production caller.
#[derive(Clone, Copy, Debug, Default)]
pub struct FakeSets;

impl FakeSets {
    /// The fake signature set of `preimage` by whoever has the bundle `public_key`.
    pub fn sign(public_key: &[u8], preimage: &[u8]) -> Vec<u8> {
        fake_tag(public_key, preimage).to_vec()
    }
}

impl SignatureVerifier for FakeSets {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        match alg {
            SigAlg::Set(_) => {}
            SigAlg::Ed25519 | SigAlg::MlDsa65 | SigAlg::EcdsaP256 => {
                return Err(VerifyError::Unsupported(alg));
            }
        }
        let tag = <[u8; FAKE_SIG_LEN]>::try_from(sig).map_err(|_| VerifyError::Malformed)?;
        if ct_eq(&fake_tag(public_key, preimage), &tag) {
            Ok(())
        } else {
            Err(VerifyError::BadSignature)
        }
    }
}

/// The domain string a signature set of the seam is signed under. The preimage the seam takes is
/// already framed with the structure's own domain; this one only names the seam, so a set made
/// for another use of azlin-crypto never verifies here.
///
/// Implements planning/architecture.md section 2.5 (signed structures, each with its own domain
/// string).
///
/// Caller: `sign_set` and `SetVerifier`, and any test that signs a set by hand.
pub const SET_DOMAIN: &str = "azlin-seams signature set v1";

/// The verifier of signature sets: `SigAlg::Set(suite)` with the bundle of the suite's public keys
/// as the key and the binary set of azlin-crypto as the signature. Every component of the suite
/// must verify. The suite must be one the policy accepts, so a policy that reads old data also
/// reads suite 1 and one that does not refuses it.
///
/// Nothing here has a fixed length: the key and the signature are as long as the suite says, and
/// the caps are those of the policy's limits. Another algorithm answers `Unsupported`.
///
/// Implements planning/architecture.md section 2.5 (signed structures, each with its own domain
/// string) and section 5.9 (every entry is signed by a device whose role allows it, with a
/// signature of the strongest suite).
///
/// Caller: the production compositions of S17c, S16a and the verifiers of azlin-chain once a device
/// key is a bundle (WP-keys, WP-tokens); `Ed25519Verifier` stays for the keys of today.
#[derive(Clone, Debug)]
pub struct SetVerifier {
    policy: Policy,
}

impl SetVerifier {
    /// A verifier that judges sets under `policy`. The clock of the policy decides which peer rules
    /// are active, so a caller builds it per operation.
    pub fn new(policy: Policy) -> SetVerifier {
        SetVerifier { policy }
    }

    /// The reason a set is not verified, in the words of the seam: a set that is cut, empty or
    /// too long is `Malformed`, a suite or a component this build does not check is `Unsupported`
    /// and anything else is `BadSignature`.
    fn refusal(alg: SigAlg, reason: sig::Reason) -> VerifyError {
        match reason {
            sig::Reason::NoSignature | sig::Reason::MissingComponent | sig::Reason::TooLarge => {
                VerifyError::Malformed
            }
            sig::Reason::UnknownSuite | sig::Reason::NotAccepted | sig::Reason::NoVerifier => {
                VerifyError::Unsupported(alg)
            }
            sig::Reason::UnknownKey | sig::Reason::BadSignature => VerifyError::BadSignature,
        }
    }
}

impl SignatureVerifier for SetVerifier {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        let SigAlg::Set(suite) = alg else {
            return Err(VerifyError::Unsupported(alg));
        };
        let keys = VerifyKeys::from_bytes(suite, public_key).map_err(|_| VerifyError::BadKey)?;
        let set =
            SigSet::from_bytes(sig, &self.policy.limits).map_err(|_| VerifyError::Malformed)?;
        if set.suite != suite {
            return Err(VerifyError::Malformed);
        }
        match sig::verify(&self.policy, &keys, SET_DOMAIN, preimage, &set) {
            Verdict::Verified(_) => Ok(()),
            Verdict::Unverified(failure) => Err(SetVerifier::refusal(alg, failure.reason)),
        }
    }
}

/// Signs the framed `preimage` with every component of `keys` and returns the binary set that
/// [`SetVerifier`] checks. The suite must be one the policy may produce.
///
/// # Errors
///
/// The refusal of azlin-crypto: a suite the policy does not produce, or a message over its limits.
///
/// Implements planning/architecture.md section 2.5 and section 5.9 (the signer of a structure
/// signs the framed preimage).
///
/// Caller: the signing side of S17c, S16a and the tests of azlin-chain, azlin-sync and
/// azlin-teamlog once a device key is a bundle.
pub fn sign_set(
    policy: &Policy,
    keys: &SigningKeys,
    preimage: &[u8],
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, CryptoError> {
    sig::sign(policy, keys, SET_DOMAIN, preimage, rng).map(|set| set.to_bytes())
}

/// The step a signature cap is rounded up to: 4 KiB.
const SIG_CAP_STEP: usize = 4096;

/// The longest signature an entry of a chain may carry, in bytes: the longest binary signature set
/// of a suite that ordinary records use (`sigset_len_max` of azlin-crypto, 4,765 today for Ed25519
/// with ML-DSA-87), rounded up to a multiple of 4 KiB. It is 8,192 today.
///
/// The number comes from the registry, so a suite that grows or a new one raises it and no chain
/// keeps a constant of its own. A signature over the cap is refused with a diagnostic, never
/// stored. A set of a suite for roots only is longer and is no entry signature.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up
/// front) and section 5.9 (`sig`, `pq_sig`).
///
/// Caller: the shape check of azlin-teamlog (`verify_signatures`) and of azlin-spaces
/// (`verify_entry`), and the tests of azlin-sync.
pub fn max_sig_len() -> usize {
    sigset_len_max()
        .checked_next_multiple_of(SIG_CAP_STEP)
        .unwrap_or(usize::MAX)
}
