//! The sealed metadata of the off-site copy (M28). The objects' bytes go to the provider as the
//! ciphertext the server holds; their sidecars (bucket, key, headers, the writer), the cursor
//! (the last key copied) and the metadata snapshots (every bucket and key) would go as they are.
//! With node.toml's `[offsite] key` (the secrets repo's `<env>/offsite.key`) each of those files
//! is sealed before it leaves, bound to its place in the copy, and opened again by the audit and
//! by a restore, which run on a server with the same key.
//!
//! ```text
//! file   = "azlin-sealed-v1\n" || key_id[8] || nonce[16] || STREAM(HKDF-SHA256(ikm = key,
//!          salt = nonce, info = "azlin-offsite-v1 " || path), 64 KiB chunks)
//! key_id = BLAKE3 keyed with the key over "azlin offsite key id v1", its first 8 bytes
//! ```
//! (STREAM: age's payload stream, `azlin_proto::age`.) `path` is the file's path below its group
//! directory (`objects/.../<version>-<hash>.json`, `cursor.json`, `meta/snap-<index>.db`), so a
//! sealed file put in another file's place does not open. The key id tells a file sealed under
//! another key (the operator's configuration to fix: [`SealError::OtherKey`]) from one that is
//! damaged or torn ([`SealError::Damaged`]: a torn cursor starts the copy again, R43). A file
//! without the mark is one written before the key and is read as it is.

use std::io::{Read, Write};

use azlin_proto::age::{payload_key, stream_len, stream_open, stream_seal, NONCE};

/// The first bytes of a sealed file.
pub const MAGIC: &[u8; 16] = b"azlin-sealed-v1\n";
/// The key id's length after the mark.
pub const KEY_ID: usize = 8;
/// The mark, the key id and the nonce.
const HEAD: usize = 16 + KEY_ID + NONCE;

/// Why a file of the copy did not open.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    /// It is sealed and node.toml's `[offsite]` has no key.
    #[error("{0}")]
    NoKey(String),
    /// It is sealed under another key than node.toml's.
    #[error("{0}")]
    OtherKey(String),
    /// It is sealed under this key and does not open: cut short, damaged, or put in another
    /// file's place.
    #[error("{0}")]
    Damaged(String),
}

/// The id of `key` a sealed file carries: the first 8 bytes of BLAKE3 keyed with it.
pub fn key_id(key: &[u8; 32]) -> [u8; KEY_ID] {
    let h = blake3::keyed_hash(key, b"azlin offsite key id v1");
    let mut id = [0u8; KEY_ID];
    id.copy_from_slice(h.as_bytes().get(..KEY_ID).unwrap_or(&[0u8; KEY_ID]));
    id
}

/// The 32 bytes of `[offsite] key` (standard base64); none without one.
pub fn key_of(cfg: &azlin_proto::node_toml::OffsiteToml) -> Result<Option<[u8; 32]>, String> {
    let Some(k) = cfg
        .key
        .as_ref()
        .map(|k| k.expose().trim())
        .filter(|k| !k.is_empty())
    else {
        return Ok(None);
    };
    azlin_proto::b64_decode(k)
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .map(Some)
        .ok_or_else(|| "[offsite] key: not the standard base64 of 32 bytes".to_string())
}

fn info(path: &str) -> Vec<u8> {
    format!("azlin-offsite-v1 {path}").into_bytes()
}

/// Whether `data` is a sealed file.
pub fn is_sealed(data: &[u8]) -> bool {
    data.starts_with(MAGIC)
}

/// The size of `plain_len` bytes sealed.
pub fn sealed_len(plain_len: u64) -> u64 {
    HEAD as u64 + stream_len(plain_len)
}

