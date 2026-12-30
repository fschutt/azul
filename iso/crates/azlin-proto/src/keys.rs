//! Keys and sealing (§4.7, §4.9).
//!
//! - A node's 32-byte seed yields its Ed25519 identity (its admin port, what it signs), its box keys
//!   (they receive the sealed block key) and its signing keys on the links to the other servers
//!   (azul-crypto's suite 3).
//! - A block has a box key; secrets in Turso are sealed to its public half.
//! - Release signing is Ed25519 over `SHA256SUMS`.
//!
//! A box key has one of two forms, and every text says which it is:
//!
//! - strong, since 2026-12-22: P-384 with ML-KEM-1024 (azul-crypto's suite 3). Its texts start with
//!   [`STRONG`]. What is sealed to it stays shut for somebody who copies the database today and has
//!   a quantum computer later.
//! - X25519 (libsodium's sealed box), as made before: plain base64. It is read, and sealed to where a
//!   row still names such a key, until `azctl secrets strong` has changed the keys of that
//!   environment.

use azul_crypto::ids::SuiteId;
use azul_crypto::kdf::{kdf, mac, Context};
use azul_crypto::kem::{kem_keygen_from_seed, kem_public_len, KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::sig::SigningKeys;
use crypto_box::aead::rand_core::{CryptoRng, RngCore};
use ed25519_dalek::{Signer, Verifier};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{b64, b64_decode, random_bytes};

mod store;
pub use store::{HasStoreKeys, StoreKeys};

/// What the texts of the strong form start with: a public key, a sealed secret, a key as the
/// keychain keeps it, and (as bytes) a block's key as it is sealed to a node.
pub const STRONG: &str = "s3:";
/// What every strong box is bound to beside its key: a box of another program of ours that was
/// sealed to the same key does not open as one of these.
const BOX_CONTEXT: &[u8] = b"azlin storage box v1";
/// The bytes of the suite number in front of a strong public key.
const SUITE_LEN: usize = 2;

/// `rand_core 0.6` adapter over the OS random source, for the `crypto_box` API.
pub struct SysRng;

impl RngCore for SysRng {
    fn next_u32(&mut self) -> u32 {
        let mut b = [0u8; 4];
        random_bytes(&mut b);
        u32::from_le_bytes(b)
    }
    fn next_u64(&mut self) -> u64 {
        let mut b = [0u8; 8];
        random_bytes(&mut b);
        u64::from_le_bytes(b)
    }
    fn fill_bytes(&mut self, dest: &mut [u8]) {
        random_bytes(dest)
    }
    fn try_fill_bytes(
        &mut self,
        dest: &mut [u8],
    ) -> Result<(), crypto_box::aead::rand_core::Error> {
        random_bytes(dest);
        Ok(())
    }
}
impl CryptoRng for SysRng {}

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("bad key encoding")]
    Encoding,
    #[error("bad key length: {0} bytes")]
    Length(usize),
    #[error("sealed box could not be opened")]
    Unseal,
    #[error("sealed for a key of the other form (X25519 or strong)")]
    Form,
    #[error("bad signature")]
    Signature,
}

/// 32 random bytes, the root of a node's identity. Never in the image (D3).
#[derive(Clone, Serialize, Deserialize)]
pub struct Seed(#[serde(with = "serde_b64")] pub [u8; 32]);

impl std::fmt::Debug for Seed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seed(..)")
    }
}

impl Seed {
    pub fn generate() -> Self {
        let mut b = [0u8; 32];
        random_bytes(&mut b);
        Seed(b)
    }

    pub fn from_b64(s: &str) -> Result<Self, KeyError> {
        let s = s.strip_prefix("base64:").unwrap_or(s);
        let v = b64_decode(s).ok_or(KeyError::Encoding)?;
        Ok(Seed(
            v.try_into()
                .map_err(|v: Vec<u8>| KeyError::Length(v.len()))?,
        ))
    }

