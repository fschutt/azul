//! The keys behind a map, all of suite 3: Ed25519 and ML-DSA-87, and a signature counts only when both hold.
//!
//! - The **root key** signs nothing but its word for a map key: "generation 2 is this key, from this second on". The operator keeps
//!   it away from every machine that is used daily. Its name, a hash, is the one thing a reader has to know beforehand.
//! - A **map key** signs maps, the operator's price lists and the record of a restore. There is one generation after the other: when
//!   generation 2 begins, generation 1 signs for one more day and then no more.
//!
//! The root vouches for every generation itself. So a stolen map key cannot name its own successor: the operator takes the root key
//! out once, vouches for the next generation, and the stolen one ends.

use std::fmt;
use std::sync::Arc;

use azul_crypto::kdf::{kdf, Context};
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::OsRng;
use azul_crypto::sig::{self, SigSet, SigningKeys, VerifyKeys};
use azul_crypto::{CryptoError, Policy, Rng, Secret};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::names::{digest, MapKeyId, RootId, SignerId};

/// The bytes of a public key pair of suite 3: 32 of Ed25519 and 2,592 of ML-DSA-87.
pub const PUBLIC_BYTES: usize = 2_624;
/// A signature is about 4,700 bytes; a longer one than this is not read.
const SIGNATURE_MAX: usize = 12 * 1024;
/// The same in base64.
const SIGNATURE_TEXT_MAX: usize = SIGNATURE_MAX.div_ceil(3) * 4;
/// The bytes of the secret that a root key or a map key is made from.
pub const SEED_BYTES: usize = 32;

/// How long the generation before still signs after the next one has begun, in seconds. `azctl map key rotate` signs the current map
/// again with the new key at once, so no server depends on the old one for long.
pub const KEY_OVERLAP_SECS: i64 = 86_400;

/// What a signature is for. It is part of what is signed, so the signature of a price list never counts as the signature of a map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// The text of a map.
    Map,
    /// The list of the seeds that is made from a map.
    Seeds,
    /// The root's word for a map key.
    Vouch,
    /// Another document of the operator: a price list.
    Document,
    /// The record of a restore: the storage was set back to a copy, and this says how far everything in it goes.
    Restore,
    /// The root's word about two maps with one number ([`crate::dispute`]).
    Settle,
}

impl Purpose {
    const fn domain(self) -> &'static str {
        match self {
            Purpose::Map => "azlin-map-v1",
            Purpose::Seeds => "azlin-seeds-v1",
            Purpose::Vouch => "azlin-root-vouch-v1",
            Purpose::Document => "azlin-operator-document-v1",
            Purpose::Restore => "azlin-restore-record-v1",
            Purpose::Settle => "azlin-map-settle-v1",
        }
    }
}

/// A text that is no public key of suite 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a public key is {PUBLIC_BYTES} bytes (Ed25519 and ML-DSA-87) in base64")]
pub struct NotAKey;

/// One of the two signatures does not hold, or is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the signature does not hold")]
pub struct BadSignature;

/// The public half of a key of suite 3, in base64 where it is written.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PublicKeys(VerifyKeys);

