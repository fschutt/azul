//! The keys behind a map, all of suite 3: Ed25519 and ML-DSA-87, and a signature counts only when both hold.
//!
//! - The **root key** signs nothing but its word for a map key: "generation 2 of the cluster eu1 is this key, from this second on, and
//!   it may sign maps and prices". The operator keeps it away from every machine that is used daily. Its name, a hash, and the name of
//!   the cluster are what a reader has to know beforehand ([`Issuer`]).
//! - A **map key** signs maps, the operator's price lists, the record of a restore, the word that an entry of the metadata group is
//!   passed over and the text that tells a server where the operator's databases are, as far as the root says so ([`Uses`]). There is
//!   one generation after the other: when generation 2 begins, generation 1 signs for one more day and then no more.
//!
//! The root vouches for every generation itself. So a stolen map key cannot name its own successor: the operator takes the root key
//! out once, vouches for the next generation, and the stolen one ends.
//!
//! The word also says which generation is the lowest that still signs. When key 1 was stolen, the word for key 2 says "from 2 on", and key 1
//! ends for everybody who has that word, whatever the clock says there. Without a theft it says "from 1 on", and the day of overlap stays.
//!
//! The word is for one cluster. An operator can have a cluster for trials and one for customers under one root key, and what the key of
//! the first one signs counts nowhere in the second.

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

use crate::names::{digest, ClusterName, MapKeyId, RootId, SignerId};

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
    /// What the operator says about money: a price list, a change of prices, the table of other vendors' prices.
    Prices,
    /// The record of a restore: the storage was set back to a copy, and this says how far everything in it goes.
    Restore,
    /// The word that every voter passes over one entry of the metadata group, which none of them can apply.
    Skip,
    /// Where a server finds the operator's databases, and with which token it opens each.
    Endpoints,
    /// The operator's word that a key below the map keys has ended: a payments key, or the identity key of a metadata group.
    KeyRevoke,
    /// The operator's word about an account: it is locked, its links are off, its files are archived, or it came back with a restore
    /// and is erased again.
    AccountOrder,
    /// The root's word about two maps with one number ([`crate::dispute`]).
    Settle,
}

impl Purpose {
    pub(crate) const fn domain(self) -> &'static str {
        match self {
            Purpose::Map => "azlin-map-v1",
            Purpose::Seeds => "azlin-seeds-v1",
            Purpose::Vouch => "azlin-root-vouch-v2",
            Purpose::Prices => "azlin-operator-document-v1",
            Purpose::Restore => "azlin-restore-record-v2",
            Purpose::Skip => "azlin-meta-skip-v1",
            Purpose::Endpoints => "azlin-endpoints-v1",
            Purpose::KeyRevoke => "azlin-key-revoke-v1",
            Purpose::AccountOrder => "azlin-account-order-v1",
            Purpose::Settle => "azlin-map-settle-v1",
        }
    }

    /// What the root has to allow for it. A map key never vouches for another key and never settles which of two maps counts, so there
    /// is no such use.
    const fn allowed_by(self) -> Option<Use> {
        match self {
            Purpose::Map => Some(Use::Map),
            Purpose::Seeds => Some(Use::Seeds),
            Purpose::Prices => Some(Use::Prices),
            Purpose::Restore => Some(Use::Restores),
            Purpose::Skip => Some(Use::Skips),
            Purpose::Endpoints => Some(Use::Endpoints),
            Purpose::KeyRevoke | Purpose::AccountOrder => Some(Use::Orders),
            Purpose::Vouch | Purpose::Settle => None,
        }
    }
}

/// A thing that a map key may sign when the root key says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Map,
    Seeds,
    Prices,
    Restores,
    Skips,
    Endpoints,
    /// What the operator orders about accounts and about the keys below the map keys.
    Orders,
}

impl Use {
    /// In the order in which they are written.
    const ALL: [Use; 7] = [
        Use::Map,
        Use::Seeds,
        Use::Prices,
        Use::Restores,
        Use::Skips,
        Use::Endpoints,
        Use::Orders,
    ];