    pub fn to_b64(&self) -> String {
        format!("base64:{}", b64(&self.0))
    }

    /// The Ed25519 identity derived from the seed.
    pub fn identity(&self) -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&blake3::derive_key(
            "azlin node identity v1",
            &self.0,
        ))
    }

    /// The node's box key: both forms, each derived from the seed by a context of its own, so that
    /// whoever works out one of them has nothing of the other. It opens what was sealed to either.
    pub fn box_key(&self) -> BoxKey {
        let seed = blake3::derive_key("azlin node box strong v1", &self.0);
        BoxKey {
            x25519: Some(self.x25519()),
            strong: Some(StrongKey::from_seed(seed)),
        }
    }

    fn x25519(&self) -> crypto_box::SecretKey {
        crypto_box::SecretKey::from_bytes(blake3::derive_key("azlin node box v1", &self.0))
    }

    /// Both public halves as a node was registered with before the strong form (`sign_pubkey`, the
    /// X25519 `box_pubkey`), base64.
    pub fn public_keys(&self) -> (String, String) {
        (
            b64(self.identity().verifying_key().as_bytes()),
            b64(&self.x25519().public_key().to_bytes()),
        )
    }

    /// The keys the node proves itself with to the other servers (`libs/mesh`): Ed25519 with
    /// ML-DSA-87, suite 3, derived by a context of their own. `nodes.mesh_id` names them.
    // the one error is a secret of another length than the suite's: two seeds of 32 bytes
    #[allow(clippy::expect_used)]
    pub fn mesh_keys(&self) -> SigningKeys {
        let mut seeds = Zeroizing::new([0u8; 64]);
        blake3::Hasher::new_derive_key("azlin node mesh strong v1")
            .update(&self.0)
            .finalize_xof()
            .fill(&mut *seeds);
        SigningKeys::from_bytes(SUITE_STRONG_1024, &*seeds).expect("suite 3 is built in")
    }

    /// The tag of a file that only this server writes: HMAC-SHA-512 with a key that the seed gives for `label` alone. Whoever can write on
    /// the disk and does not know the seed makes no file that counts.
    ///
    /// # Errors
    /// Never for the lengths that are used here; a length that the key derivation refuses is one.
    pub fn file_tag(&self, label: &'static str, data: &[u8]) -> Result<[u8; 64], KeyError> {
        let mut key = Zeroizing::new([0u8; 64]);
        kdf(&Context(label), &[&self.0], &mut *key).map_err(|_| KeyError::Encoding)?;
        mac(&*key, data).map_err(|_| KeyError::Encoding)
    }

    /// The public half of the node's strong box key, as `nodes.box_pubkey` names it.
    pub fn strong_public(&self) -> String {
        self.box_key().public_b64()
    }
}

/// A strong key pair, made from 32 random bytes: they are what is stored.
struct StrongKey {
    seed: crate::Secret<[u8; 32]>,
    public: KemPublic,
    secret: KemSecret,
}

impl StrongKey {
    // the one error of the key generation is a suite this build does not know
    #[allow(clippy::expect_used)]
    fn from_seed(seed: [u8; 32]) -> std::sync::Arc<StrongKey> {
        let (public, secret) =
            kem_keygen_from_seed(SUITE_STRONG_1024, &seed).expect("suite 3 is built in");
        std::sync::Arc::new(StrongKey {
            seed: crate::Secret::new(seed),
            public,
            secret,
        })
    }

    fn public_text(&self) -> String {
        let suite = self.public.suite.0.to_be_bytes();
        format!(
            "{STRONG}{}",
            b64(&[&suite[..], &self.public.bytes].concat())
        )
    }
}

/// A box key pair: a block's, or any sealing recipient's. One form, or both for a node
/// ([`Seed::box_key`]).
#[derive(Clone)]
pub struct BoxKey {
    x25519: Option<crypto_box::SecretKey>,
    strong: Option<std::sync::Arc<StrongKey>>,
}

