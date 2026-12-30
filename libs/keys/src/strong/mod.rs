//! The strong lane: envelopes and signatures of the strong suite (planning/architecture.md section
//! 5.5 "Envelope v2"; crypto audit 2026-12-09, rows CRYPTO-30 to 34 and 13b).
//!
//! The envelopes of algorithm 1 and 2 (`envelope`) stay readable for as long as a file holds one,
//! and they stay what the existing stored bytes and tests pin. They are the suite-1 and suite-2
//! reading. New writes use this module instead.
//!
//! A [`StrongEnvelope`] is three parts:
//!
//! * the sealed body, an `AZX` envelope of azlin-crypto (`seal::seal_to`) under suite 3 (P-384 and
//!   ML-KEM-1024, XChaCha20-Poly1305). The context of the key is bound into it;
//! * the signer, a device id;
//! * a signature set of suite 3 (Ed25519 and ML-DSA-87) over `signer || context || sealed body`,
//!   under the domain `azlin-strong-envelope-v1`.
//!
//! The keys come from the seeds a member already has (`KeyBundle`), so no new secret is stored:
//! the Ed25519 key of the strong signer IS the key of the classic signer, the ML-DSA-87 seed and
//! the KEM seed are derived from the old seeds under their own contexts. A strong public key
//! ([`StrongPublic`], 4,291 bytes) is what a registry has to carry beside the old columns.
//!
//! Nothing here names a primitive crate. A weaker suite is written only through
//! [`wrap_for_peer`], for a named peer with an active rule of the policy (visible, logged and
//! expiring). The suites a reader accepts are the policy's list: an unknown suite is an error.
//!
//! Sizes with a 32-byte plaintext: the sealed body is 1,765 bytes, the signature set 4,765 bytes,
//! the whole envelope about 6,600 bytes. The classic envelope of algorithm 1 is a few hundred.
//!
//! Caller: INT-S15-1 (every new wrap of a member, group or space key), S15c1 (through
//! `to_plaintext` of the keys), the upgrade of an old envelope on first unlock ([`upgrade`]).

use core::fmt;

use azul_crypto::error::{CryptoError, RngError};
use azul_crypto::header::Header as AzxHeader;
use azul_crypto::kdf::{blake3_derive_key, Blake3Derive};
use azul_crypto::kem::{kem_keygen_from_seed, kem_public_len, KemPublic, KemSecret};
use azul_crypto::limits::cap;
use azul_crypto::policy::{Policy, RuleUse};
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::Rng;
use azul_crypto::seal;
use azul_crypto::sig::{self, sig_public_len, Reason, SigSet, SigningKeys, Verdict, VerifyKeys};
use azul_crypto::{KeyId as AzxKeyId, SuiteId};
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use zeroize::Zeroizing;

use crate::envelope::{open as open_classic, Envelope, OpenError, RecipientSecret, MAX_CTX_LEN};
use crate::error::{DirectoryError, EntropyError};
use crate::ids::{DeviceId, Epoch, SpaceId};
use crate::member::{KeyBundle, KeyError, LinkFault};
use crate::recovery::RecoveryError;
use crate::seam::Entropy;
use crate::secret::Secret;
use crate::sign::{DeviceDirectory, SignKeypair, VerifyAt};
use crate::space::{check_link_pair, dedup_is_consistent, SpaceKey, CHAIN_MAX};

/// Which key an envelope holds. It is signed with the envelope and bound to what is sealed.
pub use crate::envelope::{Ctx, CtxKind};

pub mod check;
pub mod hierarchy;
pub mod person;
pub mod recovery;
pub mod texts;

/// The suite of the strong lane: P-384 and ML-KEM-1024 to seal, Ed25519 and ML-DSA-87 to sign.
///
/// Caller: every function of this module, the tests, a registry that stores a [`StrongPublic`].
pub const STRONG_SUITE: SuiteId = SUITE_STRONG_1024;

/// The signature domain of a strong envelope.
///
/// Caller: `wrap`, `open`.
pub const STRONG_ENVELOPE_DOMAIN: &str = "azlin-strong-envelope-v1";

/// The KDF context of the KEM seed of a member: over the X25519 secret and the ML-KEM seed.
const KEM_SEED_CONTEXT: &str = "azlin 2026-12 strong kem seed v1";

/// The KDF context of the ML-DSA-87 seed: over the Ed25519 seed.
const SIGN_SEED_CONTEXT: &str = "azlin 2026-12 strong ml-dsa seed v1";

/// The first four bytes of an encoded strong envelope.
const MAGIC: [u8; 4] = *b"AZLS";

