//! What seals the metadata repository's objects: the drive key, behind the
//! [`Sealer`] trait.
//!
//! The drive key (`crate::crypto::DriveKey`, feature `encryption`) implements
//! [`Sealer`]: XChaCha20-Poly1305 under a BLAKE3 subkey, a random 24-byte
//! nonce per object, BLAKE3 keyed hashes for names (see the `drive_key`
//! module below). [`TestSealer`] is the tests' stand-in without the feature: a
//! real cipher and MAC built from HMAC-SHA256, so the tests see ciphertext that
//! hides every name, but a test double, never a drive's key.

use std::{
    fmt,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use azul_crypto::{ct::ct_eq, kdf::mac_sha256};

/// Sealing or opening failed: the wrong key, a changed byte, another
/// object's context, or a cipher error. The reason never contains key
/// material or plaintext.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealError {
    pub reason: String,
    /// The object is sealed under ANOTHER drive key than the one that tried to open it (the key's id
    /// in its header is not this key's): what a device that was not told of a key change meets, as
    /// against a changed byte or an object moved to another place. It was a sentence, and a wrong key
    /// read as "a file is damaged" (X-TESTEDGE-A-1).
    pub other_key: bool,
}

impl SealError {
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        SealError {
            reason: reason.into(),
            other_key: false,
        }
    }

    /// The error of an object sealed under another drive key ([`SealError::other_key`]).
    #[must_use]
    pub fn of_another_key(reason: impl Into<String>) -> Self {
        SealError {
            reason: reason.into(),
            other_key: true,
        }
    }
}

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for SealError {}