impl BoxKey {
    /// A new strong key.
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        random_bytes(&mut seed);
        Self::from_seed(seed)
    }

    /// A new X25519 key: for a block whose nodes are not all known by a strong key yet, and for
    /// the tests of what was made before.
    pub fn generate_x25519() -> Self {
        BoxKey {
            x25519: Some(crypto_box::SecretKey::generate(&mut SysRng)),
            strong: None,
        }
    }

    /// The strong key of `seed`.
    pub fn from_seed(seed: [u8; 32]) -> Self {
        BoxKey {
            x25519: None,
            strong: Some(StrongKey::from_seed(seed)),
        }
    }

    /// The key a sealed block key holds: 32 bytes are an X25519 secret, [`STRONG`] and 32 bytes
    /// the seed of a strong key.
    pub fn from_secret(b: &[u8]) -> Result<Self, KeyError> {
        if let Some(seed) = b.strip_prefix(STRONG.as_bytes()) {
            return Ok(Self::from_seed(
                seed.try_into().map_err(|_| KeyError::Length(b.len()))?,
            ));
        }
        let key: [u8; 32] = b.try_into().map_err(|_| KeyError::Length(b.len()))?;
        Ok(BoxKey {
            x25519: Some(crypto_box::SecretKey::from_bytes(key)),
            strong: None,
        })
    }

    /// The secret as [`BoxKey::from_secret`] reads it: what is sealed to the block's nodes.
    pub fn secret(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(match (&self.strong, &self.x25519) {
            (Some(k), _) => [STRONG.as_bytes(), &k.seed.expose()[..]].concat(),
            (None, Some(k)) => k.to_bytes().to_vec(),
            (None, None) => Vec::new(),
        })
    }

    pub fn from_b64(s: &str) -> Result<Self, KeyError> {
        let Some(strong) = s.trim().strip_prefix(STRONG) else {
            return Self::from_secret(&bytes32(s)?);
        };
        // the seed, and after a space the older key kept beside it ([`BoxKey::made_strong`])
        let mut parts = strong.splitn(2, ' ');
        let key = Self::from_seed(bytes32(parts.next().unwrap_or_default())?);
        let older = parts
            .next()
            .map(|b| Self::from_secret(&bytes32(b)?))
            .transpose()?;
        Ok(BoxKey {
            x25519: older.and_then(|k| k.x25519),
            strong: key.strong,
        })
    }

    /// The secret as a text, for the keychain ([`BoxKey::from_b64`]).
    pub fn to_b64(&self) -> String {
        match (&self.strong, &self.x25519) {
            (Some(k), Some(older)) => {
                format!(
                    "{STRONG}{} {}",
                    b64(&k.seed.expose()[..]),
                    b64(&older.to_bytes())
                )
            }
            (Some(k), None) => format!("{STRONG}{}", b64(&k.seed.expose()[..])),
            (None, Some(k)) => b64(&k.to_bytes()),
            (None, None) => String::new(),
        }
    }

    /// The public half, as a row names it: the strong one where the key has both.
    pub fn public_b64(&self) -> String {
        match (&self.strong, &self.x25519) {
            (Some(k), _) => k.public_text(),
            (None, Some(k)) => b64(&k.public_key().to_bytes()),
            (None, None) => String::new(),
        }
    }

    /// A new strong key that also keeps this one's X25519 half, to open what was sealed to it: for
    /// a key of the operator's whose rows somebody may still be writing.
    pub fn made_strong(&self) -> BoxKey {
        BoxKey {
            x25519: self.x25519.clone(),
            strong: Self::generate().strong,
        }
    }

    /// Whether this is a strong key.
    pub fn is_strong(&self) -> bool {
        self.strong.is_some()
    }

    /// Opens a sealed text of either form.
    pub fn unseal_b64(&self, sealed: &str) -> Result<Vec<u8>, KeyError> {
        match sealed.trim().strip_prefix(STRONG) {
            Some(envelope) => {
                let envelope = b64_decode(envelope).ok_or(KeyError::Encoding)?;
                self.open_strong(BOX_CONTEXT, &envelope)
                    .map(|plain| plain.to_vec())
            }
            None => {
                let key = self.x25519.as_ref().ok_or(KeyError::Form)?;
                let sealed = b64_decode(sealed).ok_or(KeyError::Encoding)?;
                key.unseal(&sealed).map_err(|_| KeyError::Unseal)
            }
        }
    }
}

