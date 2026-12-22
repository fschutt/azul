//! A share's MANIFEST (AZS1): what a link to files of an encrypted drive opens. The manifest
//! lists the shared files - their names relative to the share, their objects, sizes, hashes and
//! file keys wrapped by the SHARE KEY ([`ShareKey`], never the drive key) - and is itself sealed
//! with a key derived from the share key. Whoever holds the share key (the link's fragment)
//! reads these files and nothing else; the bucket holds the manifest as ciphertext.
//!
//! A manifest is written with the AZX header first. The ones written before it (magic `AZS1`)
//! stay readable and are never written again.
//!
//! ```text
//!   bytes  0  24  AZX header: kind File, format version 1, suite 3, key id = the share's id
//!         24  24  nonce (random)
//!         48   *  XChaCha20-Poly1305(the manifest's JSON), then its 16-byte tag
//!   key = BLAKE3 derive_key(SHARE_MANIFEST_CONTEXT, share key)
//!   aad = the 24 header bytes || "AZS1 manifest v1" || the share's id (16 bytes)
//!
//!   the legacy form (read only):
//!   bytes  0   4  magic "AZS1"
//!          4   1  version 1
//!          5  24  nonce (random)
//!         29   *  XChaCha20-Poly1305(the manifest's JSON), then its 16-byte tag
//!   aad = "AZS1" || version || the share's id
//!
//!   JSON {"v":1,"created":<secs>,"expires":<secs>|null,"title":<text>|null,
//!         "entries":[{"name":"<relative path>","object":"<32 hex>","stored_size":<n>,
//!                     "size":<n>,"blake3":"<64 hex>","wrapped_key":"<176 hex>",
//!                     "url":"<a presigned GET of the object>"|absent}]}
//! ```
//!
//! The share's id is the share key's public id ([`ShareKey::id`], the `key_id` of every wrapped
//! key in the manifest); the manifest lives at `.azlin/shares/<id hex>.azs`
//! ([`manifest_key`]). The share key travels in a link's fragment as 64 hex digits
//! ([`share_key_text`]): browsers never send the fragment to a server.

use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg},
    header::{Header as AzxHeader, Kind as AzxKind, HEADER_BYTES as AZX_LEN},
    registry::SUITE_STRONG_1024,
    KeyId as AzxKeyId,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    from_hex, hex_array, random_bytes, to_hex, CryptoError, KeyId, ObjectId, ShareKey, WrappedKey,
    KEY_LEN, NONCE_LEN, TAG_LEN,
};

/// The folder of the share manifests in the bucket.
pub const SHARES_PREFIX: &str = ".azlin/shares/";
pub const MAGIC: &[u8; 4] = b"AZS1";
pub const VERSION: u8 = 1;
/// Bytes before the sealed JSON of a legacy manifest.
pub const HEADER_LEN: usize = 4 + 1 + NONCE_LEN;
/// Bytes before the sealed JSON of a manifest with the AZX header.
pub const AXZ_HEADER_LEN: usize = AZX_LEN + NONCE_LEN;
/// The format version in the AZX header.
pub const AXZ_VERSION: u8 = 1;
/// Between the header bytes and the share's id in the associated data of a manifest with the
/// AZX header.
const AXZ_AAD_LABEL: &[u8] = b"AZS1 manifest v1";
/// BLAKE3 `derive_key` context of the key that seals a share's manifest.
pub const SHARE_MANIFEST_CONTEXT: &str = "Azlin 2026-10-10 share key: manifest sealing";
/// The largest manifest opened (a share of some ten thousand files).
pub const MAX_MANIFEST_LEN: usize = 16 << 20;

fn damaged(why: impl Into<String>) -> CryptoError {
    CryptoError::Damaged(why.into())
}

/// One shared file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareEntry {
    /// Its name in the share: a path relative to the share (`report.pdf`,
    /// `Photos/2026/a.jpg`).
    pub name: String,
    pub object: ObjectId,
    /// The object's bytes in the bucket.
    pub stored_size: u64,
    /// The plaintext's bytes.
    pub size: u64,
    /// BLAKE3 of the plaintext.
    pub blake3: [u8; 32],
    /// The file key, wrapped by the share key.
    pub wrapped_key: WrappedKey,
    /// Where the object downloads without credentials (a presigned GET), when the share was
    /// made with presigned links; `None` when a server hands the links out.
    pub url: Option<String>,
}

/// What a share opens (see the module documentation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareManifest {
    /// When it was made, in seconds since 1970.
    pub created: u64,
    /// When its links stop working (presigned links: at most seven days after `created`).
    pub expires: Option<u64>,
    /// What the share is called on its page (the sharer's words; inside the ciphertext).
    pub title: Option<String>,
    pub entries: Vec<ShareEntry>,
}

