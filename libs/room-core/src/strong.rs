//! The version 2 keys and records of AzMeet (CRYPTO.md section 12): what a device derives from its
//! one seed for suite 3 of `azlin-crypto` (P-384 with ML-KEM-1024 to receive, Ed25519 with
//! ML-DSA-87 to sign), the texts a signature covers, the sealed copy of a room key, and the
//! 256-bit safety code.
//!
//! The seed is the seed of version 1. The Ed25519 key is the key version 1 derived from it, so the
//! device id and every old record of the device stay valid. The other keys come from the seed
//! through `azul_crypto::kdf::kdf` under labels of their own (`azmeet/v2/...`).
//!
//! A signature of version 2 is a composite string, `<Ed25519 in hex>.<signature set in base64>`.
//! The part before the dot is a bare Ed25519 signature of the text. The meeting service checks
//! only that part, as access control: Cloudflare WebCrypto has no ML-DSA. The set after the dot is
//! what the other devices check. A device never accepts the bare part from a member that has
//! signature keys of suite 3.
//!
//! No call here names a primitive: the roles of `azul_crypto` do the work.

use azul_crypto::compat::Ed25519Pair;
use azul_crypto::hash::{hash_role, HashRole};
use azul_crypto::kdf::{kdf, Context};
use azul_crypto::kem::{kem_keygen_from_seed, kem_public_len, KemPublic, KemSecret};
use azul_crypto::limits::Limits;
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::OsRng;
use azul_crypto::seal::{open, seal_to};
use azul_crypto::sig::{self, sig_public_len, SigSet, SigningKeys, Verdict, VerifyKeys};
use azul_crypto::SuiteId;
use azul_pim::data_uri::{decode_base64, encode_base64};
use zeroize::Zeroizing;

use crate::crypto::{hex, is_device, unhex32, CryptoError, ID_ALPHABET, KEY_LEN};

/// The suite of every key and signature of version 2: strong-1024.
pub const SUITE: SuiteId = SUITE_STRONG_1024;

/// The label of the ML-DSA-87 seed, derived from the identity seed.
static SIG_SEED_CONTEXT: Context = Context("azmeet/v2/identity/ml-dsa-87-seed");
/// The label of the seed of the KEM key pair, derived from the identity seed.
static KEM_SEED_CONTEXT: Context = Context("azmeet/v2/identity/kem-seed");
/// What the digest of a safety code starts with.
const SAFETY_LABEL: &[u8] = b"azmeet/v2/safety\n";

/// The bits of a safety code of version 2. The first 32 bytes of the SHA-384 `Id` digest.
pub const SAFETY_BITS: usize = 256;
/// The characters of a safety code of version 2: five bits each, so 52 hold 256 bits.
pub const SAFETY_CHARS: usize = 52;
/// The characters in one group of a shown safety code.
pub const SAFETY_GROUP: usize = 4;

/// The bytes of a sealed copy of a room key: the key and an invite secret of the new length in
/// an envelope of suite 3 (1,817 today). The number is read from `azlin-crypto`.
#[must_use]
pub fn sealed_copy_len() -> usize {
    azul_crypto::seal::sealed_len(SUITE, KEY_LEN + crate::invite::SECRET_LEN).unwrap_or(2048)
}

/// The bytes of a KEM public bundle of suite 3 (P-384 point 97 + ML-KEM-1024 key 1,568 = 1,665).
/// The number is read from `azlin-crypto`, never written down here.
#[must_use]
pub fn kem_bundle_len() -> usize {
    kem_public_len(SUITE).unwrap_or(0)
}

/// The bytes of the signature key bundle of suite 3 (Ed25519 32 + ML-DSA-87 2,592 = 2,624).
#[must_use]
pub fn sig_bundle_len() -> usize {
    sig_public_len(SUITE).unwrap_or(0)
}

/// The characters of the base64 form of `bytes` bytes.
#[must_use]
pub const fn base64_chars(bytes: usize) -> usize {
    bytes.div_ceil(3) * 4
}

/// What a device keeps of version 2: the signing keys, the KEM secret and the public forms the
/// roster carries (base64).
pub struct StrongKeys {
    sign: SigningKeys,
    kem: KemSecret,
    kem_b64: String,
    sig_pk_b64: String,
    safety: [u8; 32],
}

