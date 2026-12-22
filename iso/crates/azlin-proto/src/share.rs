//! Reading a share of an encrypted drive (azul-storage's `crypto::share`, the AZS1 manifest) far
//! enough to find the objects behind a reported share link: what `azctl drives delete-objects
//! --share` needs (CONTRACT ban v1). The operator never sees a name: only the objects' bucket
//! keys and sizes leave here.
//!
//! ```text
//!   link      <viewer>#m=<presigned GET of the manifest, percent-encoded>&k=<64 hex share key>
//!             https://<share host>/s/<share id, 32 hex>#k=<64 hex share key>
//!   share id  BLAKE3 derive_key(SHARE_KEY_ID_CONTEXT, share key)[..16]
//!   manifest  .azlin/shares/<share id hex>.azs:
//!             "AZS1" || 1 || nonce (24) || XChaCha20-Poly1305(JSON) with its tag
//!             key = BLAKE3 derive_key(SHARE_MANIFEST_CONTEXT, share key)
//!             aad = "AZS1" || 1 || share id
//!   JSON      {"v":1, ..., "entries":[{"object":"<32 hex>","stored_size":n, ...}]}
//!   object    data/<first 2 hex>/<32 hex>
//! ```

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use serde::Deserialize;

/// The folder of the share manifests in a bucket.
pub const SHARES_PREFIX: &str = ".azlin/shares/";
/// The folder of an encrypted drive's data objects.
pub const DATA_PREFIX: &str = "data/";
/// BLAKE3 `derive_key` context of a share key's public id.
pub const SHARE_KEY_ID_CONTEXT: &str = "Azlin 2026-10-08 share key: key id";
/// BLAKE3 `derive_key` context of the key that seals a share's manifest.
pub const SHARE_MANIFEST_CONTEXT: &str = "Azlin 2026-10-10 share key: manifest sealing";
/// The manifest's first bytes.
pub const MAGIC: &[u8; 4] = b"AZS1";
pub const VERSION: u8 = 1;
/// The XChaCha20 nonce's length.
pub const NONCE_LEN: usize = 24;
/// The largest manifest read.
pub const MAX_MANIFEST_LEN: usize = 16 << 20;

/// Why a share link or manifest does not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareError {
    /// The link carries no share key (`k=` after the `#`).
    NoKey,
    /// Not a share link of a form known here.
    BadLink(String),
    /// Not an AZS1 manifest.
    NotAManifest,
    /// A manifest of another version.
    Unsupported(u8),
    /// Another share's key, or changed bytes.
    WrongKey,
    /// The contents do not read.
    Damaged(String),
}

impl std::fmt::Display for ShareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShareError::NoKey => f.write_str(
                "the link carries no share key (#k=...): only the full link finds its files",
            ),
            ShareError::BadLink(why) => write!(f, "not a share link: {why}"),
            ShareError::NotAManifest => f.write_str("not a share manifest"),
            ShareError::Unsupported(v) => write!(f, "a share manifest of version {v}"),
            ShareError::WrongKey => f.write_str("the share key does not open this manifest"),
            ShareError::Damaged(why) => write!(f, "a damaged share manifest: {why}"),
        }
    }
}

/// A share key's public id (the manifest's name).
pub fn share_id(key: &[u8; 32]) -> [u8; 16] {
    let full = blake3::derive_key(SHARE_KEY_ID_CONTEXT, key);
    let mut id = [0u8; 16];
    id.copy_from_slice(&full[..16]);
    id
}

/// `.azlin/shares/<id hex>.azs`.
pub fn manifest_key(id: &[u8; 16]) -> String {
    format!("{SHARES_PREFIX}{}.azs", hex::encode(id))
}

/// `data/<first 2>/<32 hex>`: an object's bucket key; none for an id that is not 32 hex digits.
pub fn object_key(object_hex: &str) -> Option<String> {
    let hex = object_hex.trim().to_ascii_lowercase();
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("{DATA_PREFIX}{}/{hex}", &hex[..2]))
}

/// `%XX` decoded (a `+` stays one: the links' encoder writes `%2B`).
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The path of `url` (after its host), without its query.
fn path_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.find('/').map_or("", |i| &rest[i..]);
    path.split('?').next().unwrap_or("").to_string()
}

/// A path-style S3 URL's bucket and key.
fn path_style(url: &str) -> Option<(String, String)> {
    let path = path_of(url);
    let (bucket, key) = path.strip_prefix('/')?.split_once('/')?;
    if bucket.is_empty() || key.is_empty() {
        return None;
    }
    Some((percent_decode(bucket)?, percent_decode(key)?))
}

