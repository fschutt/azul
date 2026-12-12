//! Signatures on packs, and the records that say whose signature counts (brief section 5).
//!
//! A pack is signed by its id: the message is the id's text ([`pack_message`]) under the domain
//! [`DOMAIN`]. The signature SET (`azul_crypto::sig`: a suite and one record per component) is a
//! sidecar file beside the pack ([`crate::store::Sidecar`]), so the pack's id never changes and a
//! stronger set can sit beside an older one later. Nothing here knows an algorithm: the suites, the
//! hybrid rule and the post-quantum parts are `azlin-crypto`'s.
//!
//! WHO COUNTS. `refs/azlin/policy` is a union ref of immutable records in two folders:
//!
//! - `k/`: a [`KeyRecord`] says that a public key bundle belongs to an identity, or (a newer record
//!   of the same key with `revoked`) that it no longer does.
//! - `r/`: a [`RuleRecord`] is the accept list of suites. The newest one wins. With none, the
//!   default of `azlin-crypto` stands: the recommended suites 3 and 4 only. A weaker suite is read
//!   only when a rule lists it by number.
//!
//! The trust root is the host: whoever may push `refs/azlin/policy` may add keys and rules. That is
//! the same rule as for the packs themselves. A signature checked against a key that is not in the
//! records is "unverified", and the pack and its sidecar are kept. So is a signature of a revoked
//! key: the pack stays, the badge goes.
//!
//! Without a signer for the strong suite in this build nothing is signed, and
//! [`SignError::NoSigner`] says so. A classical-only signature is never made on the side.

use std::collections::BTreeMap;

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Value};
use azul_crypto::error::CryptoError;
use azul_crypto::ids::{KeyId, SuiteId};
use azul_crypto::policy::Policy;
use azul_crypto::rng::Rng;
use azul_crypto::sig::{self, KeyDirectory, Reason, SigSet, SigningKeys, Verdict, VerifyKey, VerifyKeys};

use crate::algs::{HashId, ED25519, ML_DSA_87};
use crate::limits::{cap_text, MAX_KEY_BYTES, MAX_KEY_ID_LEN};
use crate::ops::{id_text, OpsError, PackHasher, Sealed, FORMAT};
use crate::store::{
    entity_of, AppendReport, Loaded, ShardRepo, ShardStore, Sidecar, Skipped, StoreError,
    POLICY_REF,
};

/// The domain every pack signature is made under.
pub const DOMAIN: &str = "azlin-forge-pack";
/// The folder of the key records in [`POLICY_REF`].
pub const KEYS_DIR: &str = "k";
/// The folder of the rule records in [`POLICY_REF`].
pub const RULES_DIR: &str = "r";
/// The most suites one rule lists.
pub const MAX_ACCEPT: usize = 64;

/// The bytes a pack signature covers: the pack's id as text, algorithm included. A signature
/// therefore binds the content (the id is its hash) and the algorithm that named it.
#[must_use]
pub fn pack_message(id: &HashId) -> Vec<u8> {
    id_text(id).into_bytes()
}

/// Whether this build can make the strong signature (Ed25519 and ML-DSA-87).
#[must_use]
pub fn can_sign_strong() -> bool {
    sig::sig_implemented(ED25519) && sig::sig_implemented(ML_DSA_87)
}

/// Why a signature was not made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignError {
    /// This build has no signer for the suite the policy asks for; nothing is signed.
    NoSigner,
    /// `azlin-crypto` refused (a suite the policy does not allow for writing, a cap, the random
    /// source).
    Crypto(CryptoError),
    /// The signature file could not be made.
    Store(StoreError),
}

impl SignError {
    /// A stable code for the UI's words.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            SignError::NoSigner => "sign-no-signer",
            SignError::Crypto(e) => e.code(),
            SignError::Store(e) => e.code(),
        }
    }
}

impl std::fmt::Display for SignError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignError::NoSigner => f.write_str("this build has no post-quantum signer"),
            SignError::Crypto(e) => write!(f, "{e}"),
            SignError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SignError {}

/// Signs a pack with `keys` and returns the file to put beside it ([`ShardStore::append_sidecars`]).
///
/// # Errors
///
/// [`SignError::NoSigner`] when the keys' suite has a component this build cannot sign with,
/// [`SignError::Crypto`] when the policy may not write under the suite, [`SignError::Store`] when
/// the file is over its bound.
pub fn sign_pack(
    policy: &Policy,
    keys: &SigningKeys,
    sealed: &Sealed,
    hasher: &dyn PackHasher,
    rng: &mut dyn Rng,
) -> Result<Sidecar, SignError> {
    let set = sig::sign(policy, keys, DOMAIN, &pack_message(&sealed.id), rng).map_err(|e| match e {
        CryptoError::Unsupported { .. } | CryptoError::UnknownAlg(_) => SignError::NoSigner,
        other => SignError::Crypto(other),
    })?;
    Sidecar::new(
        sealed.pack.kind,
        entity_of(sealed),
        sealed.id.clone(),
        set.to_bytes(),
        hasher,
    )
    .map_err(SignError::Store)
}