    const fn word(self) -> &'static str {
        match self {
            Use::Map => "map",
            Use::Seeds => "seeds",
            Use::Prices => "prices",
            Use::Restores => "restores",
            Use::Skips => "skips",
            Use::Endpoints => "endpoints",
            Use::Orders => "orders",
        }
    }

    const fn bit(self) -> u8 {
        match self {
            Use::Map => 1,
            Use::Seeds => 2,
            Use::Prices => 4,
            Use::Restores => 8,
            Use::Skips => 16,
            Use::Endpoints => 32,
            Use::Orders => 64,
        }
    }
}

/// What the operator orders with a map key that may sign `orders`. There is no other key for it: one way of trust, from the root key over
/// the map keys, is enough for all that the operator says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// A key below the map keys has ended: a payments key, or the identity key of a metadata group.
    KeyRevoke,
    /// An account is locked, its links are off, or its files are archived. Or it came back with a restore, and is erased again.
    Account,
}

impl Order {
    const fn purpose(self) -> Purpose {
        match self {
            Order::KeyRevoke => Purpose::KeyRevoke,
            Order::Account => Purpose::AccountOrder,
        }
    }
}

/// What a map key may sign. Written `map,seeds,prices,restores,skips,endpoints,orders`: at least one of the seven, in this order, each once.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Uses(u8);

/// A text that does not say what a map key may sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("what a map key may sign is written as map,seeds,prices,restores,skips,endpoints,orders or a part of it")]
pub struct NotUses;

impl Uses {
    /// All seven: what the key of a cluster gets that has one key for everything.
    pub const ALL: Uses = Uses::of(&Use::ALL);

    /// A key with none of them signs nothing that counts.
    #[must_use]
    pub const fn of(uses: &[Use]) -> Uses {
        let mut bits = 0;
        let mut rest = uses;
        while let [first, others @ ..] = rest {
            bits |= first.bit();
            rest = others;
        }
        Uses(bits)
    }

    #[must_use]
    pub const fn holds(self, one: Use) -> bool {
        self.0 & one.bit() != 0
    }

    /// # Errors
    /// Any other text, also the same words in another order.
    pub fn parse(text: &str) -> Result<Uses, NotUses> {
        let named = |word: &str| Use::ALL.into_iter().find(|one| one.word() == word);
        let uses: Option<Vec<Use>> = text.split(',').map(named).collect();
        let uses = Uses::of(&uses.ok_or(NotUses)?);
        // one spelling: the word of the root is signed over exactly this text
        if uses.to_string() == text {
            Ok(uses)
        } else {
            Err(NotUses)
        }
    }
}

impl fmt::Display for Uses {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let words = Use::ALL.into_iter().filter(|one| self.holds(*one));
        for (at, one) in words.enumerate() {
            if at > 0 {
                out.write_str(",")?;
            }
            out.write_str(one.word())?;
        }
        Ok(())
    }
}

impl fmt::Debug for Uses {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "Uses({self})")
    }
}

/// Whose word counts for a reader: the root key, and the one of the operator's clusters that the reader is about. A server has both in
/// `node.toml`, a program that shows prices has them from its build or from the operator's card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Issuer {
    pub root: RootId,
    pub cluster: ClusterName,
}

