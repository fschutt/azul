//! The algorithm ids and versions of everything the forge signs, hashes or keys.
//!
//! RULE: no algorithm is hard-coded in a stored or wire format. A signature, a key record and a
//! hash each carry an algorithm id (and, for signatures and keys, a version). A verifier takes a
//! list of what it accepts ([`AcceptList`]); an algorithm it does not know makes a signature
//! "unverified", never absent and never silently trusted ([`judge`]). A post-quantum signature
//! is added later as another sidecar next to the first; the content id of what it signs never
//! changes, so no history is rewritten.
//!
//! STRENGTH RULE (owner, 2026-12-09): the strongest parameter set by default; a weaker one only
//! for compatibility with a peer that cannot do better, never for cost. So the registry holds
//! ML-DSA-87 and SLH-DSA-SHA2-256s ([`Strength::Strongest`]) and no weaker ML-DSA or SLH-DSA set;
//! Ed25519 is registered as [`Strength::Compatibility`] (classical only), and a new policy
//! accepts the strongest entries only ([`AcceptList::strongest`]). The id table is matched
//! with the crypto audit's envelope (briefs/crypto_audit_2026-12-09.md).

use serde::{Deserialize, Serialize};

/// How strong an algorithm's parameter set is, by the strength rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Strength {
    /// Accepted for a peer that cannot do better; shown "classical only" where it is classical.
    Compatibility,
    /// The strongest parameter set; the default.
    Strongest,
}

/// A signature algorithm's id on the wire. A number, so a name can change and an id cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AlgId(pub u16);

/// Ed25519 (classical only).
pub const ED25519: AlgId = AlgId(1);
/// ML-DSA-87 (FIPS 204, the strongest parameter set).
pub const ML_DSA_87: AlgId = AlgId(2);
/// SLH-DSA-SHA2-256s (FIPS 205; for root keys).
pub const SLH_DSA_SHA2_256S: AlgId = AlgId(3);
/// Ed25519 and ML-DSA-87 together: both must verify.
pub const HYBRID_ED25519_ML_DSA_87: AlgId = AlgId(4);

/// One signature algorithm of the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SigAlgInfo {
    pub id: AlgId,
    pub name: &'static str,
    pub strength: Strength,
    /// Whether a signature of this algorithm survives a quantum computer.
    pub post_quantum: bool,
}

/// The registry. Ids are never reused. Weaker ML-DSA / SLH-DSA sets are not registered: no peer
/// of ours needs them.
pub static SIG_ALGS: [SigAlgInfo; 4] = [
    SigAlgInfo {
        id: ED25519,
        name: "Ed25519",
        strength: Strength::Compatibility,
        post_quantum: false,
    },
    SigAlgInfo {
        id: ML_DSA_87,
        name: "ML-DSA-87",
        strength: Strength::Strongest,
        post_quantum: true,
    },
    SigAlgInfo {
        id: SLH_DSA_SHA2_256S,
        name: "SLH-DSA-SHA2-256s",
        strength: Strength::Strongest,
        post_quantum: true,
    },
    SigAlgInfo {
        id: HYBRID_ED25519_ML_DSA_87,
        name: "Ed25519+ML-DSA-87",
        strength: Strength::Strongest,
        post_quantum: true,
    },
];

/// The registry entry of `id`; `None` for an id this build has never heard of.
#[must_use]
pub fn sig_alg(id: AlgId) -> Option<&'static SigAlgInfo> {
    SIG_ALGS.iter().find(|info| info.id == id)
}

/// One hash algorithm of the registry (the id of a content-addressed record starts with it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HashAlgInfo {
    pub id: u16,
    pub name: &'static str,
    pub strength: Strength,
    /// The digest length in bytes.
    pub digest_len: usize,
}

/// SHA-256.
pub const SHA256: u16 = 1;
/// SHA-512.
pub const SHA512: u16 = 2;

/// The hash registry. The default for new ids is the strongest entry.
pub static HASH_ALGS: [HashAlgInfo; 2] = [
    HashAlgInfo {
        id: SHA256,
        name: "SHA-256",
        strength: Strength::Compatibility,
        digest_len: 32,
    },
    HashAlgInfo {
        id: SHA512,
        name: "SHA-512",
        strength: Strength::Strongest,
        digest_len: 64,
    },
];

/// The registry entry of the hash `id`.
#[must_use]
pub fn hash_alg(id: u16) -> Option<&'static HashAlgInfo> {
    HASH_ALGS.iter().find(|info| info.id == id)
}

/// The hash new content ids use: the strongest entry.
#[must_use]
pub fn default_hash() -> &'static HashAlgInfo {
    // The strongest entry; the registry always has one (the test pins it).
    HASH_ALGS
        .iter()
        .rev()
        .find(|info| info.strength == Strength::Strongest)
        .unwrap_or(&HASH_ALGS[1])
}

/// A content id: the algorithm's id and the digest. The algorithm is part of the id, so a later
/// hash can be accepted without rewriting the old ones.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HashId {
    pub alg: u16,
    pub digest: Vec<u8>,
}

