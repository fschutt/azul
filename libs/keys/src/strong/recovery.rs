//! The recovery paths on the strong lane: a recovery code of 256 bits, the wrap of the member key
//! under it, and the shares of it for trusted contacts (planning/architecture.md section 5.5
//! "Recovery"; crypto audit 2026-12-09, row CRYPTO-33).
//!
//! The code of the old lane has 128 bits. Against a quantum computer that is about 64 bits, so a
//! new code has 256 bits: 52 Crockford symbols, in 13 groups of four. An old code is still read
//! by `recovery::RecoveryCode` and flagged for rotation; it is never written again.
//!
//! * [`StrongCode`] is the code: 32 bytes from the entropy seam, shown once as text.
//! * [`wrap_with_code`] and [`open_with_code`] wrap the member key under it. Argon2id turns the code
//!   and a salt into a seed. The seed gives a KEM key pair of suite 3, and the member key is sealed
//!   to that pair like any other strong wrap. A device signs it. Nothing is hashed before the
//!   signature has verified.
//! * [`split`] and [`combine`] are Shamir's scheme over the 32 bytes. [`seal_share`] and
//!   [`open_share`] carry a share to a contact as a strong wrap.
//!
//! Caller: INT-S15-1 (account setup, the recovery screen, the contacts' shares).

use core::fmt;

use azul_crypto::kdf::blake3_derive_key;
use azul_crypto::kem::{kem_keygen_from_seed, KemPublic, KemSecret};
use azul_crypto::limits::cap;
use azul_crypto::policy::Policy;
use azul_crypto::pwhash::{check_cost, password_hash_in, KdfCost, KdfMemory};
use azul_crypto::recovery_code::{code_from_text, code_to_text};
use azul_crypto::seal;
use zeroize::{Zeroize, Zeroizing};

use super::{open, verify_envelope, wrap, Reader, Signer, StrongDirectory, StrongEnvelope, StrongError, StrongKeys, Target, STRONG_SUITE};
use crate::envelope::{Alg, Ctx, CtxKind, Envelope, RecoveryMethod};
use crate::recovery::shamir::{gf_inv, gf_mul};
use crate::recovery::RecoveryError;
use crate::seam::Entropy;
use crate::secret::Secret;
use crate::sign::VerifyAt;

/// The size of a code, the symbols and the groups of its text: the constants of the codec in
/// `azul_crypto::recovery_code`, which the drive key of azlin-storage reads too.
///
/// Caller: `StrongCode`, `split`, the tests.
pub use azul_crypto::recovery_code::{CODE_BYTES, CODE_SYMBOLS, GROUP_SYMBOLS};

/// The bytes of a check value, which every share of a split carries as its split id.
///
/// Caller: `StrongCode::check_value`, `CodeShare::split_id`.
pub const CHECK_BYTES: usize = 4;

/// The bytes of the salt of the key derivation.
///
/// Caller: `wrap_with_code`, `CodeWrap`.
pub const SALT_BYTES: usize = 16;

/// The bytes of a share: index, threshold, count, split id and the 32 bytes of the value.
const SHARE_BYTES: usize = 3 + CHECK_BYTES + CODE_BYTES;

const CHECK_CONTEXT: &str = "azlin 2026-12 strong recovery code check v1";
const KEM_CONTEXT: &str = "azlin 2026-12 strong recovery code kem seed v1";
const WRAP_MAGIC: [u8; 4] = *b"AZLC";
const WRAP_VERSION: u8 = 1;

/// A recovery code of 256 bits: wiped when dropped, never printed, never copied by accident (no
/// `Clone`, no `Copy`, no `PartialEq`: compare with [`StrongCode::ct_eq`]).
///
/// Caller: INT-S15-1 (the setup screen, the paper key, the recovery screen), `wrap_with_code`,
/// `open_with_code`, `split`.
pub struct StrongCode(Secret<CODE_BYTES>);

impl StrongCode {
    /// A new code: 32 bytes from the entropy seam. On an entropy failure there is no code.
    ///
    /// Caller: INT-S15-1 (account setup, and whenever the recovery code changes).
    pub fn generate(ent: &mut dyn Entropy) -> Result<StrongCode, StrongError> {
        Secret::<CODE_BYTES>::generate(ent).map(StrongCode).map_err(StrongError::Entropy)
    }