/// The layout version of an encoded strong envelope.
const FMT_VER: u8 = 1;

/// What goes wrong in the strong lane.
///
/// Caller: every function of this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StrongError {
    /// azlin-crypto refused: an unknown suite, a policy that does not allow the suite, a key that
    /// is not valid, a cap, a bad tag.
    Crypto(CryptoError),
    /// The entropy seam failed. Nothing is produced without entropy.
    Entropy(EntropyError),
    /// The bytes are not a strong envelope or a strong public key (the field says where).
    Malformed(&'static str),
    /// The envelope is for another context than the caller expects. Checked before anything else.
    CtxMismatch,
    /// Another device signed the envelope than the one that signed the entry beside it.
    OtherSigner,
    /// The envelope is wrapped to another key than the one that the row names.
    OtherRecipient,
    /// The device directory refused: an unknown signer, a key not active yet, a revoked key, a
    /// directory that cannot answer.
    Directory(DirectoryError),
    /// The signature set did not verify, and why.
    Unverified(Reason),
    /// The old envelope of an upgrade could not be opened.
    Classic(OpenError),
    /// A key of the space hierarchy refused: another space, an epoch that is not the next, a walk
    /// that is too long, an `upto` above the newest epoch.
    Key(KeyError),
    /// A chain link of this epoch is missing, doubled, holds no space key or does not fit a
    /// rotation.
    ChainLink {
        /// The epoch of the link (the older one).
        epoch: Epoch,
        /// What is wrong with it.
        fault: LinkFault,
    },
    /// The recovery code or a share of it refused: a bad text, a split that cannot be made, a
    /// share that does not fit the others.
    Code(RecoveryError),
    /// The ways back refused: a set that is none, or a change that leaves one out.
    Ways(recovery::WaysError),
    /// A chain link of this epoch did not open, and why.
    ChainOpen {
        /// The epoch of the link (the older one).
        epoch: Epoch,
        /// The error of the open.
        because: Box<StrongError>,
    },
}

impl fmt::Display for StrongError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StrongError::Crypto(e) => write!(f, "{e}"),
            StrongError::Entropy(e) => write!(f, "{e}"),
            StrongError::Malformed(field) => write!(f, "the strong envelope is malformed: {field}"),
            StrongError::CtxMismatch => f.write_str("the envelope is for another context"),
            StrongError::OtherSigner => f.write_str("another device signed the envelope"),
            StrongError::OtherRecipient => f.write_str("the envelope is wrapped to another key"),
            StrongError::Directory(e) => write!(f, "{e}"),
            StrongError::Unverified(reason) => write!(f, "the signature set did not verify: {reason:?}"),
            StrongError::Classic(e) => write!(f, "the old envelope did not open: {e}"),
            StrongError::Key(e) => write!(f, "{e}"),
            StrongError::ChainLink { epoch, fault } => write!(f, "the chain link of epoch {}: {fault}", epoch.get()),
            StrongError::Code(e) => write!(f, "{e}"),
            StrongError::Ways(e) => write!(f, "{e}"),
            StrongError::ChainOpen { epoch, because } => write!(f, "the chain link of epoch {} did not open: {because}", epoch.get()),
        }
    }
}

impl std::error::Error for StrongError {}

impl From<CryptoError> for StrongError {
    fn from(error: CryptoError) -> StrongError {
        StrongError::Crypto(error)
    }
}

/// The randomness seam of azlin-crypto over the entropy seam of this crate. It keeps the error of
/// the seam, so the caller sees `Entropy(Os)` and not a bare "random source failed".
struct EntropyRng<'a> {
    ent: &'a mut dyn Entropy,
    failure: Option<EntropyError>,
}