/// Seals what `r` gives, for `path` in the copy, into `w`.
pub fn seal_to(
    key: &[u8; 32],
    path: &str,
    r: &mut impl Read,
    w: &mut impl Write,
) -> Result<u64, String> {
    let mut nonce = [0u8; NONCE];
    azlin_proto::random_bytes(&mut nonce);
    w.write_all(MAGIC).map_err(|e| e.to_string())?;
    w.write_all(&key_id(key)).map_err(|e| e.to_string())?;
    w.write_all(&nonce).map_err(|e| e.to_string())?;
    let k = payload_key(key, &nonce, &info(path));
    let n = stream_seal(&k, r, w).map_err(|e| e.to_string())?;
    Ok(HEAD as u64 + n)
}

/// `plain` sealed for `path`.
pub fn seal(key: &[u8; 32], path: &str, plain: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(sealed_len(plain.len() as u64) as usize);
    // writing into memory does not fail; a failure leaves a file that does not open
    let mut r: &[u8] = plain;
    let _ = seal_to(key, path, &mut r, &mut out);
    out
}

/// Opens a sealed file of `path` from `r` (its mark read already by the caller or not: both
/// work) into `w`.
pub fn open_to(
    key: &[u8; 32],
    path: &str,
    r: &mut impl Read,
    w: &mut impl Write,
) -> Result<u64, SealError> {
    let cut = || SealError::Damaged(format!("{path}: sealed, but cut short"));
    let mut head = [0u8; HEAD];
    r.read_exact(&mut head).map_err(|_| cut())?;
    let (mark, rest) = head.split_at(MAGIC.len());
    if mark != MAGIC {
        return Err(SealError::Damaged(format!("{path}: not a sealed file")));
    }
    let (id, nonce) = rest.split_at(KEY_ID);
    if id != key_id(key) {
        return Err(SealError::OtherKey(format!(
            "{path}: sealed under another key than node.toml's [offsite] key"
        )));
    }
    let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| cut())?;
    let k = payload_key(key, &nonce, &info(path));
    stream_open(&k, r, w).map_err(|_| {
        SealError::Damaged(format!(
            "{path}: sealed under this key and does not open: cut short, damaged, or put in another file's place"
        ))
    })
}

/// What a file of the copy at `path` holds: opened when sealed (which needs the key), as it is
/// when written before the key.
pub fn open(key: Option<&[u8; 32]>, path: &str, data: &[u8]) -> Result<Vec<u8>, SealError> {
    if !is_sealed(data) {
        return Ok(data.to_vec());
    }
    let key = key.ok_or_else(|| {
        SealError::NoKey(format!(
            "{path}: sealed, and node.toml's [offsite] has no key to open it"
        ))
    })?;
    let mut out = Vec::with_capacity(data.len());
    let mut r: &[u8] = data;
    open_to(key, path, &mut r, &mut out)?;
    Ok(out)
}