/// What a pack's signatures say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// No signature file at all.
    Unsigned,
    /// A set verified. `post_quantum` false is "classical only".
    Verified { suite: SuiteId, post_quantum: bool },
    /// There are signatures and none verified; the reason is the most informative one.
    Unverified(Reason),
}

impl Standing {
    /// A stable code for the UI's words.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Standing::Unsigned => "sig-none",
            Standing::Verified {
                post_quantum: true, ..
            } => "sig-verified",
            Standing::Verified {
                post_quantum: false,
                ..
            } => "sig-classical-only",
            Standing::Unverified(reason) => match reason {
                Reason::NoSignature => "sig-unverified-none",
                Reason::UnknownSuite => "sig-unverified-unknown-suite",
                Reason::NotAccepted => "sig-unverified-not-accepted",
                Reason::MissingComponent => "sig-unverified-missing-component",
                Reason::NoVerifier => "sig-unverified-no-verifier",
                Reason::TooLarge => "sig-unverified-too-large",
                Reason::UnknownKey => "sig-unverified-unknown-key",
                Reason::BadSignature => "sig-unverified-bad-signature",
            },
        }
    }
}

/// The standing of one pack from its signature files. A file that is not a signature set counts
/// as unverified, never as absent.
#[must_use]
pub fn standing(
    policy: &Policy,
    directory: &dyn KeyDirectory,
    pack: &HashId,
    sidecars: &[&Sidecar],
) -> Standing {
    if sidecars.is_empty() {
        return Standing::Unsigned;
    }
    let sets: Vec<SigSet> = sidecars
        .iter()
        .filter_map(|s| SigSet::from_bytes(&s.bytes, &policy.limits).ok())
        .collect();
    match sig::verify_any(policy, directory, DOMAIN, &pack_message(pack), &sets) {
        Verdict::Verified(v) => Standing::Verified {
            suite: v.suite,
            post_quantum: v.post_quantum,
        },
        Verdict::Unverified(failure) => Standing::Unverified(failure.reason),
    }
}

/// The standing of every pack of a load, by pack id.
#[must_use]
pub fn standings(
    loaded: &Loaded,
    policy: &Policy,
    directory: &dyn KeyDirectory,
) -> BTreeMap<HashId, Standing> {
    let mut by_pack: BTreeMap<&HashId, Vec<&Sidecar>> = BTreeMap::new();
    for sidecar in &loaded.sidecars {
        by_pack.entry(&sidecar.pack).or_default().push(sidecar);
    }
    loaded
        .set
        .ids()
        .into_iter()
        .map(|id| {
            let files = by_pack.get(&id).map_or(&[][..], Vec::as_slice);
            let verdict = standing(policy, directory, &id, files);
            (id, verdict)
        })
        .collect()
}

/// A key bundle that belongs to an identity (or no longer does).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRecord {
    /// The identity id ([`crate::identities`]).
    pub identity: String,
    pub suite: SuiteId,
    /// The public keys one after the other ([`VerifyKeys::to_bytes`]).
    pub bundle: Vec<u8>,
    /// A newer record of the same key with this set takes the key away.
    pub revoked: bool,
    pub at_ms: u64,
}

impl KeyRecord {
    /// The record that says `keys` are `identity`'s, as of `at_ms`.
    #[must_use]
    pub fn of(identity: &str, keys: &VerifyKeys, at_ms: u64) -> KeyRecord {
        KeyRecord {
            identity: cap_text(identity, MAX_KEY_ID_LEN).0,
            suite: keys.suite,
            bundle: keys.to_bytes(),
            revoked: false,
            at_ms,
        }
    }

    /// The same key, taken away as of `at_ms`.
    #[must_use]
    pub fn revoking(&self, at_ms: u64) -> KeyRecord {
        KeyRecord {
            revoked: true,
            at_ms,
            ..self.clone()
        }
    }