impl<'a> EntropyRng<'a> {
    fn new(ent: &'a mut dyn Entropy) -> EntropyRng<'a> {
        EntropyRng { ent, failure: None }
    }

    /// The error to report for `error`: the seam's own when the seam failed.
    fn explain(&self, error: CryptoError) -> StrongError {
        match (error, self.failure) {
            (CryptoError::Rng, Some(failure)) => StrongError::Entropy(failure),
            (other, _) => StrongError::Crypto(other),
        }
    }
}

impl Rng for EntropyRng<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        match self.ent.fill(out) {
            Ok(()) => Ok(()),
            Err(failure) => {
                self.failure = Some(failure);
                Err(RngError)
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------------------------

/// The KEM key pair of suite 3 that the seeds of a recipient name: the X25519 secret and, when
/// the recipient has one, the 64-byte ML-KEM seed. The same seeds give the same pair on every
/// machine. A group key has no ML-KEM seed, a member key has.
///
/// Caller: `StrongKeys::from_bundle`, INT-S15-1 (a group's strong key).
pub fn kem_of(me: &RecipientSecret) -> Result<(KemPublic, KemSecret), StrongError> {
    let mut derive = Blake3Derive::new(KEM_SEED_CONTEXT);
    derive.update(me.kx().expose());
    if let Some(pq) = me.pq_seed_bytes() {
        derive.update(pq.expose());
    }
    let seed = derive.finish();
    kem_keygen_from_seed(STRONG_SUITE, &seed).map_err(StrongError::Crypto)
}

/// The signing keys of suite 3 that an Ed25519 key names: the Ed25519 half IS the classic key, so
/// its public key and its id stay what the directory already holds. The ML-DSA-87 seed is derived
/// from the Ed25519 seed.
///
/// Caller: `StrongKeys::from_bundle`.
pub fn sign_of(key: &SignKeypair) -> Result<SigningKeys, StrongError> {
    let seed = key.seed();
    let post_quantum = blake3_derive_key(SIGN_SEED_CONTEXT, seed.expose());
    let mut bytes = Zeroizing::new(Vec::with_capacity(64));
    bytes.extend_from_slice(seed.expose());
    bytes.extend_from_slice(&*post_quantum);
    SigningKeys::from_bytes(STRONG_SUITE, &bytes).map_err(StrongError::Crypto)
}

/// The public keys a registry carries for the strong lane: the KEM public key and the signature
/// public keys of suite 3.
///
/// Caller: INT-S15-1 (the registry column that holds it), `wrap` (the recipient's side).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrongPublic {
    /// What an envelope is sealed to.
    pub kem: KemPublic,
    /// What a signature set is verified with.
    pub verify: VerifyKeys,
}

impl StrongPublic {
    /// The bytes a registry stores: the suite (two bytes, big endian), the KEM bundle, the
    /// signature bundle. The sizes come from the suite.
    ///
    /// Caller: INT-S15-1.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 + self.kem.bytes.len() + 2624);
        out.extend_from_slice(&STRONG_SUITE.0.to_be_bytes());
        out.extend_from_slice(&self.kem.bytes);
        out.extend_from_slice(&self.verify.to_bytes());
        out
    }

    /// Reads [`StrongPublic::to_bytes`]. The suite must be the strong one; the keys are checked
    /// (a point on the curve, a canonical ML-KEM key).
    ///
    /// Caller: INT-S15-1.
    pub fn from_bytes(bytes: &[u8]) -> Result<StrongPublic, StrongError> {
        let mut reader = Reader::new(bytes);
        let suite = reader.u16("strong-public-suite")?;
        if suite != STRONG_SUITE.0 {
            return Err(StrongError::Crypto(CryptoError::UnknownSuite(suite)));
        }
        let kem_len = kem_public_len(STRONG_SUITE)?;
        let sig_len = sig_public_len(STRONG_SUITE)?;
        let kem = KemPublic { suite: STRONG_SUITE, bytes: reader.take(kem_len, "strong-public-kem")?.to_vec() };
        let verify = VerifyKeys::from_bytes(STRONG_SUITE, reader.take(sig_len, "strong-public-sig")?)?;
        reader.finish("strong-public-trailing")?;
        kem.validate()?;
        Ok(StrongPublic { kem, verify })
    }
}

/// The secret keys of one member or device under suite 3. Wiped on drop, never printed. They are
/// made from the seeds the member already holds; nothing new is stored.
///
/// Caller: INT-S15-1 (the unlocked keys of a member), `open`, `wrap`.
pub struct StrongKeys {
    kem: KemSecret,
    sign: SigningKeys,
}

impl StrongKeys {
    /// The strong keys of a member key bundle.
    ///
    /// Caller: INT-S15-1.
    pub fn from_bundle(bundle: &KeyBundle) -> Result<StrongKeys, StrongError> {
        let (_, kem) = kem_of(&bundle.recipient_secret())?;
        let sign = sign_of(&bundle.signer())?;
        Ok(StrongKeys { kem, sign })
    }

    /// The strong keys of these seeds: the signing seed, the X25519 secret and the ML-KEM seed.
    ///
    /// Caller: INT-S15-1, the tests.
    pub fn from_seeds(sign: &Secret<32>, kx: &Secret<32>, pq: Option<&Secret<64>>) -> Result<StrongKeys, StrongError> {
        let (_, kem) = kem_of(&RecipientSecret::new(kx, pq))?;
        let sign = sign_of(&SignKeypair::from_seed(sign))?;
        Ok(StrongKeys { kem, sign })
    }

