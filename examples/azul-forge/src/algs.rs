//! The algorithm ids, versions and suites of everything the forge signs, hashes or keys.
//!
//! ONE NUMBER SPACE. The ids are the ones of the crypto audit (briefs/crypto_audit_2026-12-09.md,
//! section 0.3): signatures 1 to 4, hashes 32 to 36; KEMs (16 to 22), AEADs (48, 49) and the
//! password hash (64) are reserved there and not used here. This table is a small copy that
//! `azul-crypto` replaces later. No number changes when it does.
//!
//! RULE: no algorithm is hard-coded in a stored or wire format. A signature, a key and a hash each
//! carry an algorithm id (signatures and keys also a version). Nothing has a fixed size: a key may
//! be 2,592 bytes (ML-DSA-87) and a signature 4,627 (ML-DSA-87) or 29,792 (SLH-DSA-SHAKE-256s), so
//! every field is a vector with a cap that says so ([`crate::limits`]).
//!
//! SIGNATURE SETS. A signature set names a SUITE (a numbered bundle of components, for example
//! suite 3 = Ed25519 and ML-DSA-87, both required) and carries one record per component. A verifier
//! takes a list of accepted suites ([`AcceptList`]). A missing or unchecked required component, an
//! unknown suite or an unknown algorithm makes the result "unverified" ([`Verdict`]), never absent
//! and never silently trusted; the record is kept. The signed bytes ([`preimage`]) carry the suite
//! id, the domain and the key id of every component, so a component cannot be stripped from a set
//! and replayed under a weaker suite. A stronger signature later is a second set beside the first
//! (history is not rewritten); [`judge_all`] takes the best.
//!
//! STRENGTH RULE (owner, 2026-12-09): the strongest parameter set by default; a weaker one only for
//! compatibility with a peer that cannot do better, never for cost. New sets use the recommended
//! suites only; the weaker suites (1 deprecated, 2 compatibility) are accepted only when the
//! policy's owner adds them by name ([`AcceptList::with_compatibility`]). The result says
//! "classical only" when no verified component is post-quantum.

use serde::{Deserialize, Serialize};

use crate::limits::{MAX_DIGEST_BYTES, MAX_KEY_BYTES, MAX_KEY_ID_LEN, MAX_SIGNATURE_BYTES};

/// How strong an algorithm's parameter set is, by the strength rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Strength {
    /// A weaker parameter set, or one that is not for new ids: accepted for a peer that cannot do
    /// better, never produced by default.
    Compatibility,
    /// The strongest parameter set of its family; the default.
    Strongest,
}

/// An algorithm's id on the wire. A number, so a name can change and an id cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AlgId(pub u16);

/// Ed25519 (classical only; one parameter set).
pub const ED25519: AlgId = AlgId(1);
/// ML-DSA-65 (FIPS 204). A weaker set: for a peer that offers nothing larger.
pub const ML_DSA_65: AlgId = AlgId(2);
/// ML-DSA-87 (FIPS 204, the strongest set).
pub const ML_DSA_87: AlgId = AlgId(3);
/// SLH-DSA-SHAKE-256s (FIPS 205; for root keys).
pub const SLH_DSA_SHAKE_256S: AlgId = AlgId(4);
/// SHA-256.
pub const SHA256: AlgId = AlgId(32);
/// SHA-384: the default hash of new ids.
pub const SHA384: AlgId = AlgId(33);
/// SHA-512.
pub const SHA512: AlgId = AlgId(34);
/// SHA3-512.
pub const SHA3_512: AlgId = AlgId(35);
/// BLAKE3-256: keyed and KDF uses only, never a public id.
pub const BLAKE3_256: AlgId = AlgId(36);

/// One signature algorithm of the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SigAlgInfo {
    pub id: AlgId,
    pub name: &'static str,
    pub strength: Strength,
    /// Whether a signature of this algorithm survives a quantum computer.
    pub post_quantum: bool,
}