#[derive(Serialize, Deserialize)]
struct EntryJson {
    name: String,
    object: String,
    stored_size: u64,
    size: u64,
    blake3: String,
    wrapped_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct ManifestJson {
    v: u32,
    created: u64,
    expires: Option<u64>,
    title: Option<String>,
    entries: Vec<EntryJson>,
}

/// `.azlin/shares/<id hex>.azs`.
#[must_use]
pub fn manifest_key(share: &KeyId) -> String {
    format!("{SHARES_PREFIX}{}.azs", share.to_hex())
}

/// The share id of a manifest's bucket key; `None` for any other key.
#[must_use]
pub fn share_of_manifest_key(key: &str) -> Option<KeyId> {
    KeyId::from_hex(key.strip_prefix(SHARES_PREFIX)?.strip_suffix(".azs")?)
}

/// The share key as a link's fragment carries it: 64 hex digits. A secret.
#[must_use]
pub fn share_key_text(key: &ShareKey) -> Zeroizing<String> {
    Zeroizing::new(to_hex(key.as_bytes()))
}

/// The share key of [`share_key_text`]'s text.
#[must_use]
pub fn share_key_from_text(text: &str) -> Option<ShareKey> {
    hex_array::<KEY_LEN>(text.trim())
        .map(Zeroizing::new)
        .map(|bytes| ShareKey::from_bytes(*bytes))
}

/// `.azlin/shares/<id hex>.azh`: the note beside a share that says which objects of the drive it opens,
/// sealed with the drive's key ([`crate::meta::leaving`]).
#[must_use]
pub fn note_key(share: &KeyId) -> String {
    format!("{SHARES_PREFIX}{}.azh", share.to_hex())
}

/// The share id of a note's bucket key; `None` for any other key.
#[must_use]
pub fn share_of_note_key(key: &str) -> Option<KeyId> {
    KeyId::from_hex(key.strip_prefix(SHARES_PREFIX)?.strip_suffix(".azh")?)
}

fn manifest_aad(share: &KeyId) -> Vec<u8> {
    let mut aad = MAGIC.to_vec();
    aad.push(VERSION);
    aad.extend_from_slice(&share.0);
    aad
}

/// The AZX header of a manifest of the share `share`.
fn axz_header(share: &KeyId) -> [u8; AZX_LEN] {
    AzxHeader::new(AzxKind::File, AXZ_VERSION, SUITE_STRONG_1024, AzxKeyId(share.0)).to_bytes()
}

/// The associated data of a manifest with the AZX header: the header, so no byte of it can
/// change unseen, a label, and the share's id.
fn axz_aad(header: &[u8], share: &KeyId) -> Vec<u8> {
    let mut aad = Vec::with_capacity(header.len() + AXZ_AAD_LABEL.len() + share.0.len());
    aad.extend_from_slice(header);
    aad.extend_from_slice(AXZ_AAD_LABEL);
    aad.extend_from_slice(&share.0);
    aad
}

impl ShareManifest {
    /// The bytes of the manifest, sealed for `key`'s share: the AZX header, the nonce, the
    /// sealed JSON.
    pub fn seal(&self, key: &ShareKey) -> Result<Vec<u8>, CryptoError> {
        let plain = self.json_bytes();
        let mut nonce = [0u8; NONCE_LEN];
        random_bytes(&mut nonce)?;
        let sealing = key.derive(SHARE_MANIFEST_CONTEXT);
        let header = axz_header(&key.id());
        let sealed = aead_seal_with_nonce(
            AeadAlg::XChaCha20Poly1305,
            &sealing[..],
            &nonce,
            &axz_aad(&header, &key.id()),
            &plain,
        )
        .map_err(|_| damaged("the cipher refused to seal the manifest"))?;
        let mut out = Vec::with_capacity(AXZ_HEADER_LEN + sealed.len());
        out.extend_from_slice(&header);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// The JSON of the manifest, wiped when dropped.
    fn json_bytes(&self) -> Zeroizing<Vec<u8>> {
        let json = ManifestJson {
            v: 1,
            created: self.created,
            expires: self.expires,
            title: self.title.clone(),
            entries: self
                .entries
                .iter()
                .map(|e| EntryJson {
                    name: e.name.clone(),
                    object: e.object.to_hex(),
                    stored_size: e.stored_size,
                    size: e.size,
                    blake3: to_hex(&e.blake3),
                    wrapped_key: e.wrapped_key.to_hex(),
                    url: e.url.clone(),
                })
                .collect(),
        };
        Zeroizing::new(serde_json::to_vec(&json).unwrap_or_default())
    }

    /// The legacy bytes (magic `AZS1`): what the manifests written before the AZX header are.
    /// Only the tests write them, to show that they stay readable.
    #[cfg(test)]
    pub(crate) fn seal_legacy(&self, key: &ShareKey) -> Result<Vec<u8>, CryptoError> {
        let plain = self.json_bytes();
        let mut nonce = [0u8; NONCE_LEN];
        random_bytes(&mut nonce)?;
        let sealing = key.derive(SHARE_MANIFEST_CONTEXT);
        let sealed = aead_seal_with_nonce(
            AeadAlg::XChaCha20Poly1305,
            &sealing[..],
            &nonce,
            &manifest_aad(&key.id()),
            &plain,
        )
        .map_err(|_| damaged("the cipher refused to seal the manifest"))?;
        let mut out = Vec::with_capacity(HEADER_LEN + sealed.len());
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// The manifest of `bytes` (with the AZX header, or the legacy AZS1 form), opened with the
    /// share key. `WrongKey` for another share's key, `Damaged` for changed bytes,
    /// `Unsupported` for another version or suite.
    pub fn open(bytes: &[u8], key: &ShareKey) -> Result<ShareManifest, CryptoError> {
        if bytes.len() > MAX_MANIFEST_LEN {
            return Err(damaged("a share manifest larger than any share"));
        }
        let sealing = key.derive(SHARE_MANIFEST_CONTEXT);
        let plain = if bytes.starts_with(&azul_crypto::header::MAGIC) {
            ShareManifest::open_axz(bytes, &key.id(), &sealing)?
        } else {
            ShareManifest::open_legacy(bytes, &key.id(), &sealing)?
        };
        let json: ManifestJson =
            serde_json::from_slice(&plain).map_err(|_| damaged("a share manifest's contents"))?;
        if json.v != 1 {
            return Err(CryptoError::Unsupported(format!(
                "share manifest contents version {}",
                json.v
            )));
        }
        let field = |what: &str| damaged(format!("a share entry's {what}"));
        let entries = json
            .entries
            .into_iter()
            .map(|e| {
                Ok(ShareEntry {
                    object: ObjectId::from_hex(&e.object).ok_or_else(|| field("object"))?,
                    blake3: hex_array(&e.blake3).ok_or_else(|| field("hash"))?,
                    wrapped_key: from_hex(&e.wrapped_key)
                        .as_deref()
                        .and_then(WrappedKey::from_bytes)
                        .ok_or_else(|| field("wrapped key"))?,
                    name: e.name,
                    stored_size: e.stored_size,
                    size: e.size,
                    url: e.url,
                })
            })
            .collect::<Result<Vec<_>, CryptoError>>()?;
        Ok(ShareManifest {
            created: json.created,
            expires: json.expires,
            title: json.title,
            entries,
        })
    }

    /// The JSON of a manifest with the AZX header. The header is checked first (kind, suite,
    /// format version), then the share it names, then the seal.
    fn open_axz(
        bytes: &[u8],
        share: &KeyId,
        sealing: &[u8; KEY_LEN],
    ) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        if bytes.len() < AXZ_HEADER_LEN + TAG_LEN {
            return Err(damaged("not a share manifest"));
        }
        let (header, rest) = bytes.split_at(AZX_LEN);
        let parsed = AzxHeader::from_bytes(header)
            .map_err(|e| damaged(format!("the header of a share manifest: {e}")))?;
        parsed
            .accepted(AzxKind::File, AXZ_VERSION, &[SUITE_STRONG_1024])
            .map_err(|e| CryptoError::Unsupported(format!("share manifest: {e}")))?;
        if parsed.key_id.0 != share.0 {
            return Err(CryptoError::WrongKey);
        }
        let (nonce, sealed) = rest.split_at(NONCE_LEN);
        aead_open_with_nonce(
            AeadAlg::XChaCha20Poly1305,
            sealing,
            nonce,
            &axz_aad(header, share),
            sealed,
        )
        .map_err(|_| CryptoError::WrongKey)
    }

    /// The JSON of a legacy manifest (magic `AZS1`).
    fn open_legacy(
        bytes: &[u8],
        share: &KeyId,
        sealing: &[u8; KEY_LEN],
    ) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        if bytes.len() < HEADER_LEN + TAG_LEN || &bytes[..4] != MAGIC {
            return Err(damaged("not a share manifest"));
        }
        if bytes[4] != VERSION {
            return Err(CryptoError::Unsupported(format!(
                "share manifest version {}",
                bytes[4]
            )));
        }
        aead_open_with_nonce(
            AeadAlg::XChaCha20Poly1305,
            sealing,
            &bytes[5..HEADER_LEN],
            &manifest_aad(share),
            &bytes[HEADER_LEN..],
        )
        .map_err(|_| CryptoError::WrongKey)
    }
}

#[cfg(test)]
#[path = "share_axz_test.rs"]
mod share_axz_test;