impl fmt::Display for Issuer {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "cluster {} of root key {}", self.cluster, self.root)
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

    /// The key of a signer of documents in the form in which the registry and the servers write one (`SignerPublic` of libs/regbase): the
    /// number of the suite, then the key.
    ///
    /// # Errors
    /// It is not a key of the suite of a map.
    pub fn from_signer(bytes: &[u8]) -> Result<PublicKeys, NotAKey> {
        let key = bytes.strip_prefix(SUITE_STRONG_1024.0.to_be_bytes().as_slice());
        PublicKeys::from_bytes(key.ok_or(NotAKey)?)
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

    /// Whether both keys signed `message` for `purpose`. What a map key signed is asked of its [`MapPin`], which knows what the root
    /// allows it.
    ///
    /// # Errors
    /// One of the two signatures does not hold or is missing, or the text is no signature of suite 3.
    pub(crate) fn verify(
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

    /// The root's word for `key`: this is generation `key.gen` of its cluster, from `activated_at` (unix seconds) on, and it may sign
    /// `uses`. No key below the generation `lowest` signs any more for whoever has the row. Everybody who knows the root's name can
    /// check the row; whoever stores it can change nothing in it.
    ///
    /// # Errors
    /// The random source fails.
    pub fn vouch(
        &self,
        key: &MapKey,
        uses: Uses,
        lowest: u32,
        activated_at: i64,
    ) -> Result<KeyRow, CryptoError> {
        self.vouch_in_words(key, uses.to_string(), lowest, activated_at)
    }

    /// The same with `uses` as it stands in the row, so also with a word that only a later release knows.
    pub(crate) fn vouch_in_words(
        &self,
        key: &MapKey,
        uses: String,
        lowest: u32,
        activated_at: i64,
    ) -> Result<KeyRow, CryptoError> {
        let mut row = KeyRow {
            gen: key.gen,
            cluster: key.issuer.cluster.to_string(),
            uses,
            lowest,
            pubkey: key.public().to_string(),
            vouch: String::new(),
            activated_at,
        };
        let signature = self.0.sign(Purpose::Vouch, row.vouched_text().as_bytes())?;
        row.vouch = format!("{}.{signature}", self.0.public);
        Ok(row)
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

/// A map key of one generation, as the operator's computer holds it.
#[derive(Clone)]
pub struct MapKey {
    /// The generation: rows name it (`key_gen`).
    pub gen: u32,
    issuer: Issuer,
    secret: SecretKeys,
}

impl fmt::Debug for MapKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "MapKey(generation {})", self.gen)
    }
}

/// Why a stored map key does not read. It never repeats the text, which holds the secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "a map key is written as g<N>:<secret in base64>:<name of the root key>:<name of the cluster>"
)]
pub struct NotAnEntry;

impl MapKey {
    /// A new key of generation `gen` for the cluster of `issuer`.
    ///
    /// # Errors
    /// The random source fails.
    pub fn generate(gen: u32, issuer: Issuer) -> Result<MapKey, CryptoError> {
        let secret = SecretKeys::generate(MAP_CONTEXT)?;
        Ok(MapKey {
            gen,
            issuer,
            secret,
        })
    }

    /// # Errors
    /// The crypto library does not take the setup (a test of every build would show it).
    pub fn from_seed(
        gen: u32,
        issuer: Issuer,
        seed: &[u8; SEED_BYTES],
    ) -> Result<MapKey, CryptoError> {
        let secret = SecretKeys::from_seed(MAP_CONTEXT, seed)?;
        Ok(MapKey {
            gen,
            issuer,
            secret,
        })
    }

    /// Reads what [`MapKey::entry`] wrote.
    ///
    /// # Errors
    /// Any other text.
    pub fn from_entry(text: &str) -> Result<MapKey, NotAnEntry> {
        let (gen, rest) = numbered(text).ok_or(NotAnEntry)?;
        let (seed, issuer) = rest.split_once(':').ok_or(NotAnEntry)?;
        let issuer = issuer_in(issuer).ok_or(NotAnEntry)?;
        let bytes = Zeroizing::new(STANDARD.decode(seed).map_err(|_| NotAnEntry)?);
        let seed = <[u8; SEED_BYTES]>::try_from(bytes.as_slice()).map_err(|_| NotAnEntry)?;
        MapKey::from_seed(gen, issuer, &Zeroizing::new(seed)).map_err(|_| NotAnEntry)
    }

    /// `g<N>:<secret in base64>:<name of the root key>:<name of the cluster>`, the form of the Keychain. The two names stand in it, so
    /// a second computer of the operator that gets the map key knows which root to believe and for which cluster.
    #[must_use]
    pub fn entry(&self) -> Zeroizing<String> {
        let seed = Zeroizing::new(STANDARD.encode(self.secret.seed.expose()));
        let Issuer { root, cluster } = self.issuer;
        Zeroizing::new(format!("g{}:{}:{root}:{cluster}", self.gen, seed.as_str()))
    }