/// The signature registry. Ids are never reused.
pub static SIG_ALGS: [SigAlgInfo; 4] = [
    SigAlgInfo {
        id: ED25519,
        name: "Ed25519",
        strength: Strength::Strongest,
        post_quantum: false,
    },
    SigAlgInfo {
        id: ML_DSA_65,
        name: "ML-DSA-65",
        strength: Strength::Compatibility,
        post_quantum: true,
    },
    SigAlgInfo {
        id: ML_DSA_87,
        name: "ML-DSA-87",
        strength: Strength::Strongest,
        post_quantum: true,
    },
    SigAlgInfo {
        id: SLH_DSA_SHAKE_256S,
        name: "SLH-DSA-SHAKE-256s",
        strength: Strength::Strongest,
        post_quantum: true,
    },
];

/// The registry entry of the signature algorithm `id`; `None` for an id this build has never
/// heard of (or a hash id).
#[must_use]
pub fn sig_alg(id: AlgId) -> Option<&'static SigAlgInfo> {
    SIG_ALGS.iter().find(|info| info.id == id)
}

/// One hash algorithm of the registry (the id of a content-addressed record starts with it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HashAlgInfo {
    pub id: AlgId,
    pub name: &'static str,
    pub strength: Strength,
    /// The digest length in bytes.
    pub digest_len: usize,
    /// Whether a NEW public id may use it. A hash that is not for ids stays readable.
    pub for_ids: bool,
}

/// The hash registry.
pub static HASH_ALGS: [HashAlgInfo; 5] = [
    HashAlgInfo {
        id: SHA256,
        name: "SHA-256",
        strength: Strength::Compatibility,
        digest_len: 32,
        for_ids: false,
    },
    HashAlgInfo {
        id: SHA384,
        name: "SHA-384",
        strength: Strength::Strongest,
        digest_len: 48,
        for_ids: true,
    },
    HashAlgInfo {
        id: SHA512,
        name: "SHA-512",
        strength: Strength::Strongest,
        digest_len: 64,
        for_ids: true,
    },
    HashAlgInfo {
        id: SHA3_512,
        name: "SHA3-512",
        strength: Strength::Strongest,
        digest_len: 64,
        for_ids: true,
    },
    HashAlgInfo {
        id: BLAKE3_256,
        name: "BLAKE3-256",
        strength: Strength::Compatibility,
        digest_len: 32,
        for_ids: false,
    },
];

/// The place of SHA-384 in [`HASH_ALGS`] (a test pins it).
const DEFAULT_HASH_INDEX: usize = 1;

/// The registry entry of the hash `id`.
#[must_use]
pub fn hash_alg(id: AlgId) -> Option<&'static HashAlgInfo> {
    HASH_ALGS.iter().find(|info| info.id == id)
}

/// The hash new content ids use: SHA-384 (collision resistance of 192 bits, which public ids need).
#[must_use]
pub fn default_hash() -> &'static HashAlgInfo {
    &HASH_ALGS[DEFAULT_HASH_INDEX]
}

/// A content id: the algorithm's id and the digest. The algorithm is part of the id, so a later
/// hash can be accepted without rewriting the old ones.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HashId {
    pub alg: AlgId,
    pub digest: Vec<u8>,
}

impl HashId {
    /// Whether the digest has the length its algorithm says and is not absurdly long. An algorithm
    /// this build does not know passes the length check (it is carried, not judged).
    #[must_use]
    pub fn well_formed(&self) -> bool {
        self.digest.len() <= MAX_DIGEST_BYTES
            && hash_alg(self.alg).is_none_or(|info| info.digest_len == self.digest.len())
    }

    /// Whether this algorithm may be used for an id written today (not only read).
    #[must_use]
    pub fn is_for_new_ids(&self) -> bool {
        hash_alg(self.alg).is_some_and(|info| info.for_ids)
    }
}

/// One `(algorithm, version)` component of a suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Component {
    pub alg: AlgId,
    /// The version of the algorithm's encoding or parameters (1 today).
    pub ver: u16,
}

impl Component {
    #[must_use]
    pub const fn new(alg: AlgId, ver: u16) -> Self {
        Component { alg, ver }
    }
}

