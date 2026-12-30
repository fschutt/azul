//! Signatures and signature SETS.
//!
//! A set names a SUITE (a numbered bundle of components, for example suite 3 = Ed25519 and
//! ML-DSA-87, both required) and carries one record per component. A verifier takes a policy
//! (its accept list). A missing or unchecked required component, an unknown suite or an unknown
//! algorithm makes the result "unverified" ([`Verdict`]), never absent and never silently trusted;
//! the record is kept. The signed bytes ([`preimage`]) carry the format number, the suite id, the
//! domain, and the algorithm, version and key id of EVERY component, so a component cannot be
//! stripped from a set and replayed under a weaker suite. A stronger signature later is a second
//! set beside the first (history is not rewritten); [`verify_any`] takes the best.
//!
//! Every secret key is a seed (Ed25519 32 bytes, ML-DSA 32, SLH-DSA-SHAKE-256s 96). Signing is
//! hedged: ML-DSA and SLH-DSA take 32 fresh random bytes from the [`Rng`].
//!
//! The preimage is byte for byte the one `azlin-forge` wrote first (`AZXSIG`, format 1).

use ed25519_dalek::Signer as _;
use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::header::{Header, Kind, HEADER_BYTES};
use crate::ids::{component_key_id, AlgId, Component, KeyId, SuiteId, ED25519, KEY_ID_BYTES, ML_DSA_65, ML_DSA_87, SLH_DSA_SHAKE_256S};
use crate::limits::{cap, Limits};
use crate::policy::Policy;
use crate::registry::{self, Status, Suite};
use crate::rng::Rng;

/// The layout version of a binary signature set.
pub const SIGSET_FMT_VER: u8 = 1;

/// Whether this build can sign and verify with the signature algorithm `alg`.
#[must_use]
pub fn sig_implemented(alg: AlgId) -> bool {
    sig_info(alg).is_some()
}

#[derive(Debug, Clone, Copy)]
struct SigInfo {
    public_len: usize,
    secret_len: usize,
    sig_len: usize,
}

fn sig_info(alg: AlgId) -> Option<SigInfo> {
    match alg {
        ED25519 => Some(SigInfo { public_len: 32, secret_len: 32, sig_len: 64 }),
        ML_DSA_65 => Some(SigInfo { public_len: 1952, secret_len: 32, sig_len: 3309 }),
        ML_DSA_87 => Some(SigInfo { public_len: 2592, secret_len: 32, sig_len: 4627 }),
        SLH_DSA_SHAKE_256S => Some(SigInfo { public_len: 64, secret_len: 96, sig_len: 29792 }),
        _ => None,
    }
}

/// One signature, detached from what it signs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigRecord {
    pub alg: AlgId,
    pub ver: u16,
    /// Which key signed: [`component_key_id`] of the signer's component public key.
    pub key_id: KeyId,
    pub bytes: Vec<u8>,
}

/// A signature set: the suite and one record per component. Sets sit beside each other; a later,
/// stronger one never replaces an earlier one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigSet {
    pub suite: SuiteId,
    pub records: Vec<SigRecord>,
}

/// A public key of one component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyKey {
    pub alg: AlgId,
    pub ver: u16,
    pub public: Vec<u8>,
}

impl VerifyKey {
    /// The key id every record of this key carries.
    #[must_use]
    pub fn key_id(&self) -> KeyId {
        component_key_id(Component::new(self.alg, self.ver), &self.public)
    }
}

/// The public keys of a signer under a suite, one per component, in the suite's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyKeys {
    pub suite: SuiteId,
    pub parts: Vec<VerifyKey>,
}

impl VerifyKeys {
    /// The key id of the whole bundle (for headers): `SHA-384(suite || every public key)[..16]`.
    #[must_use]
    pub fn bundle_id(&self) -> KeyId {
        let mut bundle = Vec::new();
        for part in &self.parts {
            bundle.extend_from_slice(&part.public);
        }
        KeyId::of_bundle(self.suite, &bundle)
    }
}