    /// The root key that vouches for it, and the one cluster that it signs for.
    #[must_use]
    pub const fn issuer(&self) -> Issuer {
        self.issuer
    }

    /// The root key of the cluster this key signs for.
    #[must_use]
    pub const fn root(&self) -> RootId {
        self.issuer.root
    }

    /// What may be shown of it.
    #[must_use]
    pub fn card(&self) -> MapKeyCard {
        MapKeyCard {
            gen: self.gen,
            issuer: self.issuer,
            key: self.public().map_key_id(),
        }
    }

    #[must_use]
    pub const fn public(&self) -> &PublicKeys {
        &self.secret.public
    }

    /// The signature of a price list. It does not count as the signature of a map.
    ///
    /// # Errors
    /// The random source fails.
    pub fn sign_prices(&self, bytes: &[u8]) -> Result<String, CryptoError> {
        self.secret.sign(Purpose::Prices, bytes)
    }

    /// The signature of the record of a restore, for [`MapTrust::check_restore`]. In bytes and not in base64: it lies in a CBOR
    /// document.
    ///
    /// # Errors
    /// The random source fails.
    pub fn sign_restore(&self, bytes: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.secret.sign_bytes(Purpose::Restore, bytes)
    }

    /// The signature of the word that an entry of the metadata group is passed over, for [`MapTrust::check_skip`].
    ///
    /// # Errors
    /// The random source fails.
    pub fn sign_skip(&self, bytes: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.secret.sign_bytes(Purpose::Skip, bytes)
    }

    /// The signature of the text that tells one server where the operator's databases are, for [`crate::sign::check_signature`] with
    /// [`Purpose::Endpoints`].
    ///
    /// # Errors
    /// The random source fails.
    pub fn sign_endpoints(&self, text: &str) -> Result<String, CryptoError> {
        self.secret.sign(Purpose::Endpoints, text.as_bytes())
    }

    /// The signature of an order, for [`MapTrust::check_order`].
    ///
    /// # Errors
    /// The random source fails.
    pub fn sign_order(&self, order: Order, bytes: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.secret.sign_bytes(order.purpose(), bytes)
    }

    /// The key itself, for an order to one server: `azlin_orders::seal` signs under a domain of its own (`azlin-orders/1`), so its
    /// signature never counts as one of the signatures here. Everything else is signed by the methods of this type, each for its
    /// [`Purpose`].
    #[must_use]
    pub fn order_keys(&self) -> &SigningKeys {
        &self.secret.keys
    }

    pub(crate) fn sign_map(&self, body: &str) -> Result<String, CryptoError> {
        self.secret.sign(Purpose::Map, body.as_bytes())
    }

    pub(crate) fn sign_seeds(&self, text: &str) -> Result<String, CryptoError> {
        self.secret.sign(Purpose::Seeds, text.as_bytes())
    }
}

/// The number and the rest of `g<N>:<rest>`. A number is written in one way only: `g07` and `g+7` are none.
pub(crate) fn numbered(text: &str) -> Option<(u32, &str)> {
    let (number, rest) = text.trim().strip_prefix('g')?.split_once(':')?;
    let read: u32 = number.parse().ok()?;
    (read.to_string() == number).then_some((read, rest))
}

/// `<name of the root key>:<name of the cluster>`, as it stands in a stored map key and in its card.
pub(crate) fn issuer_in(text: &str) -> Option<Issuer> {
    let (root, cluster) = text.split_once(':')?;
    Some(Issuer {
        root: RootId::parse(root).ok()?,
        cluster: ClusterName::parse(cluster).ok()?,
    })
}

/// What a map key may tell everybody: its generation, its root, its cluster and its own name. The operator's computer keeps it beside
/// the key, so that a look at the map asks for no fingerprint. Written
/// `g<N>:<name of the map key>:<name of the root key>:<name of the cluster>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapKeyCard {
    pub gen: u32,
    pub issuer: Issuer,
    pub key: MapKeyId,
}