    /// The code of these 32 bytes (a recombination of shares).
    ///
    /// Caller: `combine`, INT-S15-1.
    pub fn from_secret(secret: Secret<CODE_BYTES>) -> StrongCode {
        StrongCode(secret)
    }

    /// Whether the two codes are equal, in constant time.
    ///
    /// Caller: the tests, INT-S15-1.
    pub fn ct_eq(&self, other: &StrongCode) -> bool {
        self.0.ct_eq(&other.0)
    }

    /// The four-byte fingerprint that every share of this code carries as its split id: the first
    /// four bytes of BLAKE3 `derive_key` under its own context. A recombination is checked against
    /// it, so a mistyped share is found before Argon2id is paid for.
    ///
    /// Caller: `split`, `combine`, INT-S15-1.
    pub fn check_value(&self) -> [u8; CHECK_BYTES] {
        let derived = blake3_derive_key(CHECK_CONTEXT, self.0.expose());
        let mut out = [0u8; CHECK_BYTES];
        for (slot, byte) in out.iter_mut().zip(derived.iter()) {
            *slot = *byte;
        }
        out
    }

    /// The text: 52 Crockford base32 symbols in 13 groups of four, joined by hyphens, in a buffer
    /// that is wiped when dropped. The codec is `azul_crypto::recovery_code`.
    ///
    /// Caller: INT-S15-1 (the paper key, the setup screen).
    pub fn to_text(&self) -> Zeroizing<String> {
        code_to_text(self.0.expose())
    }

    /// The code of a text as a person types it back: any case, spaces and hyphens anywhere between
    /// the symbols, `O` for `0`, `I` and `L` for `1`. Exactly 52 symbols whose last four bits are
    /// zero. Anything else is a `Crypto` error with the word of the codec (`code-length`,
    /// `code-character`, `code-padding`), and so is a text of more than 256 bytes.
    ///
    /// Caller: INT-S15-1 (the recovery screen).
    pub fn parse(text: &str) -> Result<StrongCode, StrongError> {
        let code = code_from_text(text)?;
        Ok(StrongCode(Secret::from_bytes(*code.expose())))
    }
}

/// Prints `StrongCode(***)`: never a symbol of the code.
impl fmt::Debug for StrongCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StrongCode(***)")
    }
}

// ---------------------------------------------------------------------------------------------
// The wrap under the code
// ---------------------------------------------------------------------------------------------

/// The recovery context of a method, or the error that says it is another one.
fn require_method(ctx: &Ctx, method: RecoveryMethod) -> Result<(), StrongError> {
    match (ctx.kind(), ctx.method()) {
        (CtxKind::Recovery, Some(found)) if found == method => Ok(()),
        _ => Err(StrongError::Code(RecoveryError::WrongCtx)),
    }
}

/// The KEM key pair of suite 3 that a code and a salt name: Argon2id of the code under the salt
/// and the cost, then a derivation under its own context. The cost is checked against the policy's
/// caps before any memory is taken, and the memory is wiped when the hash is done.
fn code_kem(policy: &Policy, code: &StrongCode, salt: &[u8; SALT_BYTES], cost: &KdfCost) -> Result<(KemPublic, KemSecret), StrongError> {
    check_cost(policy, cost)?;
    let mut memory = KdfMemory::try_new(cost)?;
    let hash = password_hash_in(policy, code.0.expose(), salt, cost, &mut memory);
    memory.zeroize();
    let hash = hash?;
    let seed = blake3_derive_key(KEM_CONTEXT, hash.expose());
    Ok(kem_keygen_from_seed(STRONG_SUITE, &seed)?)
}

/// The member key sealed under a recovery code: the salt and the cost of the key derivation, and a
/// strong envelope that a device signed.
///
/// Caller: INT-S15-1 (what the registry stores as the code slot of a member).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeWrap {
    salt: [u8; SALT_BYTES],
    cost: KdfCost,
    envelope: StrongEnvelope,
}