impl VerifyKeys {
    /// The public keys one after the other, in the suite's order: the bundle a roster record
    /// carries. [`VerifyKeys::from_bytes`] reads it back. The sizes come from the suite.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.parts.iter().map(|p| p.public.len()).sum());
        for part in &self.parts {
            out.extend_from_slice(&part.public);
        }
        out
    }

    /// Splits a bundle of [`VerifyKeys::to_bytes`] under `suite`. The key bytes are not checked
    /// to be points; a verification with a key that is none fails.
    ///
    /// # Errors
    ///
    /// `UnknownSuite`, `Unsupported`, `Malformed("sig-public-length")` when the length is not the
    /// sum of the suite's components.
    pub fn from_bytes(suite: SuiteId, bytes: &[u8]) -> Result<VerifyKeys, CryptoError> {
        let s = signing_suite(suite)?;
        let mut rest = bytes;
        let mut parts = Vec::with_capacity(s.sig.len());
        for component in s.sig {
            let info = sig_info(component.alg).ok_or(CryptoError::UnknownAlg(component.alg.0))?;
            let (head, tail) = rest.split_at_checked(info.public_len).ok_or(CryptoError::Malformed("sig-public-length"))?;
            parts.push(VerifyKey { alg: component.alg, ver: component.ver, public: head.to_vec() });
            rest = tail;
        }
        if !rest.is_empty() {
            return Err(CryptoError::Malformed("sig-public-length"));
        }
        Ok(VerifyKeys { suite, parts })
    }
}

/// The bytes of a public key bundle under `suite` (the sizes of its components added): 2,624
/// for suite 3. A caller that stores or limits a bundle takes the number from here.
///
/// # Errors
///
/// `UnknownSuite`, `Unsupported`.
pub fn sig_public_len(suite: SuiteId) -> Result<usize, CryptoError> {
    let s = signing_suite(suite)?;
    let mut total = 0usize;
    for component in s.sig {
        total += sig_info(component.alg).ok_or(CryptoError::UnknownAlg(component.alg.0))?.public_len;
    }
    Ok(total)
}

/// The bytes of the binary form of a signature set under `suite` ([`SigSet::to_bytes`]): the AZX
/// header, the record count, and per component its record frame and its signature. 4,765 for
/// suite 3 and 34,581 for suite 4. A caller that caps a signature field takes the number from
/// here, never from a constant of its own.
///
/// # Errors
///
/// `UnknownSuite`, `Unsupported`.
pub fn sigset_len(suite: SuiteId) -> Result<usize, CryptoError> {
    let s = signing_suite(suite)?;
    let mut total = HEADER_BYTES + 2;
    for component in s.sig {
        let info = sig_info(component.alg).ok_or(CryptoError::UnknownAlg(component.alg.0))?;
        total += 4 + KEY_ID_BYTES + 4 + info.sig_len;
    }
    Ok(total)
}

/// The longest binary signature set of a suite that an ordinary record may carry: the largest
/// [`sigset_len`] over the suites that sign and are not for roots only (4,765 today). A suite that
/// is added to the registry changes it, so a cap that follows this number follows the registry.
#[must_use]
pub fn sigset_len_max() -> usize {
    registry::suites().iter().filter(|s| !s.root_only).filter_map(|s| sigset_len(s.id).ok()).max().unwrap_or(0)
}

/// Resolves a key id to a public key (a team's member table, the forge's accepted keys).
pub trait KeyDirectory {
    fn key(&self, id: &KeyId) -> Option<VerifyKey>;
}

impl KeyDirectory for VerifyKeys {
    fn key(&self, id: &KeyId) -> Option<VerifyKey> {
        self.parts.iter().find(|p| p.key_id() == *id).cloned()
    }
}

impl KeyDirectory for [VerifyKey] {
    fn key(&self, id: &KeyId) -> Option<VerifyKey> {
        self.iter().find(|p| p.key_id() == *id).cloned()
    }
}

impl KeyDirectory for Vec<VerifyKey> {
    fn key(&self, id: &KeyId) -> Option<VerifyKey> {
        self.as_slice().key(id)
    }
}

struct SigPart {
    component: Component,
    seed: Zeroizing<Vec<u8>>,
    public: Vec<u8>,
}

/// The secret signing keys of a signer under a suite. Wiped on drop, never printed.
pub struct SigningKeys {
    suite: SuiteId,
    parts: Vec<SigPart>,
}

impl core::fmt::Debug for SigningKeys {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "SigningKeys(suite {}, ..)", self.suite)
    }
}

fn signing_suite(id: SuiteId) -> Result<&'static Suite, CryptoError> {
    let suite = registry::suite(id)?;
    if suite.can_sign() {
        Ok(suite)
    } else {
        Err(CryptoError::Unsupported { suite: id, what: "signature" })
    }
}