/// A text that is no [`MapKeyCard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "the public half of a map key is written as g<N>:<name of the map key>:<name of the root key>:<name of the cluster>"
)]
pub struct NotACard;

impl MapKeyCard {
    /// # Errors
    /// Any other text.
    pub fn parse(text: &str) -> Result<MapKeyCard, NotACard> {
        let (gen, rest) = numbered(text).ok_or(NotACard)?;
        let (key, issuer) = rest.split_once(':').ok_or(NotACard)?;
        Ok(MapKeyCard {
            gen,
            issuer: issuer_in(issuer).ok_or(NotACard)?,
            key: MapKeyId::parse(key).map_err(|_| NotACard)?,
        })
    }
}

impl fmt::Display for MapKeyCard {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Issuer { root, cluster } = self.issuer;
        write!(out, "g{}:{}:{root}:{cluster}", self.gen, self.key)
    }
}

/// A row of `map_keys`: a generation and the root's word for it. Nothing in it is believed before [`key_trust`] has checked it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRow {
    pub gen: u32,
    /// The cluster that the key signs for ([`ClusterName`]).
    pub cluster: String,
    /// What it may sign ([`Uses`]).
    pub uses: String,
    /// The lowest generation that still signs beside this one, at most `gen`.
    pub lowest: u32,
    /// The public key, base64.
    pub pubkey: String,
    /// The root's public key and its signature over the rest of the row, both base64, with a dot between them. Empty: nobody vouches.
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

    /// The root key and the cluster that this row claims to come from, unchecked. A program for development takes the first one it
    /// sees.
    #[must_use]
    pub fn claimed_issuer(&self) -> Option<Issuer> {
        let (root, _) = self.vouch.split_once('.')?;
        Some(Issuer {
            root: PublicKeys::parse(root).ok()?.root_id(),
            cluster: ClusterName::parse(&self.cluster).ok()?,
        })
    }

    /// The trust that this row alone gives, for the cluster that it names itself. For whoever holds one map and the row of its key: the
    /// map names its cluster as well, and [`crate::open::open`] has compared the two.
    #[must_use]
    pub fn trust_alone(&self, root: &RootId) -> MapTrust {
        let issuer = ClusterName::parse(&self.cluster).map(|cluster| Issuer {
            root: *root,
            cluster,
        });
        key_trust(issuer.ok().as_ref(), &[], std::slice::from_ref(self))
    }

    /// What the root signs: six lines. The public key comes last, and [`KeyRow::check`] takes no row in which one of the others holds
    /// a line break.
    fn vouched_text(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            self.gen, self.lowest, self.activated_at, self.cluster, self.uses, self.pubkey
        )
    }

    /// The one place that says whether the root key of `issuer` vouches for this key: for the servers, for azctl, for the token server
    /// and for the apps.
    ///
    /// What the key may sign is read last, when the root's signature holds. So [`KeyFault::NoUses`] is the word of the root itself, and
    /// a server may stop for it until it is updated. Example: anybody who can write into the database adds a row with the word
    /// `everything`. It is refused as one that the root never signed, and no server stops.
    fn check(&self, issuer: &Issuer) -> Result<MapPin, KeyFault> {
        let key = PublicKeys::parse(&self.pubkey).map_err(|_| KeyFault::NotAKey)?;
        let (voucher, signature) = self.vouch.split_once('.').ok_or(KeyFault::NoVouch)?;
        let voucher = PublicKeys::parse(voucher).map_err(|_| KeyFault::NoVouch)?;
        if voucher.root_id() != issuer.root {
            return Err(KeyFault::OtherRoot);
        }
        voucher
            .verify(Purpose::Vouch, self.vouched_text().as_bytes(), signature)
            .map_err(|_| KeyFault::BadVouch)?;
        if ClusterName::parse(&self.cluster) != Ok(issuer.cluster) {
            return Err(KeyFault::OtherCluster);
        }
        if self.lowest > self.gen {
            return Err(KeyFault::EndsItself);
        }
        let uses = Uses::parse(&self.uses).map_err(|_| KeyFault::NoUses)?;
        Ok(MapPin {
            gen: self.gen,
            key,
            uses,
            lowest: self.lowest,
            activated_at: self.activated_at,
        })
    }
}