/// Where a suite stands. A deprecated suite is opened and verified, never produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SuiteStatus {
    /// Forbidden everywhere: refused with a diagnostic.
    Forbidden,
    /// Open and verify only.
    Deprecated,
    /// Accepted for a named peer that cannot do better.
    Accepted,
    /// The default for a new write between our own ends.
    Recommended,
}

/// A numbered bundle of signature components (the signature column of the audit's suite table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuiteInfo {
    pub id: u16,
    pub name: &'static str,
    /// The audit's `strength` number, ordered; larger is stronger.
    pub level: u8,
    pub status: SuiteStatus,
    /// For roots only (vault, team-drive and release roots), not for ordinary records.
    pub root_only: bool,
    /// Every one of these must verify. The order is the order of the signed key ids.
    pub components: &'static [Component],
}

impl SuiteInfo {
    /// Whether any component survives a quantum computer.
    #[must_use]
    pub fn post_quantum(&self) -> bool {
        self.components
            .iter()
            .any(|c| sig_alg(c.alg).is_some_and(|info| info.post_quantum))
    }
}

/// The suites of the audit, as far as signatures go. Ids are never reused.
pub static SUITES: [SuiteInfo; 4] = [
    SuiteInfo {
        id: 1,
        name: "classic-v2",
        level: 1,
        status: SuiteStatus::Deprecated,
        root_only: false,
        components: &[Component::new(ED25519, 1)],
    },
    SuiteInfo {
        id: 2,
        name: "hybrid-768",
        level: 2,
        status: SuiteStatus::Accepted,
        root_only: false,
        components: &[Component::new(ED25519, 1), Component::new(ML_DSA_65, 1)],
    },
    SuiteInfo {
        id: 3,
        name: "strong-1024",
        level: 3,
        status: SuiteStatus::Recommended,
        root_only: false,
        components: &[Component::new(ED25519, 1), Component::new(ML_DSA_87, 1)],
    },
    SuiteInfo {
        id: 4,
        name: "root-1024",
        level: 4,
        status: SuiteStatus::Recommended,
        root_only: true,
        components: &[
            Component::new(ED25519, 1),
            Component::new(ML_DSA_87, 1),
            Component::new(SLH_DSA_SHAKE_256S, 1),
        ],
    },
];

/// The suite id of `strong-1024`: what a new record is signed under.
pub const SUITE_STRONG_1024: u16 = 3;

/// The registry entry of the suite `id`.
#[must_use]
pub fn suite(id: u16) -> Option<&'static SuiteInfo> {
    SUITES.iter().find(|s| s.id == id)
}

/// One signature, detached from what it signs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureRecord {
    pub alg: AlgId,
    pub ver: u16,
    /// Which key signed: the first 16 bytes of SHA-384 over the signer's public bundle, as
    /// lowercase hex (`azul-crypto` makes it; the forge does not hash).
    pub key_id: String,
    pub bytes: Vec<u8>,
}

/// A signature set: the suite and one record per component. Sets sit beside each other; a later,
/// stronger one never replaces an earlier one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SigSet {
    pub suite: u16,
    pub records: Vec<SignatureRecord>,
}

/// A public key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRecord {
    pub alg: AlgId,
    pub ver: u16,
    pub key_id: String,
    pub public: Vec<u8>,
}

/// What a verifier accepts: a list of suite ids. Stored in the repository's policy. The default is
/// every recommended suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptList {
    pub suites: Vec<u16>,
}

impl AcceptList {
    /// The default: the recommended suites (3 and 4).
    #[must_use]
    pub fn strongest() -> Self {
        AcceptList {
            suites: SUITES
                .iter()
                .filter(|s| s.status == SuiteStatus::Recommended)
                .map(|s| s.id)
                .collect(),
        }
    }

    /// `self` with a weaker suite added: the owner of the policy chose to accept it for a peer
    /// that cannot do better. A forbidden or an unknown suite is not added.
    #[must_use]
    pub fn with_compatibility(mut self, suite_id: u16) -> Self {
        let allowed = suite(suite_id).is_some_and(|s| s.status != SuiteStatus::Forbidden);
        if allowed && !self.suites.contains(&suite_id) {
            self.suites.push(suite_id);
        }
        self
    }