impl SigningKeys {
    /// The suite.
    #[must_use]
    pub fn suite(&self) -> SuiteId {
        self.suite
    }

    /// The public keys.
    #[must_use]
    pub fn verify_keys(&self) -> VerifyKeys {
        VerifyKeys {
            suite: self.suite,
            parts: self.parts.iter().map(|p| VerifyKey { alg: p.component.alg, ver: p.component.ver, public: p.public.clone() }).collect(),
        }
    }

    /// The seeds' concatenation, in the suite's order. Store it only sealed.
    ///
    /// The buffer has its whole length before the first byte is written. A buffer that grows moves
    /// to another place, and the old place keeps the seed of Ed25519 in memory that nobody wipes.
    #[must_use]
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(self.parts.iter().map(|part| part.seed.len()).sum()));
        for part in &self.parts {
            out.extend_from_slice(&part.seed);
        }
        out
    }

    /// Rebuilds the keys from the seeds' concatenation.
    ///
    /// # Errors
    ///
    /// `UnknownSuite`, `Unsupported`, `Malformed("sig-secret-length")`.
    pub fn from_bytes(suite: SuiteId, bytes: &[u8]) -> Result<SigningKeys, CryptoError> {
        let s = signing_suite(suite)?;
        let mut rest = bytes;
        let mut parts = Vec::with_capacity(s.sig.len());
        for component in s.sig {
            let info = sig_info(component.alg).ok_or(CryptoError::UnknownAlg(component.alg.0))?;
            let (head, tail) = rest.split_at_checked(info.secret_len).ok_or(CryptoError::Malformed("sig-secret-length"))?;
            let public = comp_public(component.alg, head)?;
            parts.push(SigPart { component: *component, seed: Zeroizing::new(head.to_vec()), public });
            rest = tail;
        }
        if !rest.is_empty() {
            return Err(CryptoError::Malformed("sig-secret-length"));
        }
        Ok(SigningKeys { suite, parts })
    }
}

/// The suite a new signature uses by default: the strongest recommended suite that signs, a root
/// suite (with SLH-DSA) only when `root`.
#[must_use]
pub fn default_suite(root: bool) -> SuiteId {
    registry::default_suite(root, false, true).map_or(registry::SUITE_STRONG_1024, |s| s.id)
}

/// Makes a signer's key pair under `suite`, drawing the randomness component by component.
///
/// # Errors
///
/// `UnknownSuite`, `Unsupported`, `Rng`.
pub fn sig_keygen(suite: SuiteId, rng: &mut dyn Rng) -> Result<(VerifyKeys, SigningKeys), CryptoError> {
    let s = signing_suite(suite)?;
    let mut parts = Vec::with_capacity(s.sig.len());
    for component in s.sig {
        let info = sig_info(component.alg).ok_or(CryptoError::UnknownAlg(component.alg.0))?;
        let mut seed = Zeroizing::new(vec![0u8; info.secret_len]);
        rng.fill(&mut seed)?;
        let public = comp_public(component.alg, &seed)?;
        parts.push(SigPart { component: *component, seed, public });
    }
    let keys = SigningKeys { suite, parts };
    Ok((keys.verify_keys(), keys))
}

fn put_len16(out: &mut Vec<u8>, bytes: &[u8]) {
    let len = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(bytes.get(..usize::from(len)).unwrap_or_default());
}

/// The bytes every component of a set signs. It carries the format number, the suite id, the
/// domain, the algorithm, version and key id of EVERY component, and the message, each with its
/// length. `parts` is in the suite's component order; the key id is written as its 32 lowercase
/// hex digits (the forge's form).
#[must_use]
pub fn preimage(domain: &str, suite: SuiteId, parts: &[(Component, KeyId)], message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + domain.len() + message.len() + parts.len() * 48);
    out.extend_from_slice(b"AZXSIG");
    out.push(1);
    out.extend_from_slice(&suite.0.to_be_bytes());
    put_len16(&mut out, domain.as_bytes());
    out.extend_from_slice(&u16::try_from(parts.len()).unwrap_or(u16::MAX).to_be_bytes());
    for (component, key_id) in parts {
        out.extend_from_slice(&component.alg.0.to_be_bytes());
        out.extend_from_slice(&component.ver.to_be_bytes());
        put_len16(&mut out, key_id.to_hex().as_bytes());
    }
    out.extend_from_slice(&(message.len() as u64).to_be_bytes());
    out.extend_from_slice(message);
    out
}