impl PublicKeys {
    /// # Errors
    /// Not [`PUBLIC_BYTES`] bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<PublicKeys, NotAKey> {
        VerifyKeys::from_bytes(SUITE_STRONG_1024, bytes)
            .map(PublicKeys)
            .map_err(|_| NotAKey)
    }

    /// # Errors
    /// Not base64 of [`PUBLIC_BYTES`] bytes.
    pub fn parse(text: &str) -> Result<PublicKeys, NotAKey> {
        if text.len() != PUBLIC_BYTES.div_ceil(3) * 4 {
            return Err(NotAKey);
        }
        let bytes = STANDARD.decode(text).map_err(|_| NotAKey)?;
        PublicKeys::from_bytes(&bytes)
    }

    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.to_bytes()
    }

    /// The name of this key when it is a root key.
    #[must_use]
    pub fn root_id(&self) -> RootId {
        RootId::from_bytes(digest("azlin-root-id-1", &self.to_bytes()))
    }

    /// The name of this key when it is a map key.
    #[must_use]
    pub fn map_key_id(&self) -> MapKeyId {
        MapKeyId::from_bytes(digest("azlin-map-key-id-1", &self.to_bytes()))
    }

    /// The name of this key when it signs documents, as an identity key or a payments key does. It is the name that the registry has
    /// for it (planning/tables.md 2.5, "id of a key"): the hash begins with the number of the suite, unlike the two above.
    #[must_use]
    pub fn signer_id(&self) -> SignerId {
        let suite = SUITE_STRONG_1024.0.to_be_bytes();
        SignerId::from_bytes(digest(
            "azlin-signer-id-v1",
            &[suite.as_slice(), &self.to_bytes()].concat(),
        ))
    }

    /// Whether both keys signed `message` for `purpose`.
    ///
    /// # Errors
    /// One of the two signatures does not hold or is missing, or the text is no signature of suite 3.
    pub fn verify(
        &self,
        purpose: Purpose,
        message: &[u8],
        signature: &str,
    ) -> Result<(), BadSignature> {
        let text = signature.trim();
        if text.len() > SIGNATURE_TEXT_MAX {
            return Err(BadSignature);
        }
        let bytes = STANDARD.decode(text).map_err(|_| BadSignature)?;
        self.verify_bytes(purpose, message, &bytes)
    }

    /// The same for a signature that is not written as text.
    fn verify_bytes(
        &self,
        purpose: Purpose,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), BadSignature> {
        if signature.len() > SIGNATURE_MAX {
            return Err(BadSignature);
        }
        let policy = Policy::strongest();
        let set = SigSet::from_bytes(signature, &policy.limits).map_err(|_| BadSignature)?;
        // the policy takes other strong suites as well; a map is signed with this one
        if set.suite != SUITE_STRONG_1024 {
            return Err(BadSignature);
        }
        if sig::verify(&policy, &self.0, purpose.domain(), message, &set).is_verified() {
            Ok(())
        } else {
            Err(BadSignature)
        }
    }
}

impl fmt::Display for PublicKeys {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&STANDARD.encode(self.to_bytes()))
    }
}

/// The beginning only: a key fills a screen.
impl fmt::Debug for PublicKeys {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = self.to_string();
        write!(out, "PublicKeys({}..)", text.get(..16).unwrap_or(&text))
    }
}

impl TryFrom<String> for PublicKeys {
    type Error = NotAKey;

    fn try_from(text: String) -> Result<PublicKeys, NotAKey> {
        PublicKeys::parse(&text)
    }
}

impl From<PublicKeys> for String {
    fn from(key: PublicKeys) -> String {
        key.to_string()
    }
}

/// The secret half of a root key or a map key. Wiped when it goes, never printed.
#[derive(Clone)]
struct SecretKeys {
    seed: Arc<Secret<SEED_BYTES>>,
    keys: Arc<SigningKeys>,
    public: PublicKeys,
}

impl SecretKeys {
    /// The keys of `seed` for one use: the same seed gives other keys for another `context`.
    fn from_seed(
        context: &'static str,
        seed: &[u8; SEED_BYTES],
    ) -> Result<SecretKeys, CryptoError> {
        let mut both = Zeroizing::new([0u8; 64]);
        kdf(&Context(context), &[seed.as_slice()], both.as_mut_slice())?;
        let keys = SigningKeys::from_bytes(SUITE_STRONG_1024, both.as_slice())?;
        Ok(SecretKeys {
            seed: Arc::new(Secret::new(*seed)),
            public: PublicKeys(keys.verify_keys()),
            keys: Arc::new(keys),
        })
    }

    fn generate(context: &'static str) -> Result<SecretKeys, CryptoError> {
        let mut seed = Zeroizing::new([0u8; SEED_BYTES]);
        OsRng.fill(seed.as_mut_slice())?;
        SecretKeys::from_seed(context, &seed)
    }