/// Seals the file `src` for `path` into the file `dst` (blocking: a snapshot can be large).
pub fn seal_file(
    key: &[u8; 32],
    path: &str,
    src: &std::path::Path,
    dst: &std::path::Path,
) -> Result<u64, String> {
    let mut r = std::io::BufReader::new(
        std::fs::File::open(src).map_err(|e| format!("{}: {e}", src.display()))?,
    );
    let f = std::fs::File::create(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    let mut w = std::io::BufWriter::new(f);
    let n = seal_to(key, path, &mut r, &mut w)?;
    let f = w.into_inner().map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    Ok(n)
}

/// Opens the file `src` of `path` into the file `dst` when it is sealed; false (and nothing
/// written) when it is a plain file.
pub fn open_file(
    key: Option<&[u8; 32]>,
    path: &str,
    src: &std::path::Path,
    dst: &std::path::Path,
) -> Result<bool, String> {
    let mut r = std::io::BufReader::new(
        std::fs::File::open(src).map_err(|e| format!("{}: {e}", src.display()))?,
    );
    let mut mark = [0u8; 16];
    let n = r.read(&mut mark).map_err(|e| e.to_string())?;
    if mark.get(..n) != Some(MAGIC.as_slice()) {
        return Ok(false);
    }
    let key = key.ok_or_else(|| {
        format!("{path}: sealed, and node.toml's [offsite] has no key to open it")
    })?;
    let mut r = std::io::BufReader::new(
        std::fs::File::open(src).map_err(|e| format!("{}: {e}", src.display()))?,
    );
    let f = std::fs::File::create(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    let mut w = std::io::BufWriter::new(f);
    open_to(key, path, &mut r, &mut w).map_err(|e| e.to_string())?;
    let f = w.into_inner().map_err(|e| e.to_string())?;
    // on the disk before the caller renames it into the download's place
    f.sync_all().map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [9u8; 32];

    #[test]
    fn a_sealed_file_opens_at_its_place_with_its_key_only() {
        let plain = br#"{"bucket":"d-x","key":"photos/secret name.jpg"}"#;
        let path =
            "objects/0000000000000001/0000000000000000/00000000000000000001-0011223344556677.json";
        let sealed = seal(&KEY, path, plain);
        assert!(is_sealed(&sealed));
        assert_eq!(sealed.len() as u64, sealed_len(plain.len() as u64));
        let text = String::from_utf8_lossy(&sealed);
        assert!(
            !text.contains("secret name"),
            "the key does not leave in the clear"
        );
        assert!(!text.contains("d-x"));
        assert_eq!(open(Some(&KEY), path, &sealed).unwrap(), plain);
        assert!(
            matches!(
                open(Some(&[1u8; 32]), path, &sealed),
                Err(SealError::OtherKey(_))
            ),
            "another key: the operator's configuration"
        );
        assert!(
            matches!(
                open(Some(&KEY), "cursor.json", &sealed),
                Err(SealError::Damaged(_))
            ),
            "another place"
        );
        assert!(matches!(
            open(None, path, &sealed),
            Err(SealError::NoKey(_))
        ));
        for n in [sealed.len() - 1, sealed.len() / 2, 20] {
            let mut cut = sealed.clone();
            cut.truncate(n);
            assert!(
                matches!(open(Some(&KEY), path, &cut), Err(SealError::Damaged(_))),
                "cut short at {n}"
            );
        }
        // a file from before the key reads as it is, with a key or without
        assert_eq!(open(Some(&KEY), path, plain).unwrap(), plain);
        assert_eq!(open(None, path, plain).unwrap(), plain);
    }

    #[test]
    fn a_large_file_seals_and_opens_through_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (src, sealed, back) = (
            dir.path().join("snap.db"),
            dir.path().join("snap.sealed"),
            dir.path().join("snap.back"),
        );
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 241) as u8).collect();
        std::fs::write(&src, &data).unwrap();
        let path = "meta/snap-00000000000000000042.db";
        let n = seal_file(&KEY, path, &src, &sealed).unwrap();
        assert_eq!(n, std::fs::metadata(&sealed).unwrap().len());
        assert_eq!(n, sealed_len(data.len() as u64));
        assert!(open_file(Some(&KEY), path, &sealed, &back).unwrap());
        assert_eq!(std::fs::read(&back).unwrap(), data);
        // a plain snapshot (from before the key) is left as it is
        assert!(!open_file(Some(&KEY), path, &src, &back).unwrap());
    }

    #[test]
    fn the_key_is_the_base64_of_32_bytes() {
        let mut cfg = azlin_proto::node_toml::OffsiteToml::default();
        assert_eq!(key_of(&cfg), Ok(None));
        cfg.key = Some(azlin_proto::b64(&KEY).into());
        assert_eq!(key_of(&cfg), Ok(Some(KEY)));
        cfg.key = Some(azlin_proto::b64(&[1u8; 16]).into());
        assert!(key_of(&cfg).is_err());
        cfg.key = Some("not base64!".into());
        assert!(key_of(&cfg).is_err());
    }
}