/// Signs `message` under `domain` with every component of the keys' suite.
///
/// # Errors
///
/// `Refused` when the policy may not write under the suite (a deprecated or too weak one), caps
/// (`TooLarge`), `Rng`.
pub fn sign(policy: &Policy, keys: &SigningKeys, domain: &str, message: &[u8], rng: &mut dyn Rng) -> Result<SigSet, CryptoError> {
    cap("message", message.len(), policy.limits.max_message)?;
    cap("domain", domain.len(), policy.limits.max_domain)?;
    let suite = signing_suite(keys.suite)?;
    policy.admit_produce(suite, None)?;
    let parts: Vec<(Component, KeyId)> = keys.parts.iter().map(|p| (p.component, component_key_id(p.component, &p.public))).collect();
    let signed = preimage(domain, keys.suite, &parts, message);
    let mut records = Vec::with_capacity(parts.len());
    for (part, (component, key_id)) in keys.parts.iter().zip(&parts) {
        let bytes = comp_sign(component.alg, &part.seed, &signed, rng)?;
        records.push(SigRecord { alg: component.alg, ver: component.ver, key_id: *key_id, bytes });
    }
    Ok(SigSet { suite: keys.suite, records })
}

/// Adds a set under another suite beside the existing ones (history is not rewritten): the
/// "second sidecar" of a transition. The new set signs the same domain and message.
///
/// # Errors
///
/// As [`sign`].
pub fn countersign(
    policy: &Policy,
    mut sets: Vec<SigSet>,
    keys: &SigningKeys,
    domain: &str,
    message: &[u8],
    rng: &mut dyn Rng,
) -> Result<Vec<SigSet>, CryptoError> {
    sets.push(sign(policy, keys, domain, message, rng)?);
    Ok(sets)
}

/// Why a set is "unverified". Never a reason to drop the record. Later is further along the road
/// to a verification, so the largest reason of a failed set is the most informative one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reason {
    /// There is no signature at all.
    NoSignature,
    /// The suite is not in this build's registry.
    UnknownSuite,
    /// The policy does not accept this suite.
    NotAccepted,
    /// A required component has no record in the set.
    MissingComponent,
    /// A component's algorithm is not implemented in this build.
    NoVerifier,
    /// A record or key is larger than the caps allow.
    TooLarge,
    /// The key is not in the key directory, or is of another algorithm.
    UnknownKey,
    /// The signature does not match.
    BadSignature,
}

/// The details of an unverified result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub reason: Reason,
    /// Components that could not be checked (missing, or no verifier in this build).
    pub unchecked: Vec<AlgId>,
    /// Components that were checked and failed.
    pub failed: Vec<AlgId>,
}

impl Failure {
    fn only(reason: Reason) -> Self {
        Failure { reason, unchecked: Vec::new(), failed: Vec::new() }
    }
}

/// A verified set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verified {
    pub suite: SuiteId,
    /// The suite's strength (larger is stronger).
    pub level: u8,
    /// False means "classical only": the UI and the log say so.
    pub post_quantum: bool,
}

/// The judgement on signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Verified(Verified),
    Unverified(Failure),
}

impl Verdict {
    /// Whether the set verified.
    #[must_use]
    pub fn is_verified(&self) -> bool {
        matches!(self, Verdict::Verified(_))
    }
}