    /// The canonical bytes.
    ///
    /// # Errors
    ///
    /// The codec's refusal, or [`OpsError::TooLarge`] for a bundle over the key bound.
    pub fn to_bytes(&self) -> Result<Vec<u8>, OpsError> {
        if self.bundle.len() > MAX_KEY_BYTES {
            return Err(OpsError::TooLarge {
                what: "key bundle",
                limit: MAX_KEY_BYTES as u64,
                seen: self.bundle.len() as u64,
            });
        }
        let map = IntMapBuilder::new()
            .put(1, Value::Uint(FORMAT))
            .put(2, Value::Text(self.identity.clone()))
            .put(3, Value::Uint(u64::from(self.suite.0)))
            .put(4, Value::Bytes(self.bundle.clone()))
            .put(5, Value::Bool(self.revoked))
            .put(6, Value::Uint(self.at_ms))
            .build()?;
        Ok(encode(&map, &Limits::OBJECT)?)
    }

    /// A record from its bytes.
    ///
    /// # Errors
    ///
    /// The codec's refusal or a wrong shape.
    pub fn from_bytes(bytes: &[u8]) -> Result<KeyRecord, OpsError> {
        let value = decode(bytes, &Limits::OBJECT)?;
        let mut m = IntMap::new(&value)?;
        let format = m.req_u64(1)?;
        if format != FORMAT {
            return Err(OpsError::Format(format));
        }
        let identity = m.req_text(2)?.to_string();
        let suite = u16::try_from(m.req_u64(3)?).map_err(|_| OpsError::BadCode {
            what: "suite",
            code: u64::from(u16::MAX) + 1,
        })?;
        let bundle = m.req_bytes(4)?.to_vec();
        let revoked = m.req_bool(5)?;
        let at_ms = m.req_u64(6)?;
        m.finish()?;
        Ok(KeyRecord {
            identity,
            suite: SuiteId(suite),
            bundle,
            revoked,
            at_ms,
        })
    }
}

/// The accept list of suites that count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRecord {
    /// The suites a signature may be made under and still count. Empty means the default of
    /// `azlin-crypto` (the recommended suites).
    pub accept: Vec<SuiteId>,
    pub set_by: String,
    pub at_ms: u64,
}

impl RuleRecord {
    /// The canonical bytes.
    ///
    /// # Errors
    ///
    /// The codec's refusal, or [`OpsError::TooLarge`] for a list over [`MAX_ACCEPT`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, OpsError> {
        if self.accept.len() > MAX_ACCEPT {
            return Err(OpsError::TooLarge {
                what: "accept list",
                limit: MAX_ACCEPT as u64,
                seen: self.accept.len() as u64,
            });
        }
        let map = IntMapBuilder::new()
            .put(1, Value::Uint(FORMAT))
            .put(
                2,
                Value::Array(
                    self.accept
                        .iter()
                        .map(|s| Value::Uint(u64::from(s.0)))
                        .collect(),
                ),
            )
            .put(3, Value::Text(cap_text(&self.set_by, MAX_KEY_ID_LEN).0))
            .put(4, Value::Uint(self.at_ms))
            .build()?;
        Ok(encode(&map, &Limits::OBJECT)?)
    }

    /// A record from its bytes.
    ///
    /// # Errors
    ///
    /// The codec's refusal or a wrong shape.
    pub fn from_bytes(bytes: &[u8]) -> Result<RuleRecord, OpsError> {
        let value = decode(bytes, &Limits::OBJECT)?;
        let mut m = IntMap::new(&value)?;
        let format = m.req_u64(1)?;
        if format != FORMAT {
            return Err(OpsError::Format(format));
        }
        let list = m.req_array(2)?;
        if list.len() > MAX_ACCEPT {
            return Err(OpsError::TooLarge {
                what: "accept list",
                limit: MAX_ACCEPT as u64,
                seen: list.len() as u64,
            });
        }
        let mut accept = Vec::with_capacity(list.len());
        for item in list {
            let number = item.as_uint().and_then(|n| u16::try_from(n).ok());
            accept.push(SuiteId(number.ok_or(OpsError::BadCode {
                what: "suite",
                code: 0,
            })?));
        }
        let set_by = m.req_text(3)?.to_string();
        let at_ms = m.req_u64(4)?;
        m.finish()?;
        Ok(RuleRecord {
            accept,
            set_by,
            at_ms,
        })
    }
}

/// The keys that count and the rule of this clone's copy of [`POLICY_REF`].
#[derive(Debug, Clone, Default)]
pub struct Trust {
    keys: BTreeMap<KeyId, (VerifyKey, String)>,
    /// The newest rule, if any.
    pub rule: Option<RuleRecord>,
    /// Key records whose newest version is a revocation.
    pub revoked: usize,
    pub skipped: Vec<Skipped>,
    pub unverified: usize,
}