    fn sign(&self, purpose: Purpose, message: &[u8]) -> Result<String, CryptoError> {
        Ok(STANDARD.encode(self.sign_bytes(purpose, message)?))
    }

    fn sign_bytes(&self, purpose: Purpose, message: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let set = sig::sign(
            &Policy::strongest(),
            &self.keys,
            purpose.domain(),
            message,
            &mut OsRng,
        )?;
        Ok(set.to_bytes())
    }
}

const ROOT_CONTEXT: &str = "azlin cluster root key 1";
const MAP_CONTEXT: &str = "azlin cluster map key 1";

/// The key that a cluster begins with. It vouches for the map keys, says which one of two maps with one number counts, and is needed for
/// nothing else.
#[derive(Clone)]
pub struct RootKey(SecretKeys);

impl fmt::Debug for RootKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "RootKey({})", self.id())
    }
}

impl RootKey {
    /// A new one from the system's random source.
    ///
    /// # Errors
    /// The random source fails.
    pub fn generate() -> Result<RootKey, CryptoError> {
        SecretKeys::generate(ROOT_CONTEXT).map(RootKey)
    }

    /// # Errors
    /// The crypto library does not take the setup (a test of every build would show it).
    pub fn from_seed(seed: &[u8; SEED_BYTES]) -> Result<RootKey, CryptoError> {
        SecretKeys::from_seed(ROOT_CONTEXT, seed).map(RootKey)
    }

    /// The secret itself. Its only place is a file sealed with a passphrase, away from this machine.
    #[must_use]
    pub fn seed(&self) -> &[u8; SEED_BYTES] {
        self.0.seed.expose()
    }

    #[must_use]
    pub fn id(&self) -> RootId {
        self.0.public.root_id()
    }

    /// The root's word for `key`: this is generation `key.gen`, from `activated_at` (unix seconds) on. Everybody who knows the root's
    /// name can check the row; whoever stores it can change nothing in it.
    ///
    /// # Errors
    /// The random source fails.
    pub fn vouch(&self, key: &MapKey, activated_at: i64) -> Result<KeyRow, CryptoError> {
        let pubkey = key.public().to_string();
        let word = vouch_message(key.gen, &pubkey, activated_at);
        Ok(KeyRow {
            gen: key.gen,
            vouch: format!(
                "{}.{}",
                self.0.public,
                self.0.sign(Purpose::Vouch, word.as_bytes())?
            ),
            pubkey,
            activated_at,
        })
    }
}

impl RootKey {
    pub(crate) const fn public(&self) -> &PublicKeys {
        &self.0.public
    }

    /// The signature of a word that [`RootKey::settle`] writes.
    pub(crate) fn sign_settlement(&self, word: &str) -> Result<String, CryptoError> {
        self.0.sign(Purpose::Settle, word.as_bytes())
    }
}

/// What the root signs for a map key: three lines, none of which can hold a line break.
fn vouch_message(gen: u32, pubkey: &str, activated_at: i64) -> String {
    format!("{gen}\n{activated_at}\n{pubkey}")
}

/// A map key of one generation, as the operator's computer holds it.
#[derive(Clone)]
pub struct MapKey {
    /// The generation: rows name it (`key_gen`).
    pub gen: u32,
    root: RootId,
    secret: SecretKeys,
}

impl fmt::Debug for MapKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "MapKey(generation {})", self.gen)
    }
}

/// Why a stored map key does not read. It never repeats the text, which holds the secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a map key is written as g<N>:<secret in base64>:<name of the root key>")]
pub struct NotAnEntry;

impl MapKey {
    /// A new key of generation `gen` for the cluster of the root key `root`.
    ///
    /// # Errors
    /// The random source fails.
    pub fn generate(gen: u32, root: RootId) -> Result<MapKey, CryptoError> {
        let secret = SecretKeys::generate(MAP_CONTEXT)?;
        Ok(MapKey { gen, root, secret })
    }