/// Encrypts and authenticates the metadata repository's objects with the
/// drive key. What the repository needs from the drive's key hierarchy:
///
/// - [`Sealer::seal`] / [`Sealer::open`]: an AEAD. `context` is authenticated, not
///   encrypted, and not stored: the opener passes the same bytes. The repository
///   passes the object's key in the bucket (plus a label and, for pack chunks, the
///   chunk's position), so an object moved to another key, or a chunk moved within a
///   pack, does not open. The drive key's implementation: XChaCha20-Poly1305 under a
///   BLAKE3 subkey of the drive key, a fresh random 24-byte nonce per call, stored in
///   front of the ciphertext, and the key's id, so an object sealed before a key
///   rotation still opens.
/// - [`Sealer::name_hash`]: names in the bucket (pack names) that say nothing about
///   the content: a keyed hash (BLAKE3 keyed with another subkey of the drive key).
///   The same data gives the same name, on every device holding the key.
pub trait Sealer: Send + Sync {
    /// `plaintext` encrypted and authenticated together with `context`.
    fn seal(&self, context: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SealError>;
    /// The plaintext of what [`Sealer::seal`] made with the same `context`; an
    /// error when anything differs.
    fn open(&self, context: &[u8], sealed: &[u8]) -> Result<Vec<u8>, SealError>;
    /// A 32-byte name for `data` that reveals nothing about it without the key.
    fn name_hash(&self, data: &[u8]) -> [u8; 32];
}

impl<S: Sealer + ?Sized> Sealer for Arc<S> {
    fn seal(&self, context: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SealError> {
        (**self).seal(context, plaintext)
    }
    fn open(&self, context: &[u8], sealed: &[u8]) -> Result<Vec<u8>, SealError> {
        (**self).open(context, sealed)
    }
    fn name_hash(&self, data: &[u8]) -> [u8; 32] {
        (**self).name_hash(data)
    }
}

impl<S: Sealer + ?Sized> Sealer for &S {
    fn seal(&self, context: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SealError> {
        (**self).seal(context, plaintext)
    }
    fn open(&self, context: &[u8], sealed: &[u8]) -> Result<Vec<u8>, SealError> {
        (**self).open(context, sealed)
    }
    fn name_hash(&self, data: &[u8]) -> [u8; 32] {
        (**self).name_hash(data)
    }
}

impl<S: Sealer + ?Sized> Sealer for Box<S> {
    fn seal(&self, context: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SealError> {
        (**self).seal(context, plaintext)
    }
    fn open(&self, context: &[u8], sealed: &[u8]) -> Result<Vec<u8>, SealError> {
        (**self).open(context, sealed)
    }
    fn name_hash(&self, data: &[u8]) -> [u8; 32] {
        (**self).name_hash(data)
    }
}

/// HMAC-SHA256 of the parts, one after the other (the mac role of `azlin-crypto`).
fn hmac_parts(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let data: Vec<u8> = parts.concat();
    // The MAC takes a key of any length: the role call cannot refuse a 32-byte key.
    mac_sha256(key, &data).unwrap_or([0u8; 32])
}

/// The test double of the drive key's [`Sealer`]: NOT a production cipher.
///
/// Construction (encrypt-then-MAC, every key separated by HMAC labels):
/// - subkeys: `enc = HMAC(key, "azlin-storage meta TestSealer v1: encryption")`,
///   `mac = HMAC(key, "... v1: authentication")`, `names = HMAC(key, "... v1: names")`;
/// - nonce: 16 bytes, `HMAC(names, "nonce" || salt || counter)` truncated, where the salt
///   is random per sealer and the counter counts its calls: never repeats under one
///   sealer, and two sealers with the same key differ by their salts;
/// - ciphertext: plaintext XOR the keystream `HMAC(enc, nonce || block index)` (32-byte
///   blocks, the index as u64 little-endian);
/// - tag: `HMAC(mac, len(context) as u64 LE || context || nonce || ciphertext)`, all 32
///   bytes, compared in constant time;
/// - the sealed object: `"TS1" || nonce || ciphertext || tag`.
pub struct TestSealer {
    enc: [u8; 32],
    mac: [u8; 32],
    names: [u8; 32],
    salt: u64,
    counter: AtomicU64,
}

const TEST_MAGIC: &[u8; 3] = b"TS1";
const TEST_NONCE: usize = 16;
const TEST_TAG: usize = 32;

impl TestSealer {
    /// A sealer under `key` (the drive key's stand-in).
    #[must_use]
    pub fn new(key: [u8; 32]) -> Self {
        TestSealer {
            enc: hmac_parts(&key, &[b"azul-storage meta TestSealer v1: encryption"]),
            mac: hmac_parts(&key, &[b"azul-storage meta TestSealer v1: authentication"]),
            names: hmac_parts(&key, &[b"azul-storage meta TestSealer v1: names"]),
            salt: crate::ids::random_seed(),
            counter: AtomicU64::new(0),
        }
    }

    fn keystream_xor(&self, nonce: &[u8], data: &mut [u8]) {
        for (index, block) in data.chunks_mut(32).enumerate() {
            let stream = hmac_parts(&self.enc, &[nonce, &(index as u64).to_le_bytes()]);
            for (byte, key) in block.iter_mut().zip(stream.iter()) {
                *byte ^= key;
            }
        }
    }