    /// The KEM secret, for a caller that opens with it alone.
    ///
    /// Caller: INT-S15-1.
    pub fn kem_secret(&self) -> &KemSecret {
        &self.kem
    }

    /// The public keys that belong to these secrets.
    ///
    /// Caller: INT-S15-1 (what a device publishes).
    pub fn public(&self) -> Result<StrongPublic, StrongError> {
        Ok(StrongPublic { kem: self.kem.public()?, verify: self.sign.verify_keys() })
    }
}

impl fmt::Debug for StrongKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StrongKeys(***)")
    }
}

// ---------------------------------------------------------------------------------------------
// The directory seam
// ---------------------------------------------------------------------------------------------

/// The seam through which a verifier finds the strong public keys of a device ("which signature
/// keys were valid for `device` at `at`"). There is no default: every refusal of the directory
/// stops the verification with its own error.
///
/// Seam: the registry (S9) and the team log (S17) answer it; `open` calls it.
pub trait StrongDirectory {
    /// The signature keys of `device` at `at`.
    fn verify_keys(&self, device: &DeviceId, at: VerifyAt) -> Result<VerifyKeys, DirectoryError>;
}

/// A [`StrongDirectory`] a test fills by hand: a device is active, revoked or absent, and the
/// whole directory can be switched off.
///
/// Under the feature `test-support`.
///
/// Seam: tests of every lane that opens a strong envelope.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, Default)]
pub struct MapStrongDirectory {
    entries: BTreeMap<DeviceId, (VerifyKeys, bool)>,
    unavailable: bool,
}

#[cfg(any(test, feature = "test-support"))]
impl MapStrongDirectory {
    /// An empty directory.
    pub fn new() -> MapStrongDirectory {
        MapStrongDirectory::default()
    }

    /// Adds a device whose keys are valid at every time and position.
    pub fn insert_active(&mut self, device: DeviceId, keys: VerifyKeys) {
        self.entries.insert(device, (keys, false));
    }

    /// Marks a device as revoked (at every point asked about).
    pub fn revoke(&mut self, device: &DeviceId) {
        if let Some(entry) = self.entries.get_mut(device) {
            entry.1 = true;
        }
    }

    /// While `unavailable` is true every question is answered `Unavailable`.
    pub fn set_unavailable(&mut self, unavailable: bool) {
        self.unavailable = unavailable;
    }
}

#[cfg(any(test, feature = "test-support"))]
impl StrongDirectory for MapStrongDirectory {
    fn verify_keys(&self, device: &DeviceId, _at: VerifyAt) -> Result<VerifyKeys, DirectoryError> {
        if self.unavailable {
            return Err(DirectoryError::Unavailable);
        }
        match self.entries.get(device) {
            None => Err(DirectoryError::Unknown),
            Some((_, true)) => Err(DirectoryError::Revoked),
            Some((keys, false)) => Ok(keys.clone()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The envelope
// ---------------------------------------------------------------------------------------------

/// Where a wrap goes: the recipient's KEM key and the context the key is bound to.
///
/// Caller: `wrap`, `wrap_for_peer`, `upgrade`.
#[derive(Clone, Copy, Debug)]
pub struct Target<'a> {
    /// The recipient's KEM public key.
    pub to: &'a KemPublic,
    /// The context of the key (`space/<id>/<epoch>` and so on).
    pub ctx: &'a Ctx,
}

/// Who signs a wrap: the device and its strong keys.
///
/// Caller: `wrap`, `wrap_for_peer`, `upgrade`.
#[derive(Clone, Copy, Debug)]
pub struct Signer<'a> {
    /// The signing device.
    pub device: &'a DeviceId,
    /// Its strong keys.
    pub keys: &'a StrongKeys,
}

/// A sealed and signed message of the strong lane.
///
/// Caller: INT-S15-1 (what a registry row, a team log entry or a chain link carries).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrongEnvelope {
    signer: DeviceId,
    ctx: Ctx,
    sealed: Vec<u8>,
    sigs: SigSet,
}

/// The bytes a signature set covers: the signer, the context and the sealed body, each framed.
fn signed_message(signer: &DeviceId, ctx: &Ctx, sealed: &[u8]) -> Vec<u8> {
    let text = ctx.as_str().as_bytes();
    let mut out = Vec::with_capacity(16 + 2 + text.len() + sealed.len());
    out.extend_from_slice(signer.as_bytes());
    out.extend_from_slice(&u16::try_from(text.len()).unwrap_or(u16::MAX).to_be_bytes());
    out.extend_from_slice(text);
    out.extend_from_slice(sealed);
    out
}

impl StrongEnvelope {
    /// The signing device.
    ///
    /// Caller: INT-S15-1 (which key to ask the directory for).
    pub fn signer(&self) -> &DeviceId {
        &self.signer
    }