    /// # Errors
    /// The crypto library does not take the setup (a test of every build would show it).
    pub fn from_seed(
        gen: u32,
        root: RootId,
        seed: &[u8; SEED_BYTES],
    ) -> Result<MapKey, CryptoError> {
        let secret = SecretKeys::from_seed(MAP_CONTEXT, seed)?;
        Ok(MapKey { gen, root, secret })
    }

    /// Reads what [`MapKey::entry`] wrote.
    ///
    /// # Errors
    /// Any other text.
    pub fn from_entry(text: &str) -> Result<MapKey, NotAnEntry> {
        let rest = text.trim().strip_prefix('g').ok_or(NotAnEntry)?;
        let (gen, rest) = rest.split_once(':').ok_or(NotAnEntry)?;
        let (seed, root) = rest.split_once(':').ok_or(NotAnEntry)?;
        let gen = gen.parse().map_err(|_| NotAnEntry)?;
        let root = RootId::parse(root).map_err(|_| NotAnEntry)?;
        let bytes = Zeroizing::new(STANDARD.decode(seed).map_err(|_| NotAnEntry)?);
        let seed = <[u8; SEED_BYTES]>::try_from(bytes.as_slice()).map_err(|_| NotAnEntry)?;
        MapKey::from_seed(gen, root, &Zeroizing::new(seed)).map_err(|_| NotAnEntry)
    }

    /// `g<N>:<secret in base64>:<name of the root key>`, the form of the Keychain. The root's name stands in it, so a second computer
    /// of the operator that gets the map key knows which root to believe.
    #[must_use]
    pub fn entry(&self) -> Zeroizing<String> {
        let seed = Zeroizing::new(STANDARD.encode(self.secret.seed.expose()));
        Zeroizing::new(format!("g{}:{}:{}", self.gen, seed.as_str(), self.root))
    }

    /// The root key of the cluster this key signs for.
    #[must_use]
    pub const fn root(&self) -> RootId {
        self.root
    }

    /// What may be shown of it.
    #[must_use]
    pub fn card(&self) -> MapKeyCard {
        MapKeyCard {
            gen: self.gen,
            root: self.root,
            key: self.public().map_key_id(),
        }
    }

    #[must_use]
    pub const fn public(&self) -> &PublicKeys {
        &self.secret.public
    }

    /// The signature of a document of the operator that is no map: a price list. It does not count as the signature of a map.
    ///
    /// # Errors
    /// The random source fails.
    pub fn sign_document(&self, bytes: &[u8]) -> Result<String, CryptoError> {
        self.secret.sign(Purpose::Document, bytes)
    }

    /// The signature of the record of a restore, for [`MapTrust::check_restore`]. In bytes and not in base64: it lies in a CBOR
    /// document.
    ///
    /// # Errors
    /// The random source fails.
    pub fn sign_restore(&self, bytes: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.secret.sign_bytes(Purpose::Restore, bytes)
    }

    pub(crate) fn sign_map(&self, body: &str) -> Result<String, CryptoError> {
        self.secret.sign(Purpose::Map, body.as_bytes())
    }

    pub(crate) fn sign_seeds(&self, text: &str) -> Result<String, CryptoError> {
        self.secret.sign(Purpose::Seeds, text.as_bytes())
    }
}

/// What a map key may tell everybody: its generation, its root and its own name. The operator's computer keeps it beside the key, so
/// that a look at the map asks for no fingerprint. Written `g<N>:<name of the root key>:<name of the map key>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapKeyCard {
    pub gen: u32,
    pub root: RootId,
    pub key: MapKeyId,
}

/// A text that is no [`MapKeyCard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "the public half of a map key is written as g<N>:<name of the root key>:<name of the map key>"
)]
pub struct NotACard;