impl BoxKey {
    /// Opens a suite 3 envelope that was sealed to this key for `context` ([`seal_strong`]).
    ///
    /// # Errors
    /// The key has no strong half, or the envelope is for another key or another context, or was changed.
    pub fn open_strong(
        &self,
        context: &[u8],
        envelope: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        let key = self.strong.as_ref().ok_or(KeyError::Form)?;
        azul_crypto::seal::open(&Policy::strongest(), &key.secret, context, envelope)
            .map_err(|_| KeyError::Unseal)
    }
}

/// `plaintext` in a suite 3 envelope for the strong public key `pubkey`, bound to `context`. An example of a context: which key of
/// which group this is and for which server, so that key 5 shown as key 6 does not open.
///
/// # Errors
/// `pubkey` is no strong public key, or the system gave no random bytes.
pub fn seal_strong(
    pubkey: &str,
    context: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, KeyError> {
    let text = pubkey.trim().strip_prefix(STRONG).ok_or(KeyError::Form)?;
    azul_crypto::seal::seal_to(
        &Policy::strongest(),
        &strong_public(text)?,
        context,
        plaintext,
        &mut azul_crypto::rng::OsRng,
    )
    .map_err(|_| KeyError::Unseal)
}

/// Whether the public key `pubkey` is a strong one.
pub fn is_strong(pubkey: &str) -> bool {
    pubkey.trim().starts_with(STRONG)
}

/// Whether `pubkey` is a strong public key that can be sealed to, in full.
pub fn check_strong(pubkey: &str) -> Result<(), KeyError> {
    strong_public_of(pubkey).map(drop)
}

/// The strong public key that `pubkey` names. The signed map has the hash of it (`BoxId`), and a key is the one of a server only when
/// both fit.
pub fn strong_public_of(pubkey: &str) -> Result<KemPublic, KeyError> {
    strong_public(pubkey.trim().strip_prefix(STRONG).ok_or(KeyError::Form)?)
}

/// Seals `plaintext` to a public key of either form, as it is stored in Turso: a strong key gets
/// azul-crypto's envelope, an X25519 key libsodium's sealed box.
pub fn seal_to_b64(pubkey: &str, plaintext: &[u8]) -> Result<String, KeyError> {
    if !is_strong(pubkey) {
        let pk = crypto_box::PublicKey::from_bytes(bytes32(pubkey)?);
        return pk
            .seal(&mut SysRng, plaintext)
            .map(|v| b64(&v))
            .map_err(|_| KeyError::Unseal);
    }
    let sealed = seal_strong(pubkey, BOX_CONTEXT, plaintext)?;
    Ok(format!("{STRONG}{}", b64(&sealed)))
}

/// A strong public key from its text after [`STRONG`]: the suite number, big endian, and the
/// bundle of exactly its length.
fn strong_public(text: &str) -> Result<KemPublic, KeyError> {
    let len = SUITE_LEN + kem_public_len(SUITE_STRONG_1024).map_err(|_| KeyError::Form)?;
    let bytes = b64_decode(text).ok_or(KeyError::Encoding)?;
    if bytes.len() != len {
        return Err(KeyError::Length(bytes.len()));
    }
    let (suite, bundle) = bytes
        .split_first_chunk::<SUITE_LEN>()
        .ok_or(KeyError::Encoding)?;
    let public = KemPublic {
        suite: SuiteId(u16::from_be_bytes(*suite)),
        bytes: bundle.to_vec(),
    };
    if public.suite != SUITE_STRONG_1024 {
        return Err(KeyError::Form);
    }
    public.validate().map_err(|_| KeyError::Encoding)?;
    Ok(public)
}

/// 32 bytes of standard base64 (padding optional, surrounding white space ignored): every key.
pub(crate) fn bytes32(s: &str) -> Result<[u8; 32], KeyError> {
    let v = b64_decode(s.trim()).ok_or(KeyError::Encoding)?;
    v.try_into().map_err(|v: Vec<u8>| KeyError::Length(v.len()))
}

/// Ed25519 helpers for signatures over arbitrary bytes (releases, lockdown requests, recovery keys).
pub mod ed {
    use super::*;

    pub fn signing_key_from_b64(s: &str) -> Result<ed25519_dalek::SigningKey, KeyError> {
        Ok(ed25519_dalek::SigningKey::from_bytes(&bytes32(s)?))
    }

    pub fn verifying_key_from_b64(s: &str) -> Result<ed25519_dalek::VerifyingKey, KeyError> {
        ed25519_dalek::VerifyingKey::from_bytes(&bytes32(s)?).map_err(|_| KeyError::Encoding)
    }

    /// The length of a signature [`sign_b64`] writes: 64 bytes in standard base64 with padding. A
    /// reader that wants only rows of the shape a signer writes (the restore sweep's SQL, X-DELTA-OFFSITE4-1)
    /// takes the length from here, and `a_signature_has_the_length_the_sql_filters_take` holds the two to
    /// one another.
    pub const SIG_B64_LEN: usize = 4 * ed25519_dalek::SIGNATURE_LENGTH.div_ceil(3);

    pub fn sign_b64(key: &ed25519_dalek::SigningKey, msg: &[u8]) -> String {
        b64(&key.sign(msg).to_bytes())
    }

    pub fn verify_b64(pubkey_b64: &str, msg: &[u8], sig_b64: &str) -> Result<(), KeyError> {
        let vk = verifying_key_from_b64(pubkey_b64)?;
        let sig = b64_decode(sig_b64).ok_or(KeyError::Encoding)?;
        let sig = ed25519_dalek::Signature::from_slice(&sig).map_err(|_| KeyError::Encoding)?;
        vk.verify(msg, &sig).map_err(|_| KeyError::Signature)
    }

    /// PKCS#8 v1 DER of an Ed25519 private key (RFC 8410): a fixed prefix plus the 32-byte seed.
    /// The PKCS#8 v1 prefix of an Ed25519 private key (RFC 8410): `302e020100300506032b657004220420`.
    const PKCS8_PREFIX: [u8; 16] = [
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    /// The SubjectPublicKeyInfo prefix of an Ed25519 public key: `302a300506032b6570032100`.
    const SPKI_PREFIX: [u8; 12] = [
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];

    pub fn pkcs8_der(key: &ed25519_dalek::SigningKey) -> Vec<u8> {
        let mut v = PKCS8_PREFIX.to_vec();
        v.extend_from_slice(key.as_bytes());
        v
    }

    pub fn pkcs8_pem(key: &ed25519_dalek::SigningKey) -> String {
        pem("PRIVATE KEY", &pkcs8_der(key))
    }

    /// SubjectPublicKeyInfo DER of an Ed25519 public key.
    pub fn spki_der(key: &ed25519_dalek::VerifyingKey) -> Vec<u8> {
        let mut v = SPKI_PREFIX.to_vec();
        v.extend_from_slice(key.as_bytes());
        v
    }

    pub fn spki_pem(key: &ed25519_dalek::VerifyingKey) -> String {
        pem("PUBLIC KEY", &spki_der(key))
    }

    pub fn pem(label: &str, der: &[u8]) -> String {
        let body = b64(der);
        // base64 is ASCII, so the lossy form is the text itself
        let lines: Vec<String> = body
            .as_bytes()
            .chunks(64)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect();
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            lines.join("\n")
        )
    }
}

mod serde_b64 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("base64:{}", crate::b64(v)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let s = String::deserialize(d)?;
        super::Seed::from_b64(&s)
            .map(|x| x.0)
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys of the links come from the seed alone, are of suite 3, and are none of the seed's other keys.
    #[test]
    fn the_keys_of_the_links_come_from_the_seed_and_are_keys_of_their_own() {
        let (one, two) = (Seed::generate(), Seed::generate());
        let public = |seed: &Seed| seed.mesh_keys().verify_keys().to_bytes();
        assert_eq!(public(&one), public(&one), "the same after a restart");
        assert_ne!(public(&one), public(&two));
        assert_eq!(one.mesh_keys().suite(), SUITE_STRONG_1024);
        let identity = one.identity().verifying_key().to_bytes();
        let links = public(&one);
        assert!(
            !links.windows(32).any(|part| part == identity),
            "not the key that signs receipts and the admin port's certificate"
        );
    }

    #[test]
    fn a_secret_opens_with_its_key_in_both_forms_and_with_no_other() {
        for make in [BoxKey::generate, BoxKey::generate_x25519] {
            let block = make();
            let sealed = seal_to_b64(&block.public_b64(), b"secret").unwrap();
            assert_eq!(block.unseal_b64(&sealed).unwrap(), b"secret");
            assert!(make().unseal_b64(&sealed).is_err());
            assert_eq!(sealed.starts_with(STRONG), block.is_strong());
            // the key survives both of its own texts
            for again in [
                BoxKey::from_b64(&block.to_b64()).unwrap(),
                BoxKey::from_secret(&block.secret()).unwrap(),
            ] {
                assert_eq!(again.public_b64(), block.public_b64());
                assert_eq!(again.unseal_b64(&sealed).unwrap(), b"secret");
            }
        }
        assert!(BoxKey::generate().is_strong());
        assert!(is_strong(&BoxKey::generate().public_b64()));
        assert!(!is_strong(&BoxKey::generate_x25519().public_b64()));
    }

    /// A node opens what was sealed to it before and after the change of its key, and the key made
    /// before says nothing about the strong one: they come from the seed by separate contexts.
    #[test]
    fn a_node_opens_both_forms_and_its_older_key_does_not_give_away_the_strong_one() {
        let seed = Seed::generate();
        let (_, older) = seed.public_keys();
        let strong = seed.strong_public();
        assert!(is_strong(&strong) && !is_strong(&older));
        let node = seed.box_key();
        for to in [&older, &strong] {
            let sealed = seal_to_b64(to, b"block key").unwrap();
            assert_eq!(node.unseal_b64(&sealed).unwrap(), b"block key");
        }
        // somebody who worked out the X25519 secret from its public half
        let broken = seed.x25519().to_bytes();
        let sealed = seal_to_b64(&strong, b"block key").unwrap();
        let theirs = BoxKey::from_secret(&broken).unwrap();
        assert!(matches!(theirs.unseal_b64(&sealed), Err(KeyError::Form)));
        for guess in [
            broken,
            blake3::derive_key("azlin node box strong v1", &broken),
        ] {
            assert!(matches!(
                BoxKey::from_seed(guess).unseal_b64(&sealed),
                Err(KeyError::Unseal)
            ));
        }
        assert_eq!(strong, Seed(seed.0).strong_public(), "the same every time");
    }

    /// The operator's own keys: the new key opens what was sealed to the old one, its public half is
    /// the strong one, and both survive the keychain.
    #[test]
    fn a_key_made_strong_still_opens_what_was_sealed_before() {
        let older = BoxKey::generate_x25519();
        let before = seal_to_b64(&older.public_b64(), b"serial").unwrap();
        let key = older.made_strong();
        assert!(is_strong(&key.public_b64()));
        assert!(check_strong(&key.public_b64()).is_ok());
        assert!(check_strong(&older.public_b64()).is_err());
        let after = seal_to_b64(&key.public_b64(), b"serial").unwrap();
        let again = BoxKey::from_b64(&key.to_b64()).unwrap();
        for k in [&key, &again] {
            assert_eq!(k.unseal_b64(&before).unwrap(), b"serial");
            assert_eq!(k.unseal_b64(&after).unwrap(), b"serial");
        }
        assert_eq!(again.public_b64(), key.public_b64());
        assert!(older.unseal_b64(&after).is_err());
        assert!(BoxKey::from_b64(&format!("{} x", key.to_b64())).is_err());
    }

    /// The weaker form never comes back by itself: a strong key takes no X25519 box, and a box
    /// whose mark is cut off or put on is no box.
    #[test]
    fn a_box_of_one_form_is_not_read_as_the_other() {
        let (strong, older) = (BoxKey::generate(), BoxKey::generate_x25519());
        let to_strong = seal_to_b64(&strong.public_b64(), b"x").unwrap();
        let to_older = seal_to_b64(&older.public_b64(), b"x").unwrap();
        assert!(matches!(strong.unseal_b64(&to_older), Err(KeyError::Form)));
        assert!(matches!(older.unseal_b64(&to_strong), Err(KeyError::Form)));
        let cut = to_strong.strip_prefix(STRONG).unwrap();
        assert!(older.unseal_b64(cut).is_err());
        assert!(strong.unseal_b64(&format!("{STRONG}{to_older}")).is_err());
        // an envelope of the same suite and key for another purpose
        let public = strong_public(strong.public_b64().strip_prefix(STRONG).unwrap()).unwrap();
        let other = azul_crypto::seal::seal_to(
            &Policy::strongest(),
            &public,
            b"another purpose",
            b"x",
            &mut azul_crypto::rng::OsRng,
        )
        .unwrap();
        assert!(matches!(
            strong.unseal_b64(&format!("{STRONG}{}", b64(&other))),
            Err(KeyError::Unseal)
        ));
        // a public key of another suite, cut, or with a byte changed in its curve point
        let raw = b64_decode(strong.public_b64().strip_prefix(STRONG).unwrap()).unwrap();
        let mut suite = raw.clone();
        suite[1] = 1;
        let mut point = raw.clone();
        point[SUITE_LEN + 5] ^= 1;
        for bad in [&suite[..], &point, &raw[..raw.len() - 1], &[]] {
            assert!(seal_to_b64(&format!("{STRONG}{}", b64(bad)), b"x").is_err());
        }
    }

    /// TESTREVIEW27 (keys.rs:241): each malformed input gets its own error, never a panic or a
    /// key: a sealed box flipped, cut or for another key; base64 that is not; a key of 31 or 33
    /// bytes; a signature of the wrong length, flipped, or under another key.
    #[test]
    fn each_malformed_key_box_or_signature_is_refused_by_its_error() {
        for block in [BoxKey::generate(), BoxKey::generate_x25519()] {
            let mark = if block.is_strong() { STRONG } else { "" };
            let text = seal_to_b64(&block.public_b64(), b"secret").unwrap();
            let sealed = b64_decode(text.strip_prefix(mark).unwrap()).unwrap();
            let open = |b: &[u8]| block.unseal_b64(&format!("{mark}{}", b64(b)));
            assert_eq!(open(&sealed).unwrap(), b"secret");
            for at in [0, sealed.len() / 2, sealed.len() - 1] {
                let mut flipped = sealed.clone();
                flipped[at] ^= 1;
                assert!(matches!(open(&flipped), Err(KeyError::Unseal)), "{at}");
            }
            for cut in [sealed.len() - 1, 10, 0] {
                assert!(
                    matches!(open(&sealed[..cut]), Err(KeyError::Unseal)),
                    "{cut}"
                );
            }
            assert!(matches!(
                block.unseal_b64(&format!("{mark}not base64!")),
                Err(KeyError::Encoding)
            ));
            assert!(matches!(
                seal_to_b64(&format!("{mark}not base64!"), b"x"),
                Err(KeyError::Encoding)
            ));
        }
        for n in [31usize, 33] {
            let short = b64(&vec![7u8; n]);
            assert!(
                matches!(Seed::from_b64(&short), Err(KeyError::Length(m)) if m == n),
                "{n}"
            );
            for mark in ["", STRONG] {
                let text = format!("{mark}{short}");
                assert!(matches!(BoxKey::from_b64(&text), Err(KeyError::Length(m)) if m == n));
                assert!(matches!(seal_to_b64(&text, b"x"), Err(KeyError::Length(m)) if m == n));
            }
            assert!(BoxKey::from_secret(&vec![7u8; n]).is_err());
            assert!(BoxKey::from_secret(&[STRONG.as_bytes(), &vec![7u8; n]].concat()).is_err());
            assert!(matches!(
                ed::verifying_key_from_b64(&short),
                Err(KeyError::Length(m)) if m == n
            ));
        }
        assert!(Seed::from_b64(&format!("base64:{}", b64(&[7u8; 32]))).is_ok());
        let seed = Seed::generate();
        let (pk, _) = seed.public_keys();
        let sig = ed::sign_b64(&seed.identity(), b"hello");
        let raw = b64_decode(&sig).unwrap();
        assert!(matches!(
            ed::verify_b64(&pk, b"hello", &b64(&raw[..63])),
            Err(KeyError::Encoding)
        ));
        let mut long = raw.clone();
        long.push(0);
        assert!(matches!(
            ed::verify_b64(&pk, b"hello", &b64(&long)),
            Err(KeyError::Encoding)
        ));
        assert!(matches!(
            ed::verify_b64(&pk, b"hello", "!!"),
            Err(KeyError::Encoding)
        ));
        let mut bent = raw.clone();
        bent[0] ^= 1;
        assert!(ed::verify_b64(&pk, b"hello", &b64(&bent)).is_err());
        let (other, _) = Seed::generate().public_keys();
        assert!(matches!(
            ed::verify_b64(&other, b"hello", &sig),
            Err(KeyError::Signature)
        ));
        ed::verify_b64(&pk, b"hello", &sig).unwrap();
    }

    #[test]
    fn seed_is_deterministic() {
        let seed = Seed::generate();
        let again = Seed::from_b64(&seed.to_b64()).unwrap();
        assert_eq!(seed.public_keys(), again.public_keys());
        let sig = ed::sign_b64(&seed.identity(), b"hello");
        ed::verify_b64(&seed.public_keys().0, b"hello", &sig).unwrap();
        assert!(ed::verify_b64(&seed.public_keys().0, b"hellO", &sig).is_err());
    }

    #[test]
    fn the_tag_of_a_file_is_of_one_seed_and_one_use() {
        let seed = Seed::generate();
        let tag = seed.file_tag("one use", b"numbers").unwrap();
        assert_eq!(seed.file_tag("one use", b"numbers").unwrap(), tag);
        for other in [
            seed.file_tag("another use", b"numbers"),
            seed.file_tag("one use", b"numberS"),
            Seed::generate().file_tag("one use", b"numbers"),
        ] {
            assert_ne!(other.unwrap(), tag);
        }
    }

    /// X-DELTA-OFFSITE4-1: the restore sweep's SQL keeps only a `sig` of the length a signer writes;
    /// the length it names is the one `sign_b64` really produces, for any message.
    #[test]
    fn a_signature_has_the_length_the_sql_filters_take() {
        let seed = Seed::generate();
        for msg in [&b""[..], b"hello", &[7u8; 4096]] {
            assert_eq!(
                ed::sign_b64(&seed.identity(), msg).len(),
                ed::SIG_B64_LEN,
                "a signature over {} bytes",
                msg.len()
            );
        }
    }
}