    /// Whether signature sets of `suite_id` are accepted.
    #[must_use]
    pub fn accepts(&self, suite_id: u16) -> bool {
        self.suites.contains(&suite_id)
    }
}

/// Checks one signature. The forge registers the implementations this build has; the registry
/// above is what is KNOWN, this is what is IMPLEMENTED.
pub trait Verifier: Send + Sync {
    fn alg(&self) -> AlgId;
    fn ver(&self) -> u16;
    /// Whether `signature` is valid for `message` (the [`preimage`]) under `key`.
    fn verify(&self, key: &KeyRecord, message: &[u8], signature: &[u8]) -> bool;
}

/// The verifiers of this build.
#[derive(Default)]
pub struct Verifiers {
    list: Vec<Box<dyn Verifier>>,
}

impl Verifiers {
    /// No verifier: every signature is "unverified".
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// Adds an implementation.
    pub fn add(&mut self, verifier: Box<dyn Verifier>) {
        self.list.push(verifier);
    }

    fn find(&self, alg: AlgId, ver: u16) -> Option<&dyn Verifier> {
        self.list
            .iter()
            .find(|v| v.alg() == alg && v.ver() == ver)
            .map(|v| &**v)
    }

    /// The components this build can check.
    #[must_use]
    pub fn implemented(&self) -> Vec<Component> {
        self.list
            .iter()
            .map(|v| Component::new(v.alg(), v.ver()))
            .collect()
    }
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
    /// The key is not in the key table, or is of another algorithm.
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
        Failure {
            reason,
            unchecked: Vec::new(),
            failed: Vec::new(),
        }
    }
}

/// A verified set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verified {
    pub suite: u16,
    /// The suite's level (larger is stronger).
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

/// The bytes every component of a set signs. It carries the format number, the suite id, the
/// domain, the algorithm, version and key id of EVERY component, and the message, each with its
/// length. A component cannot be stripped or moved under another suite without breaking the others.
/// `parts` is in the suite's component order.
#[must_use]
pub fn preimage(domain: &str, suite_id: u16, parts: &[(Component, &str)], message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + domain.len() + message.len() + parts.len() * 48);
    out.extend_from_slice(b"AZXSIG");
    out.push(1);
    out.extend_from_slice(&suite_id.to_be_bytes());
    put_len16(&mut out, domain.as_bytes());
    out.extend_from_slice(&u16::try_from(parts.len()).unwrap_or(u16::MAX).to_be_bytes());
    for (component, key_id) in parts {
        out.extend_from_slice(&component.alg.0.to_be_bytes());
        out.extend_from_slice(&component.ver.to_be_bytes());
        put_len16(&mut out, key_id.as_bytes());
    }
    out.extend_from_slice(&(message.len() as u64).to_be_bytes());
    out.extend_from_slice(message);
    out
}

/// Appends `bytes` with a 16-bit length (cut at 65,535: every caller's input is capped far below).
fn put_len16(out: &mut Vec<u8>, bytes: &[u8]) {
    let len = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(bytes.get(..usize::from(len)).unwrap_or_default());
}