/// A map key that the root vouched for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapPin {
    pub gen: u32,
    pub key: PublicKeys,
    /// What the root lets it sign.
    pub uses: Uses,
    /// No generation below this one signs any more.
    pub lowest: u32,
    pub activated_at: i64,
}

/// Why a signature by a map key does not count, whatever the time is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotSigned {
    /// The root key does not let it sign such a thing.
    NotItsUse,
    BadSignature,
}

impl MapPin {
    /// Whether this key signed `message` for `purpose`, and may sign such a thing.
    pub(crate) fn verify(
        &self,
        purpose: Purpose,
        message: &[u8],
        signature: &str,
    ) -> Result<(), NotSigned> {
        self.may_sign(purpose)?;
        self.key
            .verify(purpose, message, signature)
            .map_err(|_| NotSigned::BadSignature)
    }

    fn verify_bytes(
        &self,
        purpose: Purpose,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), NotSigned> {
        self.may_sign(purpose)?;
        self.key
            .verify_bytes(purpose, message, signature)
            .map_err(|_| NotSigned::BadSignature)
    }

    fn may_sign(&self, purpose: Purpose) -> Result<(), NotSigned> {
        match purpose.allowed_by() {
            Some(one) if self.uses.holds(one) => Ok(()),
            Some(_) | None => Err(NotSigned::NotItsUse),
        }
    }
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
    /// The root key vouches for it in another of the operator's clusters.
    #[error("it is a key of another cluster")]
    OtherCluster,
    /// The root signed this row, and it lets the key sign something that this program does not know. A later release has added a use.
    #[error("the root key lets it sign something that this release does not know")]
    NoUses,
    /// The lowest generation that still signs is above its own.
    #[error("it ends its own generation")]
    EndsItself,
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

/// Why a signature under the record of a restore, under the word that an entry is passed over, or under an order does not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RestoreSigRefusal {
    /// The root vouched for no such key, or this reader has not got its row yet.
    #[error("no map key that this reader trusts has the name {key}")]
    UnknownKey { key: MapKeyId },
    #[error("the root key does not let map key {key_gen} sign this")]
    NotItsUse { key_gen: u32 },
    #[error("the signature of map key {key_gen} does not hold")]
    BadSignature { key_gen: u32 },
    #[error("map key {key_gen} was replaced and no longer signs")]
    RetiredKey { key_gen: u32 },
}

/// Which map keys a reader believes: those that its root vouched for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapTrust {
    issuer: Option<Issuer>,
    trusted: Vec<MapPin>,
    rows: Vec<KeyRow>,
    refused: Vec<KeyRefusal>,
}