/// Judges one signature set. Every component of the suite must have a record, an implementation,
/// a known key and a good signature; else the set is unverified and says which components could
/// not be checked and which failed. Records beyond the suite's components are carried and ignored
/// (a later component can sit beside them).
#[must_use]
pub fn verify(policy: &Policy, dir: &dyn KeyDirectory, domain: &str, message: &[u8], set: &SigSet) -> Verdict {
    if set.records.is_empty() {
        return Verdict::Unverified(Failure::only(Reason::NoSignature));
    }
    if set.records.len() > policy.limits.max_sig_records
        || message.len() > policy.limits.max_message
        || domain.len() > policy.limits.max_domain
    {
        return Verdict::Unverified(Failure::only(Reason::TooLarge));
    }
    let Ok(suite) = registry::suite(set.suite) else {
        return Verdict::Unverified(Failure::only(Reason::UnknownSuite));
    };
    if suite.status == Status::Forbidden || policy.admit_consume(suite, None).is_err() {
        return Verdict::Unverified(Failure::only(Reason::NotAccepted));
    }
    // One record per component, in the suite's order.
    let mut found: Vec<(Component, &SigRecord)> = Vec::new();
    let mut failure = Failure::only(Reason::MissingComponent);
    for component in suite.sig {
        match set.records.iter().find(|r| r.alg == component.alg && r.ver == component.ver) {
            Some(record) => found.push((*component, record)),
            None => failure.unchecked.push(component.alg),
        }
    }
    if suite.sig.is_empty() || !failure.unchecked.is_empty() {
        return Verdict::Unverified(failure);
    }
    let parts: Vec<(Component, KeyId)> = found.iter().map(|(c, r)| (*c, r.key_id)).collect();
    let signed = preimage(domain, set.suite, &parts, message);
    let mut failure = Failure::only(Reason::NoSignature);
    for (component, record) in &found {
        if let Err(reason) = check(policy.limits.max_signature, component, record, dir, &signed) {
            failure.reason = failure.reason.max(reason);
            let list = if matches!(reason, Reason::NoVerifier) { &mut failure.unchecked } else { &mut failure.failed };
            list.push(component.alg);
        }
    }
    if failure.unchecked.is_empty() && failure.failed.is_empty() {
        Verdict::Verified(Verified { suite: suite.id, level: suite.strength, post_quantum: suite.sig_post_quantum() })
    } else {
        Verdict::Unverified(failure)
    }
}

fn check(max_signature: usize, component: &Component, record: &SigRecord, dir: &dyn KeyDirectory, signed: &[u8]) -> Result<(), Reason> {
    let info = sig_info(component.alg).ok_or(Reason::NoVerifier)?;
    if record.bytes.len() > max_signature {
        return Err(Reason::TooLarge);
    }
    let key = dir.key(&record.key_id).ok_or(Reason::UnknownKey)?;
    if key.alg != component.alg || key.ver != component.ver {
        return Err(Reason::UnknownKey);
    }
    if key.public.len() != info.public_len || record.bytes.len() != info.sig_len {
        return Err(Reason::BadSignature);
    }
    if comp_verify(component.alg, &key.public, signed, &record.bytes) {
        Ok(())
    } else {
        Err(Reason::BadSignature)
    }
}

/// Judges every set beside one record: the verified one of the highest level, else the most
/// informative failure (or "no signature" for an empty list). A weaker set that stays beside a
/// stronger one never lowers the result.
#[must_use]
pub fn verify_any(policy: &Policy, dir: &dyn KeyDirectory, domain: &str, message: &[u8], sets: &[SigSet]) -> Verdict {
    let mut best: Option<Verified> = None;
    let mut worst = Failure::only(Reason::NoSignature);
    for set in sets {
        match verify(policy, dir, domain, message, set) {
            Verdict::Verified(v) => {
                if best.is_none_or(|b| v.level > b.level) {
                    best = Some(v);
                }
            }
            Verdict::Unverified(f) => {
                if f.reason >= worst.reason {
                    worst = f;
                }
            }
        }
    }
    match best {
        Some(v) => Verdict::Verified(v),
        None => Verdict::Unverified(worst),
    }
}

// ---- binary form of a set (kind 2) ------------------------------------------------------------

