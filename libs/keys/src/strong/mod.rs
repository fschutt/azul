//! The strong lane: envelopes and signatures of the strong suite (planning/architecture.md section 5.5).
//!
//! A [`StrongEnvelope`] has four parts:
//!
//! * the signer, a device id;
//! * the context ([`Ctx`]): whose key is inside, its number and its id. The owner of the envelope is asked for the
//!   same three, so an envelope opens only as the key that it says;
//! * the sealed body, an `AZX` envelope of azlin-crypto (`seal::seal_to`) under suite 3 (P-384 and ML-KEM-1024,
//!   XChaCha20-Poly1305). The context is bound into it;
//! * a signature set of suite 3 (Ed25519 and ML-DSA-87) over the first three, under the domain
//!   `azlin-strong-envelope-v1`.
//!
//! **Who asks what.** The server asks the signature, the context and the recipient before it stores one
//! ([`StrongEnvelope::check`]). Whoever opens one compares the key inside with the one that the signed log or list
//! names. So nobody has to ask whether the device that made it is still in the log.
//!
//! The keys come from the seeds that a member already has (`KeyBundle`), so there is no second secret to store: the
//! Ed25519 key is made from the signing seed, and the seed of ML-DSA-87 and that of the KEM are derived from the
//! seeds under contexts of their own. A strong public key ([`StrongPublic`]) has 4,291 bytes.
//!
//! Nothing here names a primitive crate. A weaker suite is written only through [`wrap_for_peer`], for a named peer
//! with an active rule of the policy (visible, logged and expiring). The suites that a reader accepts are the
//! policy's list: an unknown suite is an error.
//!
//! Sizes with a 32-byte plaintext: the sealed body has 1,765 bytes, the signature set 4,765 bytes, the whole
//! envelope about 6,700 bytes.
//!
//! Caller: [`person`], [`space`], [`hierarchy`], [`names`], and through them everybody who makes or opens a wrapped key.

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
use zeroize::Zeroizing;

use crate::envelope::RecipientSecret;
use crate::error::EntropyError;
use crate::ids::{DeviceId, KeyId};
use crate::recovery::RecoveryError;
use crate::seam::Entropy;
use crate::secret::Secret;
use crate::sign::SignKeypair;

pub use ctx::{Ctx, Holds, KeyWrap, WrapName};
/// The seeds of a person or a device, and why a key was refused.
pub use crate::member::{KeyBundle, KeyError};

pub mod check;
mod ctx;
pub mod hierarchy;
pub mod names;
pub mod person;
pub mod recovery;
pub mod request;
mod ring;
pub mod space;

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
    /// The envelope says that it holds another key than the one that is asked for. Checked before anything else.
    CtxMismatch,
    /// The public key to which something is to be sealed is no key. The app looks up whose it is and can say
    /// "take this tablet out".
    BadReceiver {
        /// Its id ([`KeyId::of_kem`]).
        to: KeyId,
    },
    /// Another device signed the envelope than the one that signed the entry beside it.
    OtherSigner,
    /// The envelope is wrapped to another key than the one that the row names.
    OtherRecipient,
    /// The signature set did not verify, and why.
    Unverified(Reason),
    /// A key refused: another space, a number that is not the next, another key than the one that the log names.
    Key(KeyError),
    /// The recovery code or a share of it refused: a bad text, a split that cannot be made, a
    /// share that does not fit the others.
    Code(RecoveryError),
    /// The ways back refused: a set that is none, or a change that leaves one out.
    Ways(recovery::WaysError),
}

impl fmt::Display for StrongError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StrongError::Crypto(e) => write!(f, "{e}"),
            StrongError::Entropy(e) => write!(f, "{e}"),
            StrongError::Malformed(field) => write!(f, "the strong envelope is malformed: {field}"),
            StrongError::CtxMismatch => f.write_str("the envelope holds another key"),
            StrongError::BadReceiver { to } => write!(f, "the public key {to} is no key"),
            StrongError::OtherSigner => f.write_str("another device signed the envelope"),
            StrongError::OtherRecipient => f.write_str("the envelope is wrapped to another key"),
            StrongError::Unverified(reason) => write!(f, "the signature set did not verify: {reason:?}"),
            StrongError::Key(e) => write!(f, "{e}"),
            StrongError::Code(e) => write!(f, "{e}"),
            StrongError::Ways(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StrongError {}

/// Where the fault lies when an envelope did not open.
///
/// Caller: [`StrongError::fault`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The envelope holds no key, or another one than it names. It opens for nobody.
    Envelope,
    /// This program does not know the suite, or the computer gave no random numbers. The envelope can be good: a newer
    /// program has sealed it.
    Elsewhere,
}