impl StrongKeys {
    /// The keys of `seed`; `ed25519_seed` is the seed of the Ed25519 key of version 1.
    pub(crate) fn derive(seed: &[u8; KEY_LEN], ed25519_seed: &[u8; KEY_LEN]) -> Result<StrongKeys, CryptoError> {
        let mut pq = Zeroizing::new([0u8; KEY_LEN]);
        kdf(&SIG_SEED_CONTEXT, &[&seed[..]], &mut pq[..]).map_err(map)?;
        let mut seeds = Zeroizing::new(Vec::with_capacity(2 * KEY_LEN));
        seeds.extend_from_slice(ed25519_seed);
        seeds.extend_from_slice(&pq[..]);
        let sign = SigningKeys::from_bytes(SUITE, &seeds).map_err(map)?;
        let mut kem_seed = Zeroizing::new([0u8; KEY_LEN]);
        kdf(&KEM_SEED_CONTEXT, &[&seed[..]], &mut kem_seed[..]).map_err(map)?;
        let (kem_public, kem) = kem_keygen_from_seed(SUITE, &kem_seed).map_err(map)?;
        let verify = sign.verify_keys();
        let kem_b64 = encode_base64(&kem_public.bytes);
        let sig_pk_b64 = encode_base64(&verify.to_bytes());
        let safety = safety_digest(&verify.to_bytes(), &kem_public.bytes);
        Ok(StrongKeys { sign, kem, kem_b64, sig_pk_b64, safety })
    }

    /// The KEM public bundle in base64: what the roster calls `kem`.
    #[must_use]
    pub fn kem(&self) -> &str {
        &self.kem_b64
    }

    /// The signature key bundle in base64: what the roster calls `sig_pk`.
    #[must_use]
    pub fn sig_pk(&self) -> &str {
        &self.sig_pk_b64
    }

    /// The safety code of this device, 256 bits.
    #[must_use]
    pub fn safety_code(&self) -> String {
        format_safety(&self.safety)
    }

    /// The composite signature of `text`: the bare Ed25519 signature of the service, a dot, and
    /// the signature set of suite 3 whose domain is the first line of `text`.
    pub(crate) fn sign(&self, ed25519: &Ed25519Pair, text: &str) -> Result<String, CryptoError> {
        let set = sig::sign(&Policy::strongest(), &self.sign, domain_of(text), text.as_bytes(), &mut OsRng).map_err(map)?;
        Ok(format!("{}.{}", hex(&ed25519.sign(text.as_bytes())), encode_base64(&set.to_bytes())))
    }

    /// Opens an envelope of suite 3 made for this device under `context`.
    pub(crate) fn open(&self, context: &str, envelope_b64: &str) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        let envelope = decode_base64(envelope_b64).ok_or(CryptoError::Malformed("base64"))?;
        open(&Policy::strongest(), &self.kem, context.as_bytes(), &envelope).map_err(map)
    }
}

/// The domain of a signature set: the first line of the text, its label (`azmeet/v2/member`).
fn domain_of(text: &str) -> &str {
    text.split('\n').next().unwrap_or("")
}

/// An error of `azlin-crypto` as this crate's error. Nothing in it holds a secret.
fn map(error: azul_crypto::CryptoError) -> CryptoError {
    match error {
        azul_crypto::CryptoError::Rng => CryptoError::Random,
        azul_crypto::CryptoError::AuthFailed | azul_crypto::CryptoError::WrongKey => CryptoError::Open,
        azul_crypto::CryptoError::TooLarge { .. } => CryptoError::Malformed("something within the limits"),
        azul_crypto::CryptoError::BadKey(_) => CryptoError::Malformed("a key of suite 3"),
        _ => CryptoError::Malformed("something of suite 3"),
    }
}

// ==== The safety code ====

/// What the digest of the safety words of a direct call starts with.
const DIRECT_CALL_LABEL: &[u8] = b"azmeet/v2/direct-call\n";

/// The SHA-384 `Id` digest (48 bytes) of the two endpoint ids of a direct call: the label, then
/// the ids in lower case, the lower one first, a new line after each. The same for both sides,
/// whoever called. The safety words of version 2 are the first bytes of it (CRYPTO-43d).
#[must_use]
pub fn direct_call_digest(a: &str, b: &str) -> Vec<u8> {
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    let mut input = Vec::with_capacity(DIRECT_CALL_LABEL.len() + low.len() + high.len() + 2);
    input.extend_from_slice(DIRECT_CALL_LABEL);
    input.extend_from_slice(low.as_bytes());
    input.push(b'\n');
    input.extend_from_slice(high.as_bytes());
    input.push(b'\n');
    hash_role(HashRole::Id, &input).bytes.to_vec()
}