    fn tag_mac(&self, context: &[u8], nonce: &[u8], ciphertext: &[u8]) -> [u8; 32] {
        hmac_parts(
            &self.mac,
            &[&(context.len() as u64).to_le_bytes(), context, nonce, ciphertext],
        )
    }
}

impl Sealer for TestSealer {
    fn seal(&self, context: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SealError> {
        let count = self.counter.fetch_add(1, Ordering::Relaxed);
        let nonce_full = hmac_parts(
            &self.names,
            &[b"nonce", &self.salt.to_le_bytes(), &count.to_le_bytes()],
        );
        let nonce = &nonce_full[..TEST_NONCE];
        let mut out = Vec::with_capacity(TEST_MAGIC.len() + TEST_NONCE + plaintext.len() + TEST_TAG);
        out.extend_from_slice(TEST_MAGIC);
        out.extend_from_slice(nonce);
        let start = out.len();
        out.extend_from_slice(plaintext);
        self.keystream_xor(nonce, &mut out[start..]);
        let tag = self.tag_mac(context, nonce, &out[start..]);
        out.extend_from_slice(&tag);
        Ok(out)
    }

    fn open(&self, context: &[u8], sealed: &[u8]) -> Result<Vec<u8>, SealError> {
        let head = TEST_MAGIC.len() + TEST_NONCE;
        if sealed.len() < head + TEST_TAG || &sealed[..TEST_MAGIC.len()] != TEST_MAGIC {
            return Err(SealError::new("not a sealed object"));
        }
        let nonce = &sealed[TEST_MAGIC.len()..head];
        let ciphertext = &sealed[head..sealed.len() - TEST_TAG];
        let tag = &sealed[sealed.len() - TEST_TAG..];
        if !ct_eq(&self.tag_mac(context, nonce, ciphertext), tag) {
            return Err(SealError::new("the object does not open with this key and context"));
        }
        let mut plaintext = ciphertext.to_vec();
        self.keystream_xor(nonce, &mut plaintext);
        Ok(plaintext)
    }

    fn name_hash(&self, data: &[u8]) -> [u8; 32] {
        hmac_parts(&self.names, &[b"name", data])
    }
}

/// The drive key seals the metadata repository (feature `encryption`).
///
/// - **Keys:** `seal = BLAKE3 derive_key("Azlin 2026-10-10 drive key: metadata repository
///   sealing", drive key)` and `names = BLAKE3 derive_key("Azlin 2026-10-10 drive key: metadata
///   repository names", drive key)`; the drive key itself seals and hashes nothing.
/// - **Nonce:** 24 bytes from the OS random source for every [`Sealer::seal`] (192 bits:
///   random nonces never meet in practice), stored in the object.
/// - **Associated data:** `"AZM1 sealed metadata v2" || the 24 header bytes || context`: the
///   object's bucket key (the context) and the header, which holds the drive key's id, are bound
///   to the ciphertext.
/// - **Object:** the 24-byte AZX header (kind Pack, suite 3, the drive key's id), the nonce (24)
///   and the ciphertext with its tag (16). An object sealed under another drive key (one from
///   before a rotation) is refused by its key id before anything is decrypted. During a rotation's
///   window, [`KeyWindow`] opens the objects of the key before it as well.
/// - **The form before the header** (read, never written): `"AZM1" | key id (16) | nonce (24) |
///   ciphertext | tag (16)`, with the associated data `"AZM1 sealed metadata v1" || key id ||
///   context`. The new form is 4 bytes longer.
/// - **Names:** `BLAKE3 keyed_hash(names, data)`.
#[cfg(feature = "encryption")]
mod drive_key {
    use azul_crypto::{
        aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg},
        header::{Header as AzxHeader, Kind as AzxKind, HEADER_BYTES as AZX_LEN},
        kdf::blake3_keyed,
        registry::SUITE_STRONG_1024,
        KeyId as AzxKeyId,
    };

    use super::{SealError, Sealer};
    use crate::crypto::{random_bytes, DriveKey, KEY_ID_LEN, NONCE_LEN, TAG_LEN};

    const SEAL_CONTEXT: &str = "Azlin 2026-10-10 drive key: metadata repository sealing";
    const NAME_CONTEXT: &str = "Azlin 2026-10-10 drive key: metadata repository names";
    /// What an object of the old form starts with.
    const MAGIC: &[u8; 4] = b"AZM1";
    /// What an object of the new form starts with: `AZX` and the kind Pack.
    const AXZ_START: &[u8; 4] = b"AZX\x04";
    /// The format version in the AZX header.
    const AXZ_VERSION: u8 = 1;
    const AAD_LABEL: &[u8] = b"AZM1 sealed metadata v1";
    const AXZ_AAD_LABEL: &[u8] = b"AZM1 sealed metadata v2";
    /// Old form: magic, key id, nonce.
    const HEAD: usize = 4 + KEY_ID_LEN + NONCE_LEN;
    /// New form: the AZX header, the nonce.
    const AXZ_HEAD: usize = AZX_LEN + NONCE_LEN;
    /// Where the key id sits in the AZX header.
    const AXZ_KEY_ID_AT: usize = 7;