/// The map keys that the root key of `issuer` vouched for in its cluster, among the rows this reader has `held` since before and the
/// `offered` ones. A row it held comes first: whoever deletes generation 2 from the database does not bring generation 1 back, and a
/// second key under the same number is not taken. A reader that was told no issuer believes no key.
#[must_use]
pub fn key_trust(issuer: Option<&Issuer>, held: &[KeyRow], offered: &[KeyRow]) -> MapTrust {
    let Some(issuer) = issuer else {
        return MapTrust::default();
    };
    let mut out = MapTrust {
        issuer: Some(*issuer),
        ..MapTrust::default()
    };
    for row in held.iter().chain(offered) {
        if out.rows.contains(row) {
            continue;
        }
        let checked = match out.pin(row.gen) {
            Some(_) => Err(KeyFault::Taken),
            None => row.check(issuer),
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
    /// The root key and the cluster it starts from; none when this reader was told none.
    #[must_use]
    pub const fn issuer(&self) -> Option<&Issuer> {
        self.issuer.as_ref()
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

    /// The lowest generation that still signs, as far as the root has said so. 0 while it believes no key.
    #[must_use]
    pub fn lowest(&self) -> u32 {
        self.trusted.iter().map(|p| p.lowest).max().unwrap_or(0)
    }

    /// When `gen` stops to count: a day after the next generation begins, or with the first one whose word ends it at once. `None` while
    /// it is the newest.
    #[must_use]
    pub fn retires_at(&self, gen: u32) -> Option<i64> {
        let later = self.trusted.iter().filter(|p| p.gen > gen);
        later
            .map(|p| {
                if p.lowest > gen {
                    p.activated_at
                } else {
                    p.activated_at.saturating_add(KEY_OVERLAP_SECS)
                }
            })
            .min()
    }

    /// Whether `gen` still signs at `now`. A generation that the root has ended counts at no time. For the day of overlap the clock
    /// decides, and one that is behind lets an old generation go on; for maps the chain decides as well ([`crate::sign::accept`]), and
    /// there no clock brings it back.
    #[must_use]
    pub fn accepts(&self, gen: u32, now: i64) -> bool {
        self.pin(gen).is_some()
            && gen >= self.lowest()
            && self.retires_at(gen).is_none_or(|end| now < end)
    }

    /// The map keys that may give an order to one server at `now`, each with its generation: those that the root lets sign `orders` and
    /// that still sign.
    #[must_use]
    pub fn order_signers(&self, now: i64) -> Vec<(u32, PublicKeys)> {
        self.trusted
            .iter()
            .filter(|pin| pin.uses.holds(Use::Orders) && self.accepts(pin.gen, now))
            .map(|pin| (pin.gen, pin.key.clone()))
            .collect()
    }

    /// The public half of the root key, out of a row whose signature it made. `None` as long as this reader believes no map key.
    #[must_use]
    pub fn root_key(&self) -> Option<PublicKeys> {
        let (root, _) = self.rows.first()?.vouch.split_once('.')?;
        PublicKeys::parse(root).ok()
    }

    /// Whether `signature` is that of the map key `key` under `bytes`, the record of a restore, and this key still signs at `now`.
    ///
    /// A restore is the one thing that takes a device back to an older state. So a key that was replaced counts here no longer than
    /// it does for a map: whoever finds generation 1 a week after generation 2 began sets nobody back with it. This holds for a
    /// reader that knows generation 2 and whose clock is right. An app builds its trust from the key of its newest map alone
    /// ([`crate::open::Opened::key`], [`KeyRow::trust_alone`]), and then no clock brings generation 1 back.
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
        self.check_by_name(Purpose::Restore, key, bytes, signature, now)
    }

    /// Whether `signature` is that of the map key `key` under `bytes`, the word that an entry of the metadata group is passed over, and
    /// this key still signs at `now`. The same rules as for a restore ([`MapTrust::check_restore`]): with it the group goes on without
    /// a change that it has taken already, so a key that was replaced says nothing here either.
    ///
    /// # Errors
    /// Why it does not count.
    pub fn check_skip(
        &self,
        key: &MapKeyId,
        bytes: &[u8],
        signature: &[u8],
        now: i64,
    ) -> Result<(), RestoreSigRefusal> {
        self.check_by_name(Purpose::Skip, key, bytes, signature, now)
    }

    /// Whether `signature` is that of the map key `key` under `bytes`, an order of the operator of this kind, and this key still signs at
    /// `now`. The same rules as for a restore ([`MapTrust::check_restore`]). The signature of one kind of order never counts for the other.
    ///
    /// # Errors
    /// Why it does not count.
    pub fn check_order(
        &self,
        order: Order,
        key: &MapKeyId,
        bytes: &[u8],
        signature: &[u8],
        now: i64,
    ) -> Result<(), RestoreSigRefusal> {
        self.check_by_name(order.purpose(), key, bytes, signature, now)
    }

    fn check_by_name(
        &self,
        purpose: Purpose,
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
        pin.verify_bytes(purpose, bytes, signature)
            .map_err(|why| match why {
                NotSigned::NotItsUse => RestoreSigRefusal::NotItsUse { key_gen },
                NotSigned::BadSignature => RestoreSigRefusal::BadSignature { key_gen },
            })?;
        if !self.accepts(key_gen, now) {
            return Err(RestoreSigRefusal::RetiredKey { key_gen });
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