impl MapKeyCard {
    /// # Errors
    /// Any other text.
    pub fn parse(text: &str) -> Result<MapKeyCard, NotACard> {
        let rest = text.trim().strip_prefix('g').ok_or(NotACard)?;
        let (gen, rest) = rest.split_once(':').ok_or(NotACard)?;
        let (root, key) = rest.split_once(':').ok_or(NotACard)?;
        Ok(MapKeyCard {
            gen: gen.parse().map_err(|_| NotACard)?,
            root: RootId::parse(root).map_err(|_| NotACard)?,
            key: MapKeyId::parse(key).map_err(|_| NotACard)?,
        })
    }
}

impl fmt::Display for MapKeyCard {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "g{}:{}:{}", self.gen, self.root, self.key)
    }
}

/// A row of `map_keys`: a generation and the root's word for it. Nothing in it is believed before [`key_trust`] has checked it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRow {
    pub gen: u32,
    /// The public key, base64.
    pub pubkey: String,
    /// The root's public key and its signature over the generation, both base64, with a dot between them. Empty: nobody vouches.
    pub vouch: String,
    /// When the generation begins, unix seconds.
    pub activated_at: i64,
}

impl KeyRow {
    /// Whether it is the row of the key that `card` names.
    #[must_use]
    pub fn is_of(&self, card: &MapKeyCard) -> bool {
        self.gen == card.gen
            && PublicKeys::parse(&self.pubkey).is_ok_and(|k| k.map_key_id() == card.key)
    }

    /// The name of the root key that this row claims to come from, unchecked. A program for development takes the first one it sees.
    #[must_use]
    pub fn claimed_root(&self) -> Option<RootId> {
        let (root, _) = self.vouch.split_once('.')?;
        PublicKeys::parse(root).ok().map(|k| k.root_id())
    }

    fn check(&self, root: &RootId) -> Result<MapPin, KeyFault> {
        let key = PublicKeys::parse(&self.pubkey).map_err(|_| KeyFault::NotAKey)?;
        let (voucher, signature) = self.vouch.split_once('.').ok_or(KeyFault::NoVouch)?;
        let voucher = PublicKeys::parse(voucher).map_err(|_| KeyFault::NoVouch)?;
        if voucher.root_id() != *root {
            return Err(KeyFault::OtherRoot);
        }
        let word = vouch_message(self.gen, &self.pubkey, self.activated_at);
        voucher
            .verify(Purpose::Vouch, word.as_bytes(), signature)
            .map_err(|_| KeyFault::BadVouch)?;
        Ok(MapPin {
            gen: self.gen,
            key,
            activated_at: self.activated_at,
        })
    }
}

/// A map key that the root vouched for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapPin {
    pub gen: u32,
    pub key: PublicKeys,
    pub activated_at: i64,
}

/// Why a row of `map_keys` gives no map key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyFault {
    #[error("it holds no public key")]
    NotAKey,
    #[error("the root key does not vouch for it")]
    NoVouch,
    #[error("another root key vouches for it")]
    OtherRoot,
    #[error("the root's signature does not hold")]
    BadVouch,
    /// The root vouched for two keys under one number. The one seen first stays.
    #[error("another key has this number already")]
    Taken,
}

/// A row that was not taken, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyRefusal {
    pub gen: u32,
    pub why: KeyFault,
}

/// Why a signature under the record of a restore does not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RestoreSigRefusal {
    /// The root vouched for no such key, or this reader has not got its row yet.
    #[error("no map key that this reader trusts has the name {key}")]
    UnknownKey { key: MapKeyId },
    #[error("the signature of map key {key_gen} does not hold")]
    BadSignature { key_gen: u32 },
    #[error("map key {key_gen} was replaced and no longer signs")]
    RetiredKey { key_gen: u32 },
}

/// Which map keys a reader believes: those that its root vouched for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapTrust {
    root: Option<RootId>,
    trusted: Vec<MapPin>,
    rows: Vec<KeyRow>,
    refused: Vec<KeyRefusal>,
}