/// Judges one signature set. `keys` resolves a key id. Every component of the suite must have a
/// record, an implementation, a known key and a good signature; else the set is unverified and
/// says which components could not be checked and which failed. Records beyond the suite's
/// components are carried and ignored (a later component can sit beside them).
#[must_use]
pub fn judge(
    set: &SigSet,
    domain: &str,
    message: &[u8],
    keys: &dyn Fn(&str) -> Option<KeyRecord>,
    accept: &AcceptList,
    verifiers: &Verifiers,
) -> Verdict {
    if set.records.is_empty() {
        return Verdict::Unverified(Failure::only(Reason::NoSignature));
    }
    let Some(info) = suite(set.suite) else {
        return Verdict::Unverified(Failure::only(Reason::UnknownSuite));
    };
    if !accept.accepts(set.suite) || info.status == SuiteStatus::Forbidden {
        return Verdict::Unverified(Failure::only(Reason::NotAccepted));
    }
    // One record per component, in the suite's order.
    let mut found: Vec<(Component, &SignatureRecord)> = Vec::new();
    let mut failure = Failure::only(Reason::MissingComponent);
    for component in info.components {
        match set
            .records
            .iter()
            .find(|r| r.alg == component.alg && r.ver == component.ver)
        {
            Some(record) => found.push((*component, record)),
            None => failure.unchecked.push(component.alg),
        }
    }
    if !failure.unchecked.is_empty() {
        return Verdict::Unverified(failure);
    }
    let parts: Vec<(Component, &str)> = found
        .iter()
        .map(|(component, record)| (*component, record.key_id.as_str()))
        .collect();
    let signed = preimage(domain, set.suite, &parts, message);
    let mut failure = Failure::only(Reason::NoSignature);
    for (component, record) in &found {
        let outcome = check(component, record, keys, verifiers, &signed);
        if let Err(reason) = outcome {
            failure.reason = failure.reason.max(reason);
            let list = if matches!(reason, Reason::NoVerifier) {
                &mut failure.unchecked
            } else {
                &mut failure.failed
            };
            list.push(component.alg);
        }
    }
    if failure.unchecked.is_empty() && failure.failed.is_empty() {
        Verdict::Verified(Verified {
            suite: info.id,
            level: info.level,
            post_quantum: info.post_quantum(),
        })
    } else {
        Verdict::Unverified(failure)
    }
}

/// Checks one component's record against its key and verifier.
fn check(
    component: &Component,
    record: &SignatureRecord,
    keys: &dyn Fn(&str) -> Option<KeyRecord>,
    verifiers: &Verifiers,
    signed: &[u8],
) -> Result<(), Reason> {
    if record.bytes.len() > MAX_SIGNATURE_BYTES || record.key_id.len() > MAX_KEY_ID_LEN {
        return Err(Reason::TooLarge);
    }
    let verifier = verifiers
        .find(component.alg, component.ver)
        .ok_or(Reason::NoVerifier)?;
    let key = keys(&record.key_id).ok_or(Reason::UnknownKey)?;
    if key.alg != component.alg || key.ver != component.ver {
        return Err(Reason::UnknownKey);
    }
    if key.public.len() > MAX_KEY_BYTES {
        return Err(Reason::TooLarge);
    }
    if verifier.verify(&key, signed, &record.bytes) {
        Ok(())
    } else {
        Err(Reason::BadSignature)
    }
}

/// Judges every set beside one record: the verified one of the highest level, else the most
/// informative failure (or "no signature" for an empty list). A weaker set that stays beside a
/// stronger one never lowers the result.
#[must_use]
pub fn judge_all(
    sets: &[SigSet],
    domain: &str,
    message: &[u8],
    keys: &dyn Fn(&str) -> Option<KeyRecord>,
    accept: &AcceptList,
    verifiers: &Verifiers,
) -> Verdict {
    let mut best: Option<Verified> = None;
    let mut worst = Failure::only(Reason::NoSignature);
    for set in sets {
        match judge(set, domain, message, keys, accept, verifiers) {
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

/// The suite a new signature set uses: the highest recommended suite (a root suite only when
/// `root`) whose every component `implemented` has. `None` when there is none: the forge then does
/// not sign and says why ("this build has no post-quantum signer"), because a classical-only
/// signature between our own ends has no compatibility reason. A deprecated or weaker suite is
/// never produced.
#[must_use]
pub fn default_suite(implemented: &[Component], root: bool) -> Option<&'static SuiteInfo> {
    SUITES
        .iter()
        .filter(|s| s.status == SuiteStatus::Recommended && (root || !s.root_only))
        .filter(|s| s.components.iter().all(|c| implemented.contains(c)))
        .max_by_key(|s| s.level)
}

#[cfg(test)]
#[path = "algs_test.rs"]
mod algs_test;