impl CodeWrap {
    /// The cost of the key derivation that is stored in the wrap.
    ///
    /// Caller: INT-S15-1 (the dashboard that flags a slot below the floor for rotation).
    pub fn cost(&self) -> &KdfCost {
        &self.cost
    }

    /// The strong envelope inside.
    ///
    /// Caller: INT-S15-1 (the signer, the context, the size).
    pub fn envelope(&self) -> &StrongEnvelope {
        &self.envelope
    }

    /// The bytes: `AZLC`, the layout version, the salt, the memory, passes and lanes of the cost (u32
    /// each), then the strong envelope (u32 length). Lengths are big endian.
    ///
    /// Caller: INT-S15-1.
    pub fn to_bytes(&self) -> Vec<u8> {
        let inner = self.envelope.to_bytes();
        let mut out = Vec::with_capacity(4 + 1 + SALT_BYTES + 12 + 4 + inner.len());
        out.extend_from_slice(&WRAP_MAGIC);
        out.push(WRAP_VERSION);
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(&self.cost.memory_kib.to_be_bytes());
        out.extend_from_slice(&self.cost.passes.to_be_bytes());
        out.extend_from_slice(&self.cost.lanes.to_be_bytes());
        out.extend_from_slice(&u32::try_from(inner.len()).unwrap_or(u32::MAX).to_be_bytes());
        out.extend_from_slice(&inner);
        out
    }

    /// Reads [`CodeWrap::to_bytes`]. The input is capped by the policy's `max_envelope`. A bad
    /// layout is an error, never a panic. The cost is judged when the wrap is opened.
    ///
    /// Caller: INT-S15-1.
    pub fn from_bytes(policy: &Policy, bytes: &[u8]) -> Result<CodeWrap, StrongError> {
        cap("envelope", bytes.len(), policy.limits.max_envelope)?;
        let mut reader = Reader::new(bytes);
        if reader.take(WRAP_MAGIC.len(), "code-magic")? != WRAP_MAGIC.as_slice() {
            return Err(StrongError::Malformed("code-magic"));
        }
        if reader.u8("code-version")? != WRAP_VERSION {
            return Err(StrongError::Malformed("code-version"));
        }
        let salt = reader.array::<SALT_BYTES>("code-salt")?;
        let cost = KdfCost { memory_kib: reader.u32("code-memory")?, passes: reader.u32("code-passes")?, lanes: reader.u32("code-lanes")? };
        let length = reader.u32("code-envelope-length")?;
        let envelope = StrongEnvelope::from_bytes(policy, reader.take(length as usize, "code-envelope")?)?;
        reader.finish("code-trailing")?;
        Ok(CodeWrap { salt, cost, envelope })
    }
}

/// A recovery slot as a registry stores it: the old wrap of a 128-bit code, or the strong wrap of
/// a 256-bit one. The old form is still read. It is never written again.
///
/// Caller: INT-S15-1 (the recovery dashboard reads every slot through it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoredCodeWrap {
    /// An algorithm 3 envelope: Argon2id of a 128-bit code. Suite 1.
    Classic(Box<Envelope>),
    /// A [`CodeWrap`]: suite 3.
    Strong(CodeWrap),
}

impl StoredCodeWrap {
    /// Reads the bytes of a slot. A wrap that starts with `AZLC` is a strong one. Anything else must
    /// be an algorithm 3 envelope. The input is capped by the policy's `max_envelope`.
    ///
    /// Caller: INT-S15-1.
    pub fn from_bytes(policy: &Policy, bytes: &[u8]) -> Result<StoredCodeWrap, StrongError> {
        if bytes.starts_with(&WRAP_MAGIC) {
            return Ok(StoredCodeWrap::Strong(CodeWrap::from_bytes(policy, bytes)?));
        }
        cap("envelope", bytes.len(), policy.limits.max_envelope)?;
        let envelope = Envelope::from_cbor(bytes).map_err(|_| StrongError::Malformed("code-wrap"))?;
        if envelope.alg != Alg::Argon2id {
            return Err(StrongError::Code(RecoveryError::WrongAlg(envelope.alg)));
        }
        Ok(StoredCodeWrap::Classic(Box::new(envelope)))
    }