impl SigSet {
    /// The binary form: the AZX header (kind 2, key id of the first record), a record count (u16),
    /// then per record: alg u16, ver u16, key id 16, length u32, bytes. All big endian.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let first = self.records.first().map_or(KeyId::NONE, |r| r.key_id);
        let mut out = Header::new(Kind::SignatureSet, SIGSET_FMT_VER, self.suite, first).to_bytes().to_vec();
        out.extend_from_slice(&u16::try_from(self.records.len()).unwrap_or(u16::MAX).to_be_bytes());
        for record in &self.records {
            out.extend_from_slice(&record.alg.0.to_be_bytes());
            out.extend_from_slice(&record.ver.to_be_bytes());
            out.extend_from_slice(&record.key_id.0);
            out.extend_from_slice(&(record.bytes.len() as u32).to_be_bytes());
            out.extend_from_slice(&record.bytes);
        }
        out
    }

    /// Reads the binary form. An unknown suite or algorithm is NOT an error here: the record is
    /// kept and judged "unverified" by [`verify`].
    ///
    /// # Errors
    ///
    /// `Malformed` for a bad layout, `TooLarge` over the caps in `limits`.
    pub fn from_bytes(bytes: &[u8], limits: &Limits) -> Result<SigSet, CryptoError> {
        let header = Header::from_bytes(bytes).map_err(|_| CryptoError::Malformed("sigset-header"))?;
        if header.kind != Kind::SignatureSet || header.fmt_ver == 0 || header.fmt_ver > SIGSET_FMT_VER {
            return Err(CryptoError::Malformed("sigset-header"));
        }
        let mut rest = bytes.get(HEADER_BYTES..).ok_or(CryptoError::Malformed("sigset-short"))?;
        let (count, tail) = take(rest, 2)?;
        rest = tail;
        let count = usize::from(u16::from_be_bytes([count[0], count[1]]));
        cap("sig-records", count, limits.max_sig_records)?;
        let mut records = Vec::with_capacity(count);
        for _ in 0..count {
            let (head, tail) = take(rest, 4 + KEY_ID_BYTES + 4)?;
            let alg = AlgId(u16::from_be_bytes([head[0], head[1]]));
            let ver = u16::from_be_bytes([head[2], head[3]]);
            let mut key_id = [0u8; KEY_ID_BYTES];
            key_id.copy_from_slice(&head[4..4 + KEY_ID_BYTES]);
            let off = 4 + KEY_ID_BYTES;
            let len = u32::from_be_bytes([head[off], head[off + 1], head[off + 2], head[off + 3]]) as usize;
            cap("signature", len, limits.max_signature)?;
            let (body, tail) = take(tail, len)?;
            records.push(SigRecord { alg, ver, key_id: KeyId(key_id), bytes: body.to_vec() });
            rest = tail;
        }
        if !rest.is_empty() {
            return Err(CryptoError::Malformed("sigset-trailing"));
        }
        // the header names the key once more. Two names would be two readings of one set
        if header.key_id != records.first().map_or(KeyId::NONE, |r: &SigRecord| r.key_id) {
            return Err(CryptoError::Malformed("sigset-key-id"));
        }
        Ok(SigSet { suite: header.suite, records })
    }
}

fn take(bytes: &[u8], len: usize) -> Result<(&[u8], &[u8]), CryptoError> {
    bytes.split_at_checked(len).ok_or(CryptoError::Malformed("sigset-short"))
}

// ---- component operations ---------------------------------------------------------------------

fn comp_public(alg: AlgId, seed: &[u8]) -> Result<Vec<u8>, CryptoError> {
    match alg {
        ED25519 => {
            let array: [u8; 32] = seed.try_into().map_err(|_| CryptoError::BadKey("ed25519-seed-length"))?;
            Ok(ed25519_dalek::SigningKey::from_bytes(&array).verifying_key().to_bytes().to_vec())
        }
        ML_DSA_65 => mldsa_public::<ml_dsa::MlDsa65>(seed),
        ML_DSA_87 => mldsa_public::<ml_dsa::MlDsa87>(seed),
        SLH_DSA_SHAKE_256S => {
            let sk = slh_key(seed)?;
            let vk: &slh_dsa::VerifyingKey<slh_dsa::Shake256s> = sk.as_ref();
            Ok(vk.to_vec())
        }
        AlgId(other) => Err(CryptoError::UnknownAlg(other)),
    }
}

