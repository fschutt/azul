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
//! damaged or torn ([`SealError::Damaged`]: a torn cursor starts the copy again, R43). With a key,
//! a file without the mark is refused ([`SealError::Plain`]: the provider could have put it in
//! place of a sealed one), unless node.toml's `[offsite] read_plain` says the copy was started
//! before the key ([`PlainFiles::Read`]); without a key it is read as it is.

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
    /// It is not sealed, and with a key every file of the copy is ([`PlainFiles::Refuse`]).
    #[error("{0}")]
    Plain(String),
}

/// Why a sealed file did not open into a file of its own ([`open_file`]): the file is at fault
/// ([`SealError`]), or this server could not read or write the files.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SealFileError {
    /// Not sealed under this key, damaged, or refused as plain.
    #[error("{0}")]
    Seal(SealError),
    /// This server's own files: a full disk, a failing one.
    #[error("{0}")]
    Io(String),
}

/// What a server with a key does with a file of the copy that is not sealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlainFiles {
    /// Reads it as it is: a copy started before the key (`[offsite] read_plain`).
    Read,
    /// Refuses it: every file of the copy is sealed, so a plain one is the provider's.
    Refuse,
}

impl PlainFiles {
    /// The rule `[offsite] read_plain` sets.
    pub fn of(cfg: &azlin_proto::node_toml::OffsiteToml) -> PlainFiles {
        if cfg.read_plain {
            PlainFiles::Read
        } else {
            PlainFiles::Refuse
        }
    }
}