/// The digest of a safety code: the first 32 bytes of the SHA-384 `Id` hash of the label, the
/// signature key bundle and the KEM bundle. Both bundles are in, so changing either changes it.
fn safety_digest(sig_bundle: &[u8], kem_bundle: &[u8]) -> [u8; 32] {
    let mut input = Vec::with_capacity(SAFETY_LABEL.len() + sig_bundle.len() + kem_bundle.len());
    input.extend_from_slice(SAFETY_LABEL);
    input.extend_from_slice(sig_bundle);
    input.extend_from_slice(kem_bundle);
    let digest = hash_role(HashRole::Id, &input).bytes;
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest[..32]);
    out
}

/// `bytes` (256 bits) as 52 characters of the id alphabet, in groups of four with a space between,
/// "0f3x 9kqe ...": 13 groups, 64 characters in all. The last character carries the last bit of
/// the digest and four zero bits.
#[must_use]
pub fn format_safety(bytes: &[u8; 32]) -> String {
    let mut chars = Vec::with_capacity(SAFETY_CHARS);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for byte in bytes {
        acc = (acc << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            chars.push(ID_ALPHABET[((acc >> bits) & 31) as usize]);
        }
    }
    if bits > 0 {
        chars.push(ID_ALPHABET[((acc << (5 - bits)) & 31) as usize]);
    }
    chars
        .chunks(SAFETY_GROUP)
        .map(|group| group.iter().map(|b| char::from(*b)).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The 256 bits of the safety code of the device `device` with the keys `kem` and `sig_pk`;
/// `None` when a key is no key of suite 3 or the device is not the Ed25519 key of the bundle.
#[must_use]
pub fn safety_bits(device: &str, kem: &str, sig_pk: &str) -> Option<[u8; 32]> {
    let verify = verify_keys_of(device, sig_pk)?;
    let kem_bytes = parse_kem(kem)?;
    Some(safety_digest(&verify.to_bytes(), &kem_bytes))
}

/// The safety code of a member of version 2, as [`format_safety`] shows it.
#[must_use]
pub fn safety_code(device: &str, kem: &str, sig_pk: &str) -> Option<String> {
    safety_bits(device, kem, sig_pk).map(|bits| format_safety(&bits))
}

// ==== Keys in a record ====

/// The bytes of a KEM bundle in base64; `None` when it is not one of suite 3 in length.
fn parse_kem(kem: &str) -> Option<Vec<u8>> {
    if kem.len() != base64_chars(kem_bundle_len()) {
        return None;
    }
    decode_base64(kem).filter(|bytes| bytes.len() == kem_bundle_len())
}

/// Whether `kem` is a KEM bundle of suite 3 in base64 (the length, not the points).
#[must_use]
pub fn is_kem(kem: &str) -> bool {
    parse_kem(kem).is_some()
}

/// The signature keys of `device`: the bundle `sig_pk` (base64) when its Ed25519 part is the
/// device id. `None` for a bundle of another length or of another device.
#[must_use]
pub fn verify_keys_of(device: &str, sig_pk: &str) -> Option<VerifyKeys> {
    if !is_device(device) || sig_pk.len() != base64_chars(sig_bundle_len()) {
        return None;
    }
    let bytes = decode_base64(sig_pk)?;
    let keys = VerifyKeys::from_bytes(SUITE, &bytes).ok()?;
    let ed25519 = keys.parts.first()?;
    (ed25519.public.as_slice() == unhex32(device)?.as_slice()).then_some(keys)
}

/// Whether `sig_pk` is the signature key bundle of `device`.
#[must_use]
pub fn is_sig_pk(device: &str, sig_pk: &str) -> bool {
    verify_keys_of(device, sig_pk).is_some()
}

/// The two parts of a composite signature: the bare Ed25519 signature in hex and the set in base64.
#[must_use]
pub fn split_sig(sig: &str) -> Option<(&str, &str)> {
    let (bare, set) = sig.split_once('.')?;
    (!bare.is_empty() && !set.is_empty()).then_some((bare, set))
}

/// Whether `sig` is the composite signature of the device with the keys `device` and `sig_pk`
/// over `text`: the set of suite 3 verifies, both components. The bare part is not looked at; the
/// service checks it.
#[must_use]
pub fn verify_set(device: &str, sig_pk: &str, sig: &str, text: &str) -> bool {
    let Some((_, set_b64)) = split_sig(sig) else {
        return false;
    };
    let Some(keys) = verify_keys_of(device, sig_pk) else {
        return false;
    };
    let Some(bytes) = decode_base64(set_b64) else {
        return false;
    };
    let Ok(set) = SigSet::from_bytes(&bytes, &Limits::default()) else {
        return false;
    };
    set.suite == SUITE
        && matches!(
            sig::verify(&Policy::strongest(), &keys, domain_of(text), text.as_bytes(), &set),
            Verdict::Verified(v) if v.post_quantum
        )
}

// ==== Sealed copies ====

/// `data` sealed to the KEM bundle `kem` (base64) under `context`: an envelope of suite 3, in
/// base64.
pub(crate) fn seal_for(kem: &str, context: &str, data: &[u8]) -> Result<String, CryptoError> {
    let bytes = parse_kem(kem).ok_or(CryptoError::Malformed("a KEM key of suite 3"))?;
    let to = KemPublic { suite: SUITE, bytes };
    let envelope = seal_to(&Policy::strongest(), &to, context.as_bytes(), data, &mut OsRng).map_err(map)?;
    Ok(encode_base64(&envelope))
}

/// Whether `bytes` start an envelope of `azlin-crypto` (its AZX magic): a copy of version 2.
#[must_use]
pub fn is_envelope(bytes: &[u8]) -> bool {
    azul_crypto::seal::peek(bytes).is_ok()
}

// ==== The texts a signature covers (CRYPTO.md section 12) ====

/// A member record's text. A missing field is an empty line.
#[must_use]
pub fn member_input(room: &str, device: &str, kem: &str, sig_pk: &str, sealed_name: Option<&str>, name: Option<&str>, ts: u64) -> String {
    format!(
        "azmeet/v2/member\n{room}\n{device}\n{kem}\n{sig_pk}\n{}\n{}\n{ts}",
        sealed_name.unwrap_or(""),
        name.unwrap_or("")
    )
}

/// What the link's invite key signs for a device that holds the link.
#[must_use]
pub fn proof_input(room: &str, device: &str, kem: &str, sig_pk: &str) -> String {
    format!("azmeet/v2/proof\n{room}\n{device}\n{kem}\n{sig_pk}")
}

/// What a member signs to let a knocking device in.
#[must_use]
pub fn admit_input(room: &str, device: &str, kem: &str, sig_pk: &str) -> String {
    format!("azmeet/v2/admit\n{room}\n{device}\n{kem}\n{sig_pk}")
}

/// A room key's record: its id, its epoch and the devices it was sealed to, sorted.
#[must_use]
pub fn key_input(room: &str, key_id: &str, epoch: u64, members: &[String]) -> String {
    let mut sorted: Vec<&str> = members.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    format!("azmeet/v2/key\n{room}\n{key_id}\n{epoch}\n{}", sorted.join(","))
}

/// A message's signed text of version 2: its id, its key and the SHA-256 of its base64 body in
/// hex. Every device reads it. A device writes it only to a service that does not list version 3
/// in its answers (`message_texts`).
#[must_use]
pub fn message_input(room: &str, id: &str, key_id: &str, body: &str) -> String {
    format!("azmeet/v2/msg\n{room}\n{id}\n{key_id}\n{}", hex(&azul_crypto::compat::sha256(body.as_bytes())))
}

/// A message's signed text of version 3 (CRYPTO-D1-7): the same, with the SHA-384 `Id` digest of
/// the base64 body in hex. The service recomputes the digest and checks the Ed25519 part over
/// this text when its answers list version 3.
#[must_use]
pub fn message_input_v3(room: &str, id: &str, key_id: &str, body: &str) -> String {
    format!("azmeet/v3/msg\n{room}\n{id}\n{key_id}\n{}", hex(&hash_role(HashRole::Id, body.as_bytes()).bytes))
}

/// An iroh announcement's signed text: the endpoint and its ticket.
#[must_use]
pub fn peer_input(room: &str, node_id: &str, ticket: &str) -> String {
    format!("azmeet/v2/peer\n{room}\n{node_id}\n{ticket}")
}

/// The context of the sealed copy of a room key for `recipient`.
#[must_use]
pub fn seal_context(room: &str, key_id: &str, epoch: u64, sender: &str, recipient: &str) -> String {
    format!("azmeet/v2/seal\n{room}\n{key_id}\n{epoch}\n{sender}\n{recipient}")
}

#[cfg(test)]
#[path = "strong_test.rs"]
mod strong_test;
#[cfg(test)]
#[path = "strong_direct_test.rs"]
mod strong_direct_test;
#[cfg(test)]
#[path = "strong_message_test.rs"]
mod strong_message_test;