    fn aad(key_id: &[u8], context: &[u8]) -> Vec<u8> {
        let mut aad = Vec::with_capacity(AAD_LABEL.len() + key_id.len() + context.len());
        aad.extend_from_slice(AAD_LABEL);
        aad.extend_from_slice(key_id);
        aad.extend_from_slice(context);
        aad
    }

    /// The associated data of an object with the AZX header.
    fn axz_aad(header: &[u8], context: &[u8]) -> Vec<u8> {
        let mut aad = Vec::with_capacity(AXZ_AAD_LABEL.len() + header.len() + context.len());
        aad.extend_from_slice(AXZ_AAD_LABEL);
        aad.extend_from_slice(header);
        aad.extend_from_slice(context);
        aad
    }

    /// The id of the drive key that sealed `sealed`, of either form. `None` for bytes that are
    /// neither.
    fn sealed_key_id(sealed: &[u8]) -> Option<&[u8]> {
        if sealed.starts_with(AXZ_START) {
            sealed.get(AXZ_KEY_ID_AT..AXZ_KEY_ID_AT + KEY_ID_LEN)
        } else if sealed.starts_with(MAGIC) {
            sealed.get(4..4 + KEY_ID_LEN)
        } else {
            None
        }
    }

    /// `plaintext` sealed for `context` under `key` with the nonce given. The caller never gives
    /// one nonce twice under a key. [`Sealer::seal`] draws it at random. The tests that pin bytes
    /// give it.
    pub(crate) fn seal_with_nonce(
        key: &DriveKey,
        context: &[u8],
        plaintext: &[u8],
        nonce: &[u8; NONCE_LEN],
    ) -> Result<Vec<u8>, SealError> {
        let header = AzxHeader::new(AzxKind::Pack, AXZ_VERSION, SUITE_STRONG_1024, AzxKeyId(key.id().0)).to_bytes();
        let sealing = key.derive(SEAL_CONTEXT);
        let sealed = aead_seal_with_nonce(
            AeadAlg::XChaCha20Poly1305,
            &sealing[..],
            nonce,
            &axz_aad(&header, context),
            plaintext,
        )
        .map_err(|_| SealError::new("the cipher refused to seal"))?;
        let mut out = Vec::with_capacity(AXZ_HEAD + sealed.len());
        out.extend_from_slice(&header);
        out.extend_from_slice(nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// An object of the old form, for the tests of the reader. No program writes it.
    #[cfg(test)]
    pub(crate) fn seal_legacy(
        key: &DriveKey,
        context: &[u8],
        plaintext: &[u8],
        nonce: &[u8; NONCE_LEN],
    ) -> Result<Vec<u8>, SealError> {
        let id = key.id();
        let sealing = key.derive(SEAL_CONTEXT);
        let sealed = aead_seal_with_nonce(
            AeadAlg::XChaCha20Poly1305,
            &sealing[..],
            nonce,
            &aad(&id.0, context),
            plaintext,
        )
        .map_err(|_| SealError::new("the cipher refused to seal"))?;
        let mut out = Vec::with_capacity(HEAD + sealed.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&id.0);
        out.extend_from_slice(nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    impl Sealer for DriveKey {
        fn seal(&self, context: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SealError> {
            let mut nonce = [0u8; NONCE_LEN];
            random_bytes(&mut nonce)
                .map_err(|_| SealError::new("the system gave no random bytes"))?;
            seal_with_nonce(self, context, plaintext, &nonce)
        }

        fn open(&self, context: &[u8], sealed: &[u8]) -> Result<Vec<u8>, SealError> {
            let id = self.id();
            let key = self.derive(SEAL_CONTEXT);
            if sealed.starts_with(AXZ_START) {
                if sealed.len() < AXZ_HEAD + TAG_LEN {
                    return Err(SealError::new("not a sealed metadata object"));
                }
                let (header, rest) = sealed.split_at(AZX_LEN);
                let parsed = AzxHeader::from_bytes(header)
                    .map_err(|e| SealError::new(format!("the header of a sealed metadata object: {e}")))?;
                parsed
                    .accepted(AzxKind::Pack, AXZ_VERSION, &[SUITE_STRONG_1024])
                    .map_err(|e| SealError::new(format!("sealed metadata object: {e}")))?;
                if parsed.key_id.0 != id.0 {
                    return Err(SealError::of_another_key("sealed under another drive key"));
                }
                let (nonce, ciphertext) = rest.split_at(NONCE_LEN);
                return aead_open_with_nonce(
                    AeadAlg::XChaCha20Poly1305,
                    &key[..],
                    nonce,
                    &axz_aad(header, context),
                    ciphertext,
                )
                .map(|plain| plain.to_vec())
                .map_err(|_| SealError::new("the object does not authenticate in this place"));
            }
            if sealed.len() < HEAD + TAG_LEN || &sealed[..4] != MAGIC {
                return Err(SealError::new("not a sealed metadata object"));
            }
            if sealed[4..4 + KEY_ID_LEN] != id.0 {
                return Err(SealError::of_another_key("sealed under another drive key"));
            }
            aead_open_with_nonce(
                AeadAlg::XChaCha20Poly1305,
                &key[..],
                &sealed[4 + KEY_ID_LEN..HEAD],
                &aad(&id.0, context),
                &sealed[HEAD..],
            )
            .map(|plain| plain.to_vec())
            .map_err(|_| SealError::new("the object does not authenticate in this place"))
        }

        fn name_hash(&self, data: &[u8]) -> [u8; 32] {
            blake3_keyed(&self.derive(NAME_CONTEXT), data)
        }
    }

    /// The drive key across a rotation (`crate::rotation`). It seals with the key after the
    /// rotation (`current`), and names come from that key too. While the rotation's window
    /// is open (`previous` is set) it also opens what the key before the rotation sealed,
    /// chosen by the key id every object carries, so a device that missed the rotation still
    /// reads its copy of the index and catches up. An object is still bound to its place
    /// (the context). Outside the window it is `current` alone.
    #[derive(Clone)]
    pub struct KeyWindow {
        current: DriveKey,
        previous: Option<DriveKey>,
    }

    impl KeyWindow {
        /// The window of the rotation from `previous` to `current` (`None`: closed).
        #[must_use]
        pub fn new(current: DriveKey, previous: Option<DriveKey>) -> KeyWindow {
            KeyWindow { current, previous }
        }
    }

    impl Sealer for KeyWindow {
        fn seal(&self, context: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SealError> {
            self.current.seal(context, plaintext)
        }

        fn open(&self, context: &[u8], sealed: &[u8]) -> Result<Vec<u8>, SealError> {
            let sealed_by = sealed_key_id(sealed);
            match &self.previous {
                Some(previous) if sealed_by == Some(&previous.id().0[..]) => {
                    previous.open(context, sealed)
                }
                _ => self.current.open(context, sealed),
            }
        }

        fn name_hash(&self, data: &[u8]) -> [u8; 32] {
            self.current.name_hash(data)
        }
    }
}

#[cfg(feature = "encryption")]
pub use drive_key::KeyWindow;
#[cfg(all(feature = "encryption", test))]
pub(crate) use drive_key::{seal_legacy, seal_with_nonce};

#[cfg(all(feature = "encryption", test))]
#[path = "seal_axz_test.rs"]
mod seal_axz_test;