/// Whether a plain file of `path` is read: always without a key (nothing is sealed), with one
/// only when `plain` says so.
fn plain_ok(key: Option<&[u8; 32]>, path: &str, plain: PlainFiles) -> Result<(), SealError> {
    match (key, plain) {
        (Some(_), PlainFiles::Refuse) => Err(SealError::Plain(format!(
            "{path}: not sealed, and every file of this copy is (node.toml's [offsite] has a key): \
             refused as put there by the provider; a copy started before the key is read with \
             [offsite] read_plain = true"
        ))),
        _ => Ok(()),
    }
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

/// What a file of the copy at `path` holds: opened when sealed (which needs the key); a plain
/// file as it is where `plain` allows it ([`PlainFiles`]).
pub fn open(
    key: Option<&[u8; 32]>,
    path: &str,
    data: &[u8],
    plain: PlainFiles,
) -> Result<Vec<u8>, SealError> {
    if !is_sealed(data) {
        plain_ok(key, path, plain)?;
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
/// written) when it is a plain file `plain` allows ([`PlainFiles`]). The error says whose fault
/// it is: the file's (a key it was not sealed under, damage, a plain file refused) or this
/// server's own files (REVIEW28 B4-2: a restore passes over a damaged snapshot and stops at a
/// configuration or a disk).
pub fn open_file(
    key: Option<&[u8; 32]>,
    path: &str,
    src: &std::path::Path,
    dst: &std::path::Path,
    plain: PlainFiles,
) -> Result<bool, SealFileError> {
    let io = |e: std::io::Error, file: &std::path::Path| {
        SealFileError::Io(format!("{}: {e}", file.display()))
    };
    let mut r = std::io::BufReader::new(std::fs::File::open(src).map_err(|e| io(e, src))?);
    let mut mark = [0u8; 16];
    let n = r.read(&mut mark).map_err(|e| io(e, src))?;
    if mark.get(..n) != Some(MAGIC.as_slice()) {
        plain_ok(key, path, plain).map_err(SealFileError::Seal)?;
        return Ok(false);
    }
    let key = key.ok_or_else(|| {
        SealFileError::Seal(SealError::NoKey(format!(
            "{path}: sealed, and node.toml's [offsite] has no key to open it"
        )))
    })?;
    let mut r = std::io::BufReader::new(std::fs::File::open(src).map_err(|e| io(e, src))?);
    let f = std::fs::File::create(dst).map_err(|e| io(e, dst))?;
    let mut w = std::io::BufWriter::new(f);
    open_to(key, path, &mut r, &mut w).map_err(SealFileError::Seal)?;
    let f = w.into_inner().map_err(|e| io(e.into_error(), dst))?;
    // on the disk before the caller renames it into the download's place
    f.sync_all().map_err(|e| io(e, dst))?;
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
        let r = PlainFiles::Refuse;
        assert_eq!(open(Some(&KEY), path, &sealed, r).unwrap(), plain);
        assert!(
            matches!(
                open(Some(&[1u8; 32]), path, &sealed, r),
                Err(SealError::OtherKey(_))
            ),
            "another key: the operator's configuration"
        );
        assert!(
            matches!(
                open(Some(&KEY), "cursor.json", &sealed, r),
                Err(SealError::Damaged(_))
            ),
            "another place"
        );
        assert!(matches!(
            open(None, path, &sealed, r),
            Err(SealError::NoKey(_))
        ));
        for n in [sealed.len() - 1, sealed.len() / 2, 20] {
            let mut cut = sealed.clone();
            cut.truncate(n);
            assert!(
                matches!(open(Some(&KEY), path, &cut, r), Err(SealError::Damaged(_))),
                "cut short at {n}"
            );
        }
        // a file from before the key reads as it is where read_plain says so, and without a key
        assert_eq!(
            open(Some(&KEY), path, plain, PlainFiles::Read).unwrap(),
            plain
        );
        assert_eq!(open(None, path, plain, r).unwrap(), plain);
    }

    /// TESTREVIEW27 (K12): with a key every file of the copy is sealed, yet a plain file was
    /// still believed, so the provider could put a plain cursor (one that skips versions) or a
    /// plain sidecar (one that names another bucket or key) in place of the sealed one, while a
    /// swapped sealed file counts as damage. With a key a plain file is refused now, unless
    /// node.toml says the copy was started before the key.
    #[test]
    fn with_a_key_a_plain_cursor_or_sidecar_is_refused_once_the_copy_is_sealed() {
        let cursor = br#"{"version":99999999,"bucket":"","key":""}"#;
        let sidecar_at =
            "objects/0000000000000001/0000000000000000/00000000000000000001-0011223344556677.json";
        for (path, plain) in [
            ("cursor.json", &cursor[..]),
            (sidecar_at, br#"{"bucket":"other"}"#),
        ] {
            assert!(
                matches!(
                    open(Some(&KEY), path, plain, PlainFiles::Refuse),
                    Err(SealError::Plain(_))
                ),
                "{path}: a plain file is believed with a key"
            );
            assert_eq!(
                open(Some(&KEY), path, plain, PlainFiles::Read).unwrap(),
                plain
            );
            assert_eq!(open(None, path, plain, PlainFiles::Refuse).unwrap(), plain);
        }
        // a plain snapshot in place of a sealed one
        let dir = tempfile::tempdir().unwrap();
        let (src, back) = (dir.path().join("snap.db"), dir.path().join("snap.back"));
        std::fs::write(&src, b"SQLite format 3\0").unwrap();
        let path = "meta/snap-00000000000000000042.db";
        assert!(open_file(Some(&KEY), path, &src, &back, PlainFiles::Refuse).is_err());
        assert!(!open_file(Some(&KEY), path, &src, &back, PlainFiles::Read).unwrap());
        // the rule node.toml sets
        let mut cfg = azlin_proto::node_toml::OffsiteToml::default();
        assert_eq!(PlainFiles::of(&cfg), PlainFiles::Refuse);
        cfg.read_plain = true;
        assert_eq!(PlainFiles::of(&cfg), PlainFiles::Read);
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
        assert!(open_file(Some(&KEY), path, &sealed, &back, PlainFiles::Refuse).unwrap());
        assert_eq!(std::fs::read(&back).unwrap(), data);
        // a plain snapshot (from before the key) is left as it is where read_plain says so
        assert!(!open_file(Some(&KEY), path, &src, &back, PlainFiles::Read).unwrap());
    }

    /// REVIEW28 B4-2: a restore passes over a snapshot that is damaged and stops at one it could
    /// not open for a reason that is not the file's: the error says whose fault it is.
    #[test]
    fn opening_a_file_says_whether_the_file_or_this_server_is_at_fault() {
        let dir = tempfile::tempdir().unwrap();
        let (src, back) = (dir.path().join("s.db"), dir.path().join("back.db"));
        let path = "meta/snap-00000000000000000042.db";
        std::fs::write(&src, b"plain bytes").unwrap();
        let sealed = dir.path().join("sealed.db");
        seal_file(&KEY, path, &src, &sealed).unwrap();
        let refuse = PlainFiles::Refuse;
        // the configuration: another key, or none
        assert!(matches!(
            open_file(Some(&[1u8; 32]), path, &sealed, &back, refuse),
            Err(SealFileError::Seal(SealError::OtherKey(_)))
        ));
        assert!(matches!(
            open_file(None, path, &sealed, &back, refuse),
            Err(SealFileError::Seal(SealError::NoKey(_)))
        ));
        // the file: cut short, or plain where every file is sealed
        let cut = dir.path().join("cut.db");
        std::fs::write(&cut, &std::fs::read(&sealed).unwrap()[..20]).unwrap();
        assert!(matches!(
            open_file(Some(&KEY), path, &cut, &back, refuse),
            Err(SealFileError::Seal(SealError::Damaged(_)))
        ));
        assert!(matches!(
            open_file(Some(&KEY), path, &src, &back, refuse),
            Err(SealFileError::Seal(SealError::Plain(_)))
        ));
        // this server's: the file is not there, or the file to write cannot be made
        assert!(matches!(
            open_file(Some(&KEY), path, &dir.path().join("none"), &back, refuse),
            Err(SealFileError::Io(_))
        ));
        assert!(matches!(
            open_file(
                Some(&KEY),
                path,
                &sealed,
                &dir.path().join("no-dir/back.db"),
                refuse
            ),
            Err(SealFileError::Io(_))
        ));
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