/// The map keys that `root` vouched for, among the rows this reader has `held` since before and the `offered` ones. A row it held comes
/// first: whoever deletes generation 2 from the database does not bring generation 1 back, and a second key under the same number is
/// not taken. Without a root no key counts.
#[must_use]
pub fn key_trust(root: Option<&RootId>, held: &[KeyRow], offered: &[KeyRow]) -> MapTrust {
    let Some(root) = root else {
        return MapTrust::default();
    };
    let mut out = MapTrust {
        root: Some(*root),
        ..MapTrust::default()
    };
    for row in held.iter().chain(offered) {
        if out.rows.contains(row) {
            continue;
        }
        let checked = match out.pin(row.gen) {
            Some(_) => Err(KeyFault::Taken),
            None => row.check(root),
        };
        match checked {
            Ok(pin) => {
                out.trusted.push(pin);
                out.rows.push(row.clone());
            }
            Err(why) => out.refused.push(KeyRefusal { gen: row.gen, why }),
        }
    }
    out.trusted.sort_by_key(|p| p.gen);
    out.rows.sort_by_key(|r| r.gen);
    out
}

impl MapTrust {
    /// The root it starts from; none when this reader was told none.
    #[must_use]
    pub const fn root(&self) -> Option<&RootId> {
        self.root.as_ref()
    }

    /// The keys it believes, oldest first.
    #[must_use]
    pub fn trusted(&self) -> &[MapPin] {
        &self.trusted
    }

    /// Their rows: what a reader keeps, so that a deleted row brings no older key back.
    #[must_use]
    pub fn rows(&self) -> &[KeyRow] {
        &self.rows
    }

    #[must_use]
    pub fn refused(&self) -> &[KeyRefusal] {
        &self.refused
    }

    #[must_use]
    pub fn pin(&self, gen: u32) -> Option<&MapPin> {
        self.trusted.iter().find(|p| p.gen == gen)
    }

    /// The newest generation it believes.
    #[must_use]
    pub fn newest(&self) -> Option<u32> {
        self.trusted.iter().map(|p| p.gen).max()
    }

    /// When `gen` stops to count: a day after the next generation begins. `None` while it is the newest.
    #[must_use]
    pub fn retires_at(&self, gen: u32) -> Option<i64> {
        let next = self.trusted.iter().filter(|p| p.gen > gen);
        let begins = next.map(|p| p.activated_at).min()?;
        Some(begins.saturating_add(KEY_OVERLAP_SECS))
    }

    /// Whether `gen` still signs at `now`. A clock that is behind lets an old generation go on; for maps the chain decides as well
    /// ([`crate::sign::accept`]), and there no clock brings it back.
    #[must_use]
    pub fn accepts(&self, gen: u32, now: i64) -> bool {
        self.pin(gen).is_some() && self.retires_at(gen).is_none_or(|end| now < end)
    }

    /// Whether `signature` is that of the map key `key` under `bytes`, the record of a restore, and this key still signs at `now`.
    ///
    /// A restore is the one thing that takes a device back to an older state. So a key that was replaced counts here no longer than
    /// it does for a map: whoever finds generation 1 a week after generation 2 began sets nobody back with it. This holds for a
    /// reader that knows generation 2 and whose clock is right. An app builds its trust from the key of its newest map alone
    /// ([`crate::open::Opened::key`]), and then no clock brings generation 1 back.
    ///
    /// # Errors
    /// Why it does not count.
    pub fn check_restore(
        &self,
        key: &MapKeyId,
        bytes: &[u8],
        signature: &[u8],
        now: i64,
    ) -> Result<(), RestoreSigRefusal> {
        let named = |pin: &&MapPin| pin.key.map_key_id() == *key;
        // from the newest on: a key that has two numbers signs as long as the later one
        let Some(pin) = self.trusted.iter().rev().find(named) else {
            return Err(RestoreSigRefusal::UnknownKey { key: *key });
        };
        let key_gen = pin.gen;
        if pin
            .key
            .verify_bytes(Purpose::Restore, bytes, signature)
            .is_err()
        {
            return Err(RestoreSigRefusal::BadSignature { key_gen });
        }
        if !self.accepts(key_gen, now) {
            return Err(RestoreSigRefusal::RetiredKey { key_gen });
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