impl StrongError {
    /// Whether the envelope is to blame. Its receiver then says so to the servers, and somebody seals the key to him again.
    /// An envelope in a form that this program does not know is not to blame: the servers know the newest forms, and they
    /// take no other ([`StrongEnvelope::check`]).
    ///
    /// Caller: a device that has opened an envelope that is sealed to one of its keys.
    pub fn fault(&self) -> Fault {
        match self {
            StrongError::Crypto(CryptoError::Malformed("envelope-fmt-ver" | "envelope-flags")) => Fault::Elsewhere,
            StrongError::Crypto(CryptoError::AuthFailed | CryptoError::Malformed(_) | CryptoError::WrongKey)
            | StrongError::Malformed(_)
            | StrongError::CtxMismatch
            | StrongError::Key(_) => Fault::Envelope,
            StrongError::Crypto(
                CryptoError::UnknownSuite(_)
                | CryptoError::UnknownAlg(_)
                | CryptoError::Unsupported { .. }
                | CryptoError::Refused(_)
                | CryptoError::TooLarge { .. }
                | CryptoError::BadKey(_)
                | CryptoError::Rng
                | CryptoError::CostOutOfRange { .. },
            )
            | StrongError::Entropy(_)
            | StrongError::BadReceiver { .. }
            | StrongError::OtherSigner
            | StrongError::OtherRecipient
            | StrongError::Unverified(_)
            | StrongError::Code(_)
            | StrongError::Ways(_) => Fault::Elsewhere,
        }
    }
}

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
// The envelope
// ---------------------------------------------------------------------------------------------

/// Where a wrap goes: the recipient's KEM key and the context the key is bound to.
///
/// Caller: `wrap`, `wrap_for_peer`.
#[derive(Clone, Copy, Debug)]
pub struct Target<'a> {
    /// The recipient's KEM public key.
    pub to: &'a KemPublic,
    /// Which key it is.
    pub ctx: &'a Ctx,
}

/// Who signs a wrap: the device and its strong keys.
///
/// Caller: `wrap`, `wrap_for_peer`.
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
    let text = ctx.to_string();
    let mut out = Vec::with_capacity(16 + 2 + text.len() + sealed.len());
    out.extend_from_slice(signer.as_bytes());
    out.extend_from_slice(&u16::try_from(text.len()).unwrap_or(u16::MAX).to_be_bytes());
    out.extend_from_slice(text.as_bytes());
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

    /// Which key it says it holds.
    ///
    /// Caller: `azlin_groupkeys::Wrap::fits_its_place`, a server.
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
        let text = self.ctx.to_string();
        let sigs = self.sigs.to_bytes();
        let mut out = Vec::with_capacity(4 + 1 + 16 + 2 + text.len() + 4 + self.sealed.len() + 4 + sigs.len());
        out.extend_from_slice(&MAGIC);
        out.push(FMT_VER);
        out.extend_from_slice(self.signer.as_bytes());
        out.extend_from_slice(&u16::try_from(text.len()).unwrap_or(u16::MAX).to_be_bytes());
        out.extend_from_slice(text.as_bytes());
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
        cap("context", ctx_len, ctx::CTX_MOST)?;
        let text = core::str::from_utf8(reader.take(ctx_len, "strong-ctx")?).map_err(|_| StrongError::Malformed("strong-ctx"))?;
        let ctx = Ctx::parse(text).ok_or(StrongError::Malformed("strong-ctx"))?;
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
    let text = target.ctx.to_string();
    let context = text.as_bytes();
    let sealed = match peer {
        Some(peer) => seal::seal_to_peer(policy, peer, target.to, context, plaintext, &mut rng).map(|sealed| (sealed.bytes, sealed.weaker_by)),
        None => seal::seal_to(policy, target.to, context, plaintext, &mut rng).map(|bytes| (bytes, None)),
    };
    let (sealed, weaker_by) = match sealed {
        Ok(sealed) => sealed,
        Err(CryptoError::BadKey(_)) => return Err(StrongError::BadReceiver { to: KeyId::of_kem(target.to) }),
        Err(error) => return Err(rng.explain(error)),
    };
    let message = signed_message(signer.device, target.ctx, &sealed);
    let sigs = match sig::sign(policy, &signer.keys.sign, STRONG_ENVELOPE_DOMAIN, &message, &mut rng) {
        Ok(sigs) => sigs,
        Err(error) => return Err(rng.explain(error)),
    };
    let envelope = StrongEnvelope { signer: *signer.device, ctx: *target.ctx, sealed, sigs };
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

/// Opens an envelope with `me`, if it says that it holds `expect`. Whoever calls this compares what is inside
/// with the id in `expect`. The signature is not asked here, a server asks it ([`StrongEnvelope::check`]).
///
/// # Errors
///
/// `CtxMismatch`: it says that it holds another key. `Crypto`: `me` does not open it, a byte was changed, or
/// the policy does not read this suite.
fn unseal(policy: &Policy, envelope: &StrongEnvelope, expect: &Ctx, me: &KemSecret) -> Result<Zeroizing<Vec<u8>>, StrongError> {
    if envelope.ctx != *expect {
        return Err(StrongError::CtxMismatch);
    }
    seal::open(policy, me, expect.to_string().as_bytes(), &envelope.sealed).map_err(StrongError::Crypto)
}

/// Whether these keys signed the envelope as it is.
fn verify_with(policy: &Policy, envelope: &StrongEnvelope, keys: &VerifyKeys) -> Result<(), StrongError> {
    let message = signed_message(&envelope.signer, &envelope.ctx, &envelope.sealed);
    match sig::verify(policy, keys, STRONG_ENVELOPE_DOMAIN, &message, &envelope.sigs) {
        Verdict::Verified(_) => Ok(()),
        Verdict::Unverified(failure) => Err(StrongError::Unverified(failure.reason)),
    }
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
#[path = "space_test.rs"]
mod space_test;

#[cfg(test)]
#[path = "ctx_test.rs"]
mod ctx_test;

#[cfg(test)]
#[path = "request_test.rs"]
mod request_test;

#[cfg(test)]
#[path = "names_test.rs"]
mod names_test;
