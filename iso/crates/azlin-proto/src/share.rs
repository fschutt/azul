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
    let _ = key;
    [0; 16]
}

/// `.azlin/shares/<id hex>.azs`.
pub fn manifest_key(id: &[u8; 16]) -> String {
    format!("{SHARES_PREFIX}{}.azs", hex::encode(id))
}

/// `data/<first 2>/<32 hex>`: an object's bucket key; none for an id that is not 32 hex digits.
pub fn object_key(object_hex: &str) -> Option<String> {
    let _ = object_hex;
    None
}

/// What a share link names: its key and its manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareLink {
    pub key: [u8; 32],
    /// The bucket of the manifest's presigned URL, when the link carries one.
    pub manifest_bucket: Option<String>,
    /// The manifest's key in the bucket.
    pub manifest_key: String,
}

/// The share link `link` (either form above).
pub fn parse_link(link: &str) -> Result<ShareLink, ShareError> {
    let _ = link;
    Err(ShareError::BadLink("not built yet".into()))
}

/// One object a share opens: its bucket key and its size there (never its name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedObject {
    pub key: String,
    pub stored_size: u64,
}

/// The objects of the AZS1 manifest `sealed`, opened with the share key `key`.
pub fn open_manifest(key: &[u8; 32], sealed: &[u8]) -> Result<Vec<SharedObject>, ShareError> {
    let _ = (key, sealed);
    Err(ShareError::NotAManifest)
}

#[cfg(test)]
#[path = "tests/share_tests.rs"]
mod tests;