impl HashId {
    /// Whether the digest has the length its algorithm says; an unknown algorithm passes
    /// (it is carried, not judged).
    #[must_use]
    pub fn well_formed(&self) -> bool {
        hash_alg(self.alg).is_none_or(|info| info.digest_len == self.digest.len())
    }
}

/// One signature, detached from what it signs: any number can sit beside one record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureRecord {
    pub alg: AlgId,
    /// The version of the algorithm's encoding or parameters (1 today).
    pub ver: u16,
    /// Which key signed: an id the key table resolves.
    pub key_id: String,
    pub bytes: Vec<u8>,
}

/// A public key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRecord {
    pub alg: AlgId,
    pub ver: u16,
    pub key_id: String,
    pub public: Vec<u8>,
}

/// One `(algorithm, version)` a policy accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accepted {
    pub alg: AlgId,
    pub ver: u16,
}

/// What a verifier accepts. Stored in the repository's policy; the default is the strongest set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptList {
    pub entries: Vec<Accepted>,
}

impl AcceptList {
    /// The default: every `Strongest` entry of the registry, version 1.
    #[must_use]
    pub fn strongest() -> Self {
        AcceptList {
            entries: SIG_ALGS
                .iter()
                .filter(|info| info.strength == Strength::Strongest)
                .map(|info| Accepted {
                    alg: info.id,
                    ver: 1,
                })
                .collect(),
        }
    }

    /// `self` with a compatibility entry added: the owner of the policy chose to accept a weaker
    /// algorithm for a peer that cannot do better.
    #[must_use]
    pub fn with_compatibility(mut self, alg: AlgId, ver: u16) -> Self {
        let entry = Accepted { alg, ver };
        if !self.entries.contains(&entry) {
            self.entries.push(entry);
        }
        self
    }

    /// Whether `(alg, ver)` is accepted.
    #[must_use]
    pub fn accepts(&self, alg: AlgId, ver: u16) -> bool {
        self.entries.iter().any(|e| e.alg == alg && e.ver == ver)
    }
}

/// Checks one signature. The forge registers the implementations this build has; the registry
/// above is what is KNOWN, this is what is IMPLEMENTED.
pub trait Verifier: Send + Sync {
    fn alg(&self) -> AlgId;
    fn ver(&self) -> u16;
    /// Whether `signature` is valid for `message` under `key`.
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
}

/// Why a signature is "unverified". Never a reason to drop the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unverified {
    /// There is no signature at all.
    NoSignature,
    /// The algorithm is not in this build's registry.
    UnknownAlgorithm,
    /// The policy does not accept this `(algorithm, version)`.
    NotAccepted,
    /// Accepted by the policy, but this build has no implementation.
    NoVerifier,
    /// The key is not in the key table.
    UnknownKey,
    /// The signature does not match.
    BadSignature,
}

/// The judgement on a set of signature records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// At least one signature verified; the strongest class that did.
    Verified(Strength),
    Unverified(Unverified),
}

/// Judges the signatures of one record. `keys` resolves a key id. The verdict is the best
/// verified strength, or else the most informative reason (the one furthest along the road to
/// a verification).
#[must_use]
pub fn judge(
    records: &[SignatureRecord],
    keys: &dyn Fn(&str) -> Option<KeyRecord>,
    accept: &AcceptList,
    verifiers: &Verifiers,
    message: &[u8],
) -> Verdict {
    let mut best: Option<Strength> = None;
    let mut reason = Unverified::NoSignature;
    for record in records {
        let Some(info) = sig_alg(record.alg) else {
            reason = reason.max(Unverified::UnknownAlgorithm);
            continue;
        };
        if !accept.accepts(record.alg, record.ver) {
            reason = reason.max(Unverified::NotAccepted);
            continue;
        }
        let Some(verifier) = verifiers.find(record.alg, record.ver) else {
            reason = reason.max(Unverified::NoVerifier);
            continue;
        };
        let Some(key) = keys(&record.key_id) else {
            reason = reason.max(Unverified::UnknownKey);
            continue;
        };
        if key.alg != record.alg || key.ver != record.ver {
            reason = reason.max(Unverified::UnknownKey);
            continue;
        }
        if verifier.verify(&key, message, &record.bytes) {
            best = Some(best.map_or(info.strength, |b| b.max(info.strength)));
        } else {
            reason = reason.max(Unverified::BadSignature);
        }
    }
    match best {
        Some(strength) => Verdict::Verified(strength),
        None => Verdict::Unverified(reason),
    }
}

/// The signature algorithm a new signature uses: the strongest registry entry that `implemented`
/// has, else the strongest compatibility entry it has; `None` when it has none. The caller says
/// "classical only" in the UI when the entry is not post-quantum.
#[must_use]
pub fn default_sig_alg(implemented: &[AlgId]) -> Option<&'static SigAlgInfo> {
    let pick = |strength: Strength| {
        SIG_ALGS
            .iter()
            .filter(|info| info.strength == strength && implemented.contains(&info.id))
            .next_back()
    };
    pick(Strength::Strongest).or_else(|| pick(Strength::Compatibility))
}

#[cfg(test)]
#[path = "algs_test.rs"]
mod algs_test;