    /// The context the key is bound to.
    ///
    /// Caller: INT-S15-1.
    pub fn ctx(&self) -> &Ctx {
        &self.ctx
    }

    /// The header of the sealed body: the suite and the key id of the recipient.
    ///
    /// Caller: INT-S15-1 (which key to try, which suite a dashboard lists).
    pub fn header(&self) -> Result<AzxHeader, StrongError> {
        seal::peek(&self.sealed).map_err(StrongError::Crypto)
    }

    /// The key id of the recipient's KEM bundle.
    ///
    /// Caller: INT-S15-1.
    pub fn rcpt(&self) -> Result<AzxKeyId, StrongError> {
        Ok(self.header()?.key_id)
    }

    /// The length of the sealed body, in bytes.
    ///
    /// Caller: the size tests.
    pub fn sealed_len(&self) -> usize {
        self.sealed.len()
    }

    /// The signature set.
    ///
    /// Caller: INT-S15-1 (it can sit beside a later, stronger set).
    pub fn signatures(&self) -> &SigSet {
        &self.sigs
    }

    /// The bytes: `AZLS`, the layout version, the signer, the context (u16 length), the sealed
    /// body (u32 length) and the signature set (u32 length). Lengths are big endian.
    ///
    /// Caller: INT-S15-1.
    pub fn to_bytes(&self) -> Vec<u8> {
        let text = self.ctx.as_str().as_bytes();
        let sigs = self.sigs.to_bytes();
        let mut out = Vec::with_capacity(4 + 1 + 16 + 2 + text.len() + 4 + self.sealed.len() + 4 + sigs.len());
        out.extend_from_slice(&MAGIC);
        out.push(FMT_VER);
        out.extend_from_slice(self.signer.as_bytes());
        out.extend_from_slice(&u16::try_from(text.len()).unwrap_or(u16::MAX).to_be_bytes());
        out.extend_from_slice(text);
        out.extend_from_slice(&u32::try_from(self.sealed.len()).unwrap_or(u32::MAX).to_be_bytes());
        out.extend_from_slice(&self.sealed);
        out.extend_from_slice(&u32::try_from(sigs.len()).unwrap_or(u32::MAX).to_be_bytes());
        out.extend_from_slice(&sigs);
        out
    }

    /// Reads [`StrongEnvelope::to_bytes`]. The input is capped by the policy's `max_envelope`
    /// before it is read. A bad layout is an error, never a panic. The header of the sealed body
    /// is read here, so a body that is no `AZX` envelope is refused at once. The suite is judged
    /// when the envelope is opened.
    ///
    /// Caller: INT-S15-1.
    pub fn from_bytes(policy: &Policy, bytes: &[u8]) -> Result<StrongEnvelope, StrongError> {
        cap("envelope", bytes.len(), policy.limits.max_envelope)?;
        let mut reader = Reader::new(bytes);
        if reader.take(MAGIC.len(), "strong-magic")? != MAGIC.as_slice() {
            return Err(StrongError::Malformed("strong-magic"));
        }
        if reader.u8("strong-version")? != FMT_VER {
            return Err(StrongError::Malformed("strong-version"));
        }
        let signer = DeviceId::from_bytes(reader.array::<16>("strong-signer")?);
        let ctx_len = usize::from(reader.u16("strong-ctx-length")?);
        cap("context", ctx_len, MAX_CTX_LEN)?;
        let text = core::str::from_utf8(reader.take(ctx_len, "strong-ctx")?).map_err(|_| StrongError::Malformed("strong-ctx"))?;
        let ctx = Ctx::parse(text).map_err(|_| StrongError::Malformed("strong-ctx"))?;
        let sealed_len = reader.u32("strong-sealed-length")?;
        let sealed = reader.take(sealed_len as usize, "strong-sealed")?.to_vec();
        let sigs_len = reader.u32("strong-sigs-length")?;
        let sigs = SigSet::from_bytes(reader.take(sigs_len as usize, "strong-sigs")?, &policy.limits)?;
        reader.finish("strong-trailing")?;
        seal::peek(&sealed)?;
        Ok(StrongEnvelope { signer, ctx, sealed, sigs })
    }
}

/// A reader of a byte string that never indexes and never panics.
struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { rest: bytes }
    }

    fn take(&mut self, len: usize, field: &'static str) -> Result<&'a [u8], StrongError> {
        let (head, tail) = self.rest.split_at_checked(len).ok_or(StrongError::Malformed(field))?;
        self.rest = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self, field: &'static str) -> Result<[u8; N], StrongError> {
        <[u8; N]>::try_from(self.take(N, field)?).map_err(|_| StrongError::Malformed(field))
    }

    fn u8(&mut self, field: &'static str) -> Result<u8, StrongError> {
        Ok(u8::from_be_bytes(self.array::<1>(field)?))
    }

    fn u16(&mut self, field: &'static str) -> Result<u16, StrongError> {
        Ok(u16::from_be_bytes(self.array::<2>(field)?))
    }

    fn u32(&mut self, field: &'static str) -> Result<u32, StrongError> {
        Ok(u32::from_be_bytes(self.array::<4>(field)?))
    }

    fn finish(&self, field: &'static str) -> Result<(), StrongError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(StrongError::Malformed(field))
        }
    }
}