fn bad(why: &str) -> ShareError {
    ShareError::BadLink(why.to_string())
}

/// A share key of 64 hex digits.
fn key_of(text: &str) -> Result<[u8; 32], ShareError> {
    let why = "the share key is not 64 hex digits";
    let raw = hex::decode(text.trim()).map_err(|_| bad(why))?;
    raw.try_into().map_err(|_| bad(why))
}

/// What a share link names: its key and its manifest. The key opens every file of the share: a
/// [`Secret`](crate::secret::Secret), never in a `Debug` (ARCH27 RF10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareLink {
    pub key: crate::secret::Secret<[u8; 32]>,
    /// The bucket of the manifest's presigned URL, when the link carries one.
    pub manifest_bucket: Option<String>,
    /// The manifest's key in the bucket.
    pub manifest_key: String,
}

/// The share link `link` (either form above).
pub fn parse_link(link: &str) -> Result<ShareLink, ShareError> {
    let link = link.trim();
    let (base, fragment) = link.split_once('#').unwrap_or((link, ""));
    let (mut manifest_url, mut key_text) = (None, None);
    for part in fragment.split('&') {
        match part.split_once('=') {
            Some(("m", v)) => {
                let why = "the manifest's URL does not decode";
                manifest_url = Some(percent_decode(v).ok_or_else(|| bad(why))?);
            }
            Some(("k", v)) => key_text = Some(v),
            _ => {}
        }
    }
    let key = key_of(key_text.ok_or(ShareError::NoKey)?)?;
    let id = share_id(&key);
    let manifest = manifest_key(&id);
    let mut manifest_bucket = None;
    match manifest_url {
        Some(url) => {
            let why = "the manifest's URL names no bucket and key";
            let (bucket, at) = path_style(&url).ok_or_else(|| bad(why))?;
            if at != manifest {
                return Err(bad("the manifest's URL is another share's"));
            }
            manifest_bucket = Some(bucket);
        }
        // the share server's form names the share in its path: it must be the key's
        None => {
            let path = path_of(base);
            if let Some(named) = path.strip_prefix("/s/") {
                if !named
                    .trim_end_matches('/')
                    .eq_ignore_ascii_case(&hex::encode(id))
                {
                    return Err(bad("the link's share id is not its key's"));
                }
            }
        }
    }
    Ok(ShareLink {
        key: key.into(),
        manifest_bucket,
        manifest_key: manifest,
    })
}

/// One object a share opens: its bucket key and its size there (never its name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedObject {
    pub key: String,
    pub stored_size: crate::units::ByteSize,
}

/// The objects of the AZS1 manifest `sealed`, opened with the share key `key`.
pub fn open_manifest(key: &[u8; 32], sealed: &[u8]) -> Result<Vec<SharedObject>, ShareError> {
    let header = MAGIC.len() + 1 + NONCE_LEN;
    if sealed.len() < header + 16 || &sealed[..4] != MAGIC {
        return Err(ShareError::NotAManifest);
    }
    if sealed[4] != VERSION {
        return Err(ShareError::Unsupported(sealed[4]));
    }
    if sealed.len() > MAX_MANIFEST_LEN {
        return Err(ShareError::Damaged("larger than any share".into()));
    }
    let mut aad = MAGIC.to_vec();
    aad.push(VERSION);
    aad.extend_from_slice(&share_id(key));
    let sealing = blake3::derive_key(SHARE_MANIFEST_CONTEXT, key);
    let payload = Payload {
        msg: &sealed[header..],
        aad: &aad,
    };
    let plain = XChaCha20Poly1305::new(Key::from_slice(&sealing))
        .decrypt(XNonce::from_slice(&sealed[5..header]), payload)
        .map_err(|_| ShareError::WrongKey)?;
    // only the objects and their sizes are read: the names stay unread
    let json: ManifestJson =
        serde_json::from_slice(&plain).map_err(|_| ShareError::Damaged("its contents".into()))?;
    if json.v != 1 {
        return Err(ShareError::Unsupported(json.v.min(255) as u8));
    }
    json.entries
        .into_iter()
        .map(|e| {
            let key = object_key(&e.object)
                .ok_or_else(|| ShareError::Damaged("an entry's object".into()))?;
            Ok(SharedObject {
                key,
                stored_size: crate::units::ByteSize::new(e.stored_size),
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct EntryJson {
    object: String,
    #[serde(default)]
    stored_size: u64,
}

#[derive(Deserialize)]
struct ManifestJson {
    v: u32,
    #[serde(default)]
    entries: Vec<EntryJson>,
}

#[cfg(test)]
#[path = "tests/share_tests.rs"]
mod tests;