fn comp_sign(alg: AlgId, seed: &[u8], signed: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, CryptoError> {
    match alg {
        ED25519 => {
            let array: [u8; 32] = seed.try_into().map_err(|_| CryptoError::BadKey("ed25519-seed-length"))?;
            let key = ed25519_dalek::SigningKey::from_bytes(&array);
            Ok(key.sign(signed).to_bytes().to_vec())
        }
        ML_DSA_65 => mldsa_sign::<ml_dsa::MlDsa65>(seed, signed, rng),
        ML_DSA_87 => mldsa_sign::<ml_dsa::MlDsa87>(seed, signed, rng),
        SLH_DSA_SHAKE_256S => {
            let sk = slh_key(seed)?;
            let mut rnd = Zeroizing::new([0u8; 32]);
            rng.fill(&mut *rnd)?;
            let sig = sk.try_sign_with_context(signed, &[], Some(&rnd[..])).map_err(|_| CryptoError::BadKey("slh-dsa-sign"))?;
            Ok(sig.to_vec())
        }
        AlgId(other) => Err(CryptoError::UnknownAlg(other)),
    }
}

fn comp_verify(alg: AlgId, public: &[u8], signed: &[u8], signature: &[u8]) -> bool {
    match alg {
        ED25519 => {
            let (Ok(public), Ok(sig)) = (<[u8; 32]>::try_from(public), <[u8; 64]>::try_from(signature)) else { return false };
            let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(&public) else { return false };
            key.verify_strict(signed, &ed25519_dalek::Signature::from_bytes(&sig)).is_ok()
        }
        ML_DSA_65 => mldsa_verify::<ml_dsa::MlDsa65>(public, signed, signature),
        ML_DSA_87 => mldsa_verify::<ml_dsa::MlDsa87>(public, signed, signature),
        SLH_DSA_SHAKE_256S => slh_shake_256s_verify_ctx(public, signed, &[], signature),
        AlgId(_) => false,
    }
}

fn mldsa_public<P: ml_dsa::MlDsaParams>(seed: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let seed = ml_dsa::Seed::try_from(seed).map_err(|_| CryptoError::BadKey("mldsa-seed-length"))?;
    let key = ml_dsa::ExpandedSigningKey::<P>::from_seed(&seed);
    Ok(key.verifying_key().encode().as_slice().to_vec())
}

fn mldsa_sign<P: ml_dsa::MlDsaParams>(seed: &[u8], signed: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, CryptoError> {
    let seed = ml_dsa::Seed::try_from(seed).map_err(|_| CryptoError::BadKey("mldsa-seed-length"))?;
    let key = ml_dsa::ExpandedSigningKey::<P>::from_seed(&seed);
    let mut rnd = Zeroizing::new([0u8; 32]);
    rng.fill(&mut *rnd)?;
    let hedge = ml_dsa::B32::from(*rnd);
    // FIPS 204 ML-DSA.Sign with an empty context: M' = 0x00 || 0x00 || M.
    let sig = key.sign_internal(&[&[0u8, 0u8], signed], &hedge);
    Ok(sig.encode().as_slice().to_vec())
}

fn mldsa_verify<P: ml_dsa::MlDsaParams>(public: &[u8], signed: &[u8], signature: &[u8]) -> bool {
    mldsa_verify_ctx::<P>(public, signed, &[], signature)
}

/// FIPS 204 `ML-DSA.Verify` with a context string. The signature sets use an empty context (the
/// domain is in the preimage); the NIST vectors have contexts, so the tests call this.
pub(crate) fn mldsa_verify_ctx<P: ml_dsa::MlDsaParams>(public: &[u8], message: &[u8], ctx: &[u8], signature: &[u8]) -> bool {
    let Ok(encoded) = ml_dsa::EncodedVerifyingKey::<P>::try_from(public) else { return false };
    let key = ml_dsa::VerifyingKey::<P>::decode(&encoded);
    let Ok(encoded_sig) = ml_dsa::EncodedSignature::<P>::try_from(signature) else { return false };
    let Some(sig) = ml_dsa::Signature::<P>::decode(&encoded_sig) else { return false };
    key.verify_with_context(message, ctx, &sig)
}

/// FIPS 205 `slh_verify` for SLH-DSA-SHAKE-256s with a context string (see [`mldsa_verify_ctx`]).
pub(crate) fn slh_shake_256s_verify_ctx(public: &[u8], message: &[u8], ctx: &[u8], signature: &[u8]) -> bool {
    let Ok(vk) = slh_dsa::VerifyingKey::<slh_dsa::Shake256s>::try_from(public) else { return false };
    let Ok(sig) = slh_dsa::Signature::<slh_dsa::Shake256s>::try_from(signature) else { return false };
    vk.try_verify_with_context(message, ctx, &sig).is_ok()
}

fn slh_key(seed: &[u8]) -> Result<slh_dsa::SigningKey<slh_dsa::Shake256s>, CryptoError> {
    if seed.len() != 96 {
        return Err(CryptoError::BadKey("slh-dsa-seed-length"));
    }
    Ok(slh_dsa::SigningKey::<slh_dsa::Shake256s>::slh_keygen_internal(&seed[..32], &seed[32..64], &seed[64..96]))
}

#[cfg(test)]
#[path = "sig_test.rs"]
mod sig_test;

#[cfg(test)]
#[path = "sig_bundle_test.rs"]
mod sig_bundle_test;

#[cfg(test)]
#[path = "sig_len_test.rs"]
mod sig_len_test;