/// Seals `plaintext` to the target and signs the result.
fn seal_and_sign(
    policy: &Policy,
    peer: Option<&str>,
    target: &Target<'_>,
    plaintext: &[u8],
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<(StrongEnvelope, Option<RuleUse>), StrongError> {
    let mut rng = EntropyRng::new(ent);
    let context = target.ctx.as_str().as_bytes();
    let (sealed, weaker_by) = match peer {
        Some(peer) => match seal::seal_to_peer(policy, peer, target.to, context, plaintext, &mut rng) {
            Ok(sealed) => (sealed.bytes, sealed.weaker_by),
            Err(error) => return Err(rng.explain(error)),
        },
        None => match seal::seal_to(policy, target.to, context, plaintext, &mut rng) {
            Ok(bytes) => (bytes, None),
            Err(error) => return Err(rng.explain(error)),
        },
    };
    let message = signed_message(signer.device, target.ctx, &sealed);
    let sigs = match sig::sign(policy, &signer.keys.sign, STRONG_ENVELOPE_DOMAIN, &message, &mut rng) {
        Ok(sigs) => sigs,
        Err(error) => return Err(rng.explain(error)),
    };
    let envelope = StrongEnvelope { signer: *signer.device, ctx: target.ctx.clone(), sealed, sigs };
    Ok((envelope, weaker_by))
}

/// Wraps `plaintext` to the target under the suite of the recipient's key, and signs it with the
/// strong keys of `signer`. The policy decides which suites may be written: the default writes
/// suite 3 and refuses a weaker recipient key.
///
/// The draws from `ent` are, in this order, those of the sealing (the ephemeral P-384 key, the
/// ML-KEM-1024 message, the nonce) and those of the signing.
///
/// Caller: INT-S15-1 (every new wrap of a member, group or space key).
pub fn wrap(
    policy: &Policy,
    target: &Target<'_>,
    plaintext: &[u8],
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    seal_and_sign(policy, None, target, plaintext, signer, ent).map(|(envelope, _)| envelope)
}

/// As [`wrap`], for a named peer whose key is of a weaker suite: allowed only when the policy
/// holds an active rule of `peer` that names the suite. The record to log and to show is
/// returned beside the envelope. The signature stays strong.
///
/// Caller: INT-S15-1 (a peer that has not got a strong key yet).
pub fn wrap_for_peer(
    policy: &Policy,
    peer: &str,
    target: &Target<'_>,
    plaintext: &[u8],
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<(StrongEnvelope, Option<RuleUse>), StrongError> {
    seal_and_sign(policy, Some(peer), target, plaintext, signer, ent)
}

/// Opens a strong envelope with the recipient's keys.
///
/// The checks run in this order, and each failure stops the call with its own error: that the
/// context is `expect` (`CtxMismatch`: before anything else), that the sealed body is an `AZX`
/// envelope, the signer's keys through `dir` at `at` (the directory errors), the signature set
/// (`Unverified` with the reason), and last the key exchange and the cipher (`Crypto`, with the
/// policy deciding which suites are read; an unknown suite is `UnknownSuite`). Nothing is
/// decrypted before the signature has verified.
///
/// `at` is where the signer's key is asked for. A recovery passes the point of the write.
///
/// Caller: INT-S15-1 (every open of a new wrap).
pub fn open(
    policy: &Policy,
    envelope: &StrongEnvelope,
    keys: &StrongKeys,
    expect: &Ctx,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<Zeroizing<Vec<u8>>, StrongError> {
    open_with(policy, envelope, &keys.kem, expect, dir, at)
}

/// As [`open`], with the KEM secret alone: for a recipient that has no signing keys of its own,
/// a group key or an epoch of a space.
///
/// Caller: `open`, `chain_open_link`, INT-S15-1 (a group's strong key).
pub fn open_with(
    policy: &Policy,
    envelope: &StrongEnvelope,
    kem: &KemSecret,
    expect: &Ctx,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<Zeroizing<Vec<u8>>, StrongError> {
    verify_envelope(policy, envelope, expect, dir, at)?;
    seal::open(policy, kem, expect.as_str().as_bytes(), &envelope.sealed).map_err(StrongError::Crypto)
}

/// The checks of [`open_with`] that need no secret: the context, the header of the sealed body,
/// the signer's keys and the signature set. A caller that has to pay for its KEM key (a key made
/// from a password) runs these first.
fn verify_envelope(
    policy: &Policy,
    envelope: &StrongEnvelope,
    expect: &Ctx,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<(), StrongError> {
    if envelope.ctx != *expect {
        return Err(StrongError::CtxMismatch);
    }
    let _header = envelope.header()?;
    let verify_keys = dir.verify_keys(&envelope.signer, at).map_err(StrongError::Directory)?;
    verify_with(policy, envelope, &verify_keys)
}

/// Whether these keys signed the envelope as it is.
fn verify_with(policy: &Policy, envelope: &StrongEnvelope, keys: &VerifyKeys) -> Result<(), StrongError> {
    let message = signed_message(&envelope.signer, &envelope.ctx, &envelope.sealed);
    match sig::verify(policy, keys, STRONG_ENVELOPE_DOMAIN, &message, &envelope.sigs) {
        Verdict::Verified(_) => Ok(()),
        Verdict::Unverified(failure) => Err(StrongError::Unverified(failure.reason)),
    }
}

/// The old envelope an upgrade reads: an envelope of algorithm 1 or 2, the recipient secret that
/// opens it, the context it was made for, and the directory that knows its signer.
///
/// Caller: `upgrade`.
#[derive(Clone, Copy)]
pub struct ClassicSource<'a> {
    /// The old envelope.
    pub envelope: &'a Envelope,
    /// The secret that opens it.
    pub me: &'a RecipientSecret,
    /// The context the old envelope was made for.
    pub ctx: &'a Ctx,
    /// The directory of the old signing keys.
    pub dir: &'a dyn DeviceDirectory,
    /// Where the old signer's key is asked for.
    pub at: VerifyAt,
}

/// Opens an old envelope of algorithm 1 or 2 and wraps the same plaintext under suite 3: the
/// rewrap of a key on first unlock. The old envelope is read as suite 1 (or 2) and never written
/// again. The caller stores the new one beside or in place of the old.
///
/// Caller: INT-S15-1 (the first unlock of an account that holds old wraps).
pub fn upgrade(
    policy: &Policy,
    source: &ClassicSource<'_>,
    target: &Target<'_>,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    let plaintext = open_classic(source.envelope, source.me, source.ctx, source.dir, source.at).map_err(StrongError::Classic)?;
    wrap(policy, target, &plaintext, signer, ent)
}

// ---------------------------------------------------------------------------------------------
// The epoch chain
// ---------------------------------------------------------------------------------------------

/// Seals epoch `older` under epoch `newer`: a chain link of the strong lane. The link is a strong
/// envelope for the context `chain/<space>/epoch/<n>` (n the older epoch), sealed to the suite-3
/// key pair that `newer` derives from its own seal seed and signed by the strong keys of `signer`.
/// The holder of the newest key reads every older epoch ([`chain_open`]).
///
/// The derived pair is never published: the registry holds the key id of a bundle, and the public
/// half exists only in the memory of a holder of the seal seed. `newer` must follow `older` by
/// exactly one epoch in the same space, with dedup material that fits a rotation: refused before
/// anything is drawn.
///
/// Caller: S15c2 (`execute` of a rekey of a `Full` space), INT-S15-1.
pub fn chain_wrap(
    policy: &Policy,
    older: &SpaceKey,
    newer: &SpaceKey,
    space: &SpaceId,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    check_link_pair(older, newer, space).map_err(StrongError::Key)?;
    let (public, _secret) = kem_of(&newer.chain_secret())?;
    let plaintext = older.to_plaintext();
    let ctx = Ctx::chain(space, older.epoch);
    wrap(policy, &Target { to: &public, ctx: &ctx }, plaintext.expose(), signer, ent)
}

/// Opens ONE strong chain link with the key of the epoch above it. The link must be for the
/// context of the epoch below `newer`, for `newer`'s derived key, and its signer must verify
/// through the directory at `at`. The opened key must be a space key of that epoch that fits a
/// rotation into `newer`. Every failure names the link's epoch.
///
/// Caller: `chain_open` (this module), S15c2 (`authorize_epoch` of an epoch read through the
/// chain), INT-S15-1.
pub fn chain_open_link(
    policy: &Policy,
    newer: &SpaceKey,
    link: &StrongEnvelope,
    space: &SpaceId,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<SpaceKey, StrongError> {
    if newer.space() != space {
        return Err(StrongError::Key(KeyError::WrongSpace));
    }
    let epoch = newer.epoch.prev().ok_or(StrongError::Key(KeyError::NotNextEpoch))?;
    let (_public, secret) = kem_of(&newer.chain_secret())?;
    let plaintext = open_with(policy, link, &secret, &Ctx::chain(space, epoch), dir, at)
        .map_err(|because| StrongError::ChainOpen { epoch, because: Box::new(because) })?;
    let older = SpaceKey::from_plaintext(space, epoch, &plaintext)
        .map_err(|_| StrongError::ChainLink { epoch, fault: LinkFault::Plaintext })?;
    if !dedup_is_consistent(&older, newer) {
        return Err(StrongError::ChainLink { epoch, fault: LinkFault::Inconsistent });
    }
    Ok(older)
}

/// The chain links of `space` among `links` whose epoch is in `lowest..below`, by epoch. Anything
/// else is ignored. Two different links for one epoch are `Duplicate`; an identical copy counts
/// once.
fn index_links<'a>(
    links: &'a [StrongEnvelope],
    space: &SpaceId,
    lowest: Epoch,
    below: Epoch,
) -> Result<BTreeMap<Epoch, &'a StrongEnvelope>, StrongError> {
    let mut index: BTreeMap<Epoch, &'a StrongEnvelope> = BTreeMap::new();
    for link in links {
        if link.ctx.kind() != CtxKind::Chain || link.ctx.id_bytes() != space.as_bytes() {
            continue;
        }
        let Some(epoch) = link.ctx.epoch() else {
            continue;
        };
        if epoch < lowest || epoch >= below {
            continue;
        }
        match index.entry(epoch) {
            Entry::Vacant(slot) => {
                slot.insert(link);
            }
            Entry::Occupied(slot) => {
                if **slot.get() != *link {
                    return Err(StrongError::ChainLink { epoch, fault: LinkFault::Duplicate });
                }
            }
        }
    }
    Ok(index)
}

/// The older epochs of `space`, opened from the newest key `newer`: epoch n-1, n-2, ... down to
/// `upto`, in that order. The links are looked up in `links` by their context, so the order does
/// not matter. The walk is bounded: more than `CHAIN_MAX` epochs is `ChainTooLong` and an `upto`
/// above `newer`'s epoch is `UptoAboveNewest`, both before any link is opened. It stops at the
/// first link that is missing, doubled or refused, and never goes up.
///
/// Caller: INT-S15-1 (a member reads the history of a `Full` space), S15c2.
pub fn chain_open(
    policy: &Policy,
    newer: &SpaceKey,
    links: &[StrongEnvelope],
    space: &SpaceId,
    upto: Epoch,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<Vec<SpaceKey>, StrongError> {
    if newer.space() != space {
        return Err(StrongError::Key(KeyError::WrongSpace));
    }
    let steps = newer.epoch.get().checked_sub(upto.get()).ok_or(StrongError::Key(KeyError::UptoAboveNewest))?;
    if steps > CHAIN_MAX {
        return Err(StrongError::Key(KeyError::ChainTooLong));
    }
    let index = index_links(links, space, upto, newer.epoch)?;
    let mut opened: Vec<SpaceKey> = Vec::new();
    for _ in 0..steps {
        let current = opened.last().unwrap_or(newer);
        let epoch = current.epoch.prev().ok_or(StrongError::Key(KeyError::NotNextEpoch))?;
        let link = index.get(&epoch).ok_or(StrongError::ChainLink { epoch, fault: LinkFault::Missing })?;
        let older = chain_open_link(policy, current, link, space, dir, at)?;
        opened.push(older);
    }
    Ok(opened)
}

#[cfg(test)]
#[path = "strong_test.rs"]
mod strong_test;

#[cfg(test)]
#[path = "hierarchy_test.rs"]
mod hierarchy_test;

#[cfg(test)]
#[path = "guard_test.rs"]
mod guard_test;

#[cfg(test)]
#[path = "recovery_test.rs"]
mod recovery_test;

#[cfg(test)]
#[path = "check_test.rs"]
mod check_test;

#[cfg(test)]
#[path = "person_test.rs"]
mod person_test;

#[cfg(test)]
#[path = "texts_test.rs"]
mod texts_test;