    /// The suite the wrap is made under: 1 for the old wrap, 3 for the strong one.
    ///
    /// Caller: INT-S15-1 (the dashboard shows it).
    pub fn suite(&self) -> u16 {
        match self {
            StoredCodeWrap::Classic(_) => 1,
            StoredCodeWrap::Strong(_) => STRONG_SUITE.0,
        }
    }

    /// The "rotate" flag. An old wrap is always flagged: its code has 128 bits and it is never
    /// written again. A strong wrap is flagged when its Argon2id memory is below the floor of
    /// `policy` for a new slot, or when its cost is outside the caps.
    ///
    /// Caller: INT-S15-1 (the recovery dashboard asks for a new code when this is true).
    pub fn rotate(&self, policy: &Policy) -> bool {
        match self {
            StoredCodeWrap::Classic(_) => true,
            StoredCodeWrap::Strong(wrap) => {
                wrap.cost().memory_kib < policy.limits.min_new_kdf_memory_kib || check_cost(policy, wrap.cost()).is_err()
            }
        }
    }
}

/// Wraps `member_key` (the plaintext of the member key bundle) under the recovery code, for the
/// context `ctx` (`recovery/<member>/code`), signed by the device `signer`.
///
/// The cost is the caller's, from `pwhash::password_cost_for`. A cost below the floor for a new
/// slot is refused, and so is a cost over the caps. The draws are the salt, then those of the
/// sealing and the signing. An entropy failure, a context that is not the code's and a plaintext
/// over the limit each return an error and no wrap.
///
/// Caller: INT-S15-1 (account setup, and whenever the member key or the recovery code changes).
pub fn wrap_with_code(
    policy: &Policy,
    member_key: &[u8],
    code: &StrongCode,
    ctx: &Ctx,
    cost: &KdfCost,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<CodeWrap, StrongError> {
    require_method(ctx, RecoveryMethod::Code)?;
    check_cost(policy, cost)?;
    if cost.below_floor(&policy.limits) {
        return Err(StrongError::Crypto(azul_crypto::error::CryptoError::CostOutOfRange {
            what: "kdf-memory-kib",
            value: u64::from(cost.memory_kib),
            min: u64::from(policy.limits.min_new_kdf_memory_kib),
            max: u64::from(policy.limits.max_kdf_memory_kib),
        }));
    }
    let mut salt = [0u8; SALT_BYTES];
    ent.fill(&mut salt).map_err(StrongError::Entropy)?;
    let (public, _secret) = code_kem(policy, code, &salt, cost)?;
    let envelope = wrap(policy, &Target { to: &public, ctx }, member_key, signer, ent)?;
    Ok(CodeWrap { salt, cost: *cost, envelope })
}

/// Opens the wrap with the code: the member key, in a buffer that is wiped when dropped.
///
/// The checks run in this order, and each failure stops the call with its own error: that the
/// context is `expect` and is the code's, the signer's keys through `dir` at `at` and the signature
/// set, then the cost against the caps, and only then Argon2id and the cipher. A wrong code is a
/// `Crypto` error. A slot of a cost below today's floor still opens: the floor is for new slots.
///
/// `at` is where the wrapping device's key is asked for. A recovery passes the point of the write,
/// not `VerifyAt::Now`: the device may have been revoked since, and a lost laptop is when a
/// recovery is needed.
///
/// Caller: INT-S15-1 (the recovery screen: the code, typed or recombined from shares).
pub fn open_with_code(
    policy: &Policy,
    wrap: &CodeWrap,
    code: &StrongCode,
    expect: &Ctx,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<Zeroizing<Vec<u8>>, StrongError> {
    require_method(expect, RecoveryMethod::Code)?;
    verify_envelope(policy, &wrap.envelope, expect, dir, at)?;
    let (_public, secret) = code_kem(policy, code, &wrap.salt, &wrap.cost)?;
    seal::open(policy, &secret, expect.as_str().as_bytes(), &wrap.envelope.sealed).map_err(StrongError::Crypto)
}

// ---------------------------------------------------------------------------------------------
// The shares
// ---------------------------------------------------------------------------------------------

/// One share of a split of a code: its index `x`, the threshold `k` and the count `n` of its split,
/// the value `y` there, and the split id (the code's check value). Wiped when dropped, never
/// printed, not `Clone`.
///
/// Caller: INT-S15-1 (the setup screen splits, the recovery screen combines), `seal_share`,
/// `open_share`.
pub struct CodeShare {
    x: u8,
    k: u8,
    n: u8,
    y: Secret<CODE_BYTES>,
    split_id: [u8; CHECK_BYTES],
}

impl CodeShare {
    /// The index of the share, 1 to 255.
    ///
    /// Caller: INT-S15-1 (which contact holds which share).
    pub fn x(&self) -> u8 {
        self.x
    }

    /// The threshold: how many shares give the code back.
    ///
    /// Caller: INT-S15-1.
    pub fn k(&self) -> u8 {
        self.k
    }

    /// The number of shares of the split.
    ///
    /// Caller: INT-S15-1.
    pub fn n(&self) -> u8 {
        self.n
    }

    /// The split id: the check value of the code this share belongs to.
    ///
    /// Caller: INT-S15-1 (which shares belong together).
    pub fn split_id(&self) -> &[u8; CHECK_BYTES] {
        &self.split_id
    }

    /// Whether the share can come from a split at all.
    fn check(&self) -> Result<(), StrongError> {
        if self.x == 0 {
            return Err(StrongError::Code(RecoveryError::ShareIndex));
        }
        if self.k < 2 || self.k > self.n {
            return Err(StrongError::Code(RecoveryError::BadShare));
        }
        Ok(())
    }

    /// The 39 bytes of the share: `x`, `k`, `n`, the split id and `y`, in a buffer that is wiped
    /// when dropped.
    ///
    /// Caller: `seal_share`, INT-S15-1.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(SHARE_BYTES));
        out.extend_from_slice(&[self.x, self.k, self.n]);
        out.extend_from_slice(&self.split_id);
        out.extend_from_slice(self.y.expose());
        out
    }

    /// Reads [`CodeShare::to_bytes`]: exactly 39 bytes, a share that can come from a split.
    ///
    /// Caller: `open_share`, INT-S15-1.
    pub fn from_bytes(bytes: &[u8]) -> Result<CodeShare, StrongError> {
        let mut reader = Reader::new(bytes);
        let x = reader.u8("share-index")?;
        let k = reader.u8("share-threshold")?;
        let n = reader.u8("share-count")?;
        let split_id = reader.array::<CHECK_BYTES>("share-split")?;
        let y = Secret::<CODE_BYTES>::from_bytes(reader.array::<CODE_BYTES>("share-value")?);
        reader.finish("share-trailing")?;
        let share = CodeShare { x, k, n, y, split_id };
        share.check()?;
        Ok(share)
    }
}

/// Prints the index and the split, never a byte of the share.
impl fmt::Debug for CodeShare {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CodeShare(x = {}, {} of {}, split ", self.x, self.k, self.n)?;
        for byte in &self.split_id {
            write!(f, "{byte:02x}")?;
        }
        f.write_str(", y ***)")
    }
}

/// Splits `code` into `n` shares of which any `k` give it back. `2 <= k <= n <= 255`, else
/// `BadSplit`. The coefficients are ONE draw of `32 (k - 1)` bytes from `ent`; on an entropy
/// failure no share exists. Shares are at `x = 1, 2, ... n`.
///
/// Caller: INT-S15-1 (account setup: `split(&code, 2, 3, ent)`; a new split whenever the contacts
/// change).
pub fn split(code: &StrongCode, k: u8, n: u8, ent: &mut dyn Entropy) -> Result<Vec<CodeShare>, StrongError> {
    if k < 2 || k > n {
        return Err(StrongError::Code(RecoveryError::BadSplit));
    }
    let degree = usize::from(k - 1);
    let mut coefficients = Zeroizing::new(vec![0u8; CODE_BYTES * degree]);
    ent.fill(coefficients.as_mut_slice()).map_err(StrongError::Entropy)?;
    let split_id = code.check_value();
    let mut shares = Vec::with_capacity(usize::from(n));
    for x in 1..=n {
        let mut y = Secret::<CODE_BYTES>::from_bytes([0u8; CODE_BYTES]);
        for ((out, constant), own) in y.expose_mut().iter_mut().zip(code.0.expose().iter()).zip(coefficients.chunks_exact(degree)) {
            // Horner's rule from the highest power down to the first, then one more factor x.
            let tail = own.iter().rev().fold(0u8, |acc, &c| gf_mul(acc, x) ^ c);
            *out = gf_mul(tail, x) ^ *constant;
        }
        shares.push(CodeShare { x, k, n, y, split_id });
    }
    Ok(shares)
}

/// The code of `shares` (the shares of ONE split, at least its threshold of them): Lagrange's
/// interpolation at 0, checked against the split id.
///
/// The checks run in this order, each its own error: no share at all (`NotEnough`); a share that
/// cannot come from a split (`ShareIndex`, `BadShare`); shares of different splits (`MixedSplits`);
/// the same index twice (`DuplicateShare`); fewer shares than the threshold (`NotEnough`: never a
/// wrong code); and last, that the recombination has the check value the shares carry
/// (`CheckMismatch`: a mistyped or changed share is found here, before Argon2id is paid for).
///
/// Caller: INT-S15-1 (the recovery screen: two contacts' answers give the code).
pub fn combine(shares: &[CodeShare]) -> Result<StrongCode, StrongError> {
    let Some(first) = shares.first() else {
        return Err(StrongError::Code(RecoveryError::NotEnough));
    };
    for share in shares {
        share.check()?;
    }
    if shares.iter().any(|share| share.split_id != first.split_id || share.k != first.k || share.n != first.n) {
        return Err(StrongError::Code(RecoveryError::MixedSplits));
    }
    let mut seen = [false; 256];
    for share in shares {
        let slot = seen.get_mut(usize::from(share.x)).ok_or(StrongError::Code(RecoveryError::BadShare))?;
        if *slot {
            return Err(StrongError::Code(RecoveryError::DuplicateShare));
        }
        *slot = true;
    }
    if shares.len() < usize::from(first.k) {
        return Err(StrongError::Code(RecoveryError::NotEnough));
    }
    let mut secret = Secret::<CODE_BYTES>::from_bytes([0u8; CODE_BYTES]);
    for share in shares {
        // The Lagrange basis polynomial of this share at 0: the product of x_j / (x_i + x_j).
        let (numerator, denominator) = shares
            .iter()
            .filter(|other| other.x != share.x)
            .fold((1u8, 1u8), |(n, d), other| (gf_mul(n, other.x), gf_mul(d, share.x ^ other.x)));
        let weight = gf_mul(numerator, gf_inv(denominator));
        for (out, y) in secret.expose_mut().iter_mut().zip(share.y.expose().iter()) {
            *out ^= gf_mul(*y, weight);
        }
    }
    let code = StrongCode(secret);
    if code.check_value() != first.split_id {
        return Err(StrongError::Code(RecoveryError::CheckMismatch));
    }
    Ok(code)
}

/// Seals a share to a contact's KEM key as a strong wrap, for the context `recovery/<member>/share`,
/// signed by the device `signer`.
///
/// Caller: INT-S15-1 (account setup: one call per trusted contact).
pub fn seal_share(
    policy: &Policy,
    share: &CodeShare,
    to: &KemPublic,
    ctx: &Ctx,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    require_method(ctx, RecoveryMethod::Share)?;
    let bytes = share.to_bytes();
    wrap(policy, &Target { to, ctx }, &bytes, signer, ent)
}

/// Opens a share with the contact's strong keys. The signer is verified through `dir` at `at`
/// before anything is decrypted.
///
/// Caller: INT-S15-1 (a contact answers a request for recovery).
pub fn open_share(
    policy: &Policy,
    envelope: &StrongEnvelope,
    keys: &StrongKeys,
    expect: &Ctx,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<CodeShare, StrongError> {
    require_method(expect, RecoveryMethod::Share)?;
    let bytes = open(policy, envelope, keys, expect, dir, at)?;
    CodeShare::from_bytes(&bytes)
}