impl KeyDirectory for Trust {
    fn key(&self, id: &KeyId) -> Option<VerifyKey> {
        self.keys.get(id).map(|(key, _)| key.clone())
    }
}

impl Trust {
    /// A trust holding exactly these keys, for a caller that has them from elsewhere (a test, a
    /// key the user typed).
    #[must_use]
    pub fn with_keys(identity: &str, keys: &VerifyKeys) -> Trust {
        let mut trust = Trust::default();
        trust.add(identity, keys);
        trust
    }

    fn add(&mut self, identity: &str, keys: &VerifyKeys) {
        for part in &keys.parts {
            self.keys
                .insert(part.key_id(), (part.clone(), identity.to_string()));
        }
    }

    /// The identity a key belongs to.
    #[must_use]
    pub fn identity_of(&self, key: &KeyId) -> Option<&str> {
        self.keys.get(key).map(|(_, who)| who.as_str())
    }

    /// How many keys count.
    #[must_use]
    pub fn key_count(&self) -> usize {
        self.keys.len()
    }

    /// The policy to judge with: the default of `azlin-crypto`, with the accept list of the newest
    /// rule when there is one, at the caller's clock (`now` in seconds, 0 when unknown).
    #[must_use]
    pub fn policy(&self, now: u64) -> Policy {
        let mut policy = Policy::strongest().at(now);
        if let Some(rule) = self.rule.as_ref().filter(|r| !r.accept.is_empty()) {
            policy.accept.clone_from(&rule.accept);
        }
        policy
    }
}

impl<R: ShardRepo> ShardStore<R> {
    /// Writes the record that `keys` belong to an identity.
    ///
    /// # Errors
    ///
    /// What [`ShardStore::add_records`] says.
    pub fn save_key(
        &mut self,
        record: &KeyRecord,
        hasher: &dyn PackHasher,
    ) -> Result<AppendReport, StoreError> {
        self.add_records(POLICY_REF, KEYS_DIR, &[record.to_bytes()?], hasher)
    }

    /// Writes a rule.
    ///
    /// # Errors
    ///
    /// What [`ShardStore::add_records`] says.
    pub fn save_rule(
        &mut self,
        record: &RuleRecord,
        hasher: &dyn PackHasher,
    ) -> Result<AppendReport, StoreError> {
        self.add_records(POLICY_REF, RULES_DIR, &[record.to_bytes()?], hasher)
    }

    /// The keys and the rule of this clone's copy of [`POLICY_REF`]. Of several records of one
    /// key the newest wins (a tie goes to the later content id); a rule likewise.
    ///
    /// # Errors
    ///
    /// What the repository says.
    pub fn trust(&self, hasher: &dyn PackHasher) -> Result<Trust, StoreError> {
        let mut trust = Trust::default();
        let read = self.read_records(POLICY_REF, KEYS_DIR, hasher)?;
        trust.skipped.extend(read.skipped);
        trust.unverified += read.unverified;
        let mut newest: BTreeMap<(String, u16, Vec<u8>), KeyRecord> = BTreeMap::new();
        for (id, bytes) in read.records {
            match KeyRecord::from_bytes(&bytes) {
                Ok(record) => {
                    let slot = (record.identity.clone(), record.suite.0, record.bundle.clone());
                    if newest.get(&slot).is_none_or(|have| have.at_ms <= record.at_ms) {
                        newest.insert(slot, record);
                    }
                }
                Err(e) => trust.skipped.push(Skipped {
                    path: crate::records::record_path(KEYS_DIR, &id),
                    code: e.code(),
                }),
            }
        }
        for record in newest.into_values() {
            if record.revoked {
                trust.revoked += 1;
                continue;
            }
            match VerifyKeys::from_bytes(record.suite, &record.bundle) {
                Ok(keys) => trust.add(&record.identity, &keys),
                Err(_) => trust.skipped.push(Skipped {
                    path: record.identity,
                    code: "sig-bad-key-bundle",
                }),
            }
        }
        let read = self.read_records(POLICY_REF, RULES_DIR, hasher)?;
        trust.skipped.extend(read.skipped);
        trust.unverified += read.unverified;
        for (id, bytes) in read.records {
            match RuleRecord::from_bytes(&bytes) {
                Ok(rule) => {
                    if trust.rule.as_ref().is_none_or(|have| have.at_ms <= rule.at_ms) {
                        trust.rule = Some(rule);
                    }
                }
                Err(e) => trust.skipped.push(Skipped {
                    path: crate::records::record_path(RULES_DIR, &id),
                    code: e.code(),
                }),
            }
        }
        Ok(trust)
    }
}

#[cfg(test)]
#[path = "signing_test.rs"]
mod signing_test;
