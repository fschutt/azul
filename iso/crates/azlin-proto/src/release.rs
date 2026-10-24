//! Releases (D34, D40, D59): `SHA256SUMS`, its Ed25519 signature, and the release record in Turso.
//!
//! `SHA256SUMS` is the `sha256sum` format (`<hex>  <file>`), sorted by file name so it is reproducible.
//! `SHA256SUMS.sig` is `azlin-sig-v2 <key id> <version> <base64 signature>\n` over
//! `azlin-release-v2\n<version>\n` and the exact bytes of `SHA256SUMS` ([`sign_release`]): the
//! signature names the release it is for, so a release row cannot pass old bytes off as a new version
//! (F17). Nodes refuse a signed version below the highest they ran ([`is_downgrade`]), and a
//! version they cannot order, unless a release key signed a downgrade permission for that version
//! ([`sign_downgrade`]); init decides this itself before it stages a kernel ([`handover_allowed`]).
//! (`azlin-sig-v1`, over the sums alone, is no longer taken.)
//! The image carries the current and the next public key, so a rotation needs no flag day (§4.9).

use serde::{Deserialize, Serialize};

use crate::keys::{ed, KeyError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SumEntry {
    pub sha256: String,
    pub file: String,
}

pub fn format_sums(entries: &[SumEntry]) -> String {
    let mut v: Vec<&SumEntry> = entries.iter().collect();
    v.sort_by(|a, b| a.file.cmp(&b.file));
    v.iter()
        .map(|e| format!("{}  {}\n", e.sha256, e.file))
        .collect()
}

pub fn parse_sums(text: &str) -> Vec<SumEntry> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                return None;
            }
            let (hash, file) = l.split_once(' ')?;
            let file = file.trim_start_matches(' ').trim_start_matches('*');
            (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| SumEntry {
                sha256: hash.to_ascii_lowercase(),
                file: file.to_string(),
            })
        })
        .collect()
}

/// Files whose hashes differ, are missing on either side.
pub fn diff_sums(local: &[SumEntry], other: &[SumEntry]) -> Vec<String> {
    let mut out = Vec::new();
    for l in local {
        match other.iter().find(|o| o.file == l.file) {
            None => out.push(format!("{}: missing in CI", l.file)),
            Some(o) if o.sha256 != l.sha256 => out.push(format!(
                "{}: local {} != CI {}",
                l.file,
                &l.sha256[..12],
                &o.sha256[..12]
            )),
            _ => {}
        }
    }
    for o in other {
        if !local.iter().any(|l| l.file == o.file) {
            out.push(format!("{}: missing locally", o.file));
        }
    }
    out
}

/// The first 8 hex characters of SHA-256 of the public key: names the key in signatures.
pub fn key_id(pubkey_b64: &str) -> String {
    crate::hex(&crate::sha256(pubkey_b64.as_bytes()))[..8].to_string()
}

pub fn sign_sums(signing_key: &ed25519_dalek::SigningKey, sums: &[u8]) -> String {
    let pubkey = crate::b64(signing_key.verifying_key().as_bytes());
    format!(
        "azlin-sig-v1 {} {}\n",
        key_id(&pubkey),
        ed::sign_b64(signing_key, sums)
    )
}

/// Verifies a `SHA256SUMS.sig` against any of the trusted public keys (base64). Returns the key id used.
pub fn verify_sums(trusted_pubkeys: &[String], sums: &[u8], sig: &str) -> Result<String, KeyError> {
    let mut parts = sig.split_whitespace();
    if parts.next() != Some("azlin-sig-v1") {
        return Err(KeyError::Encoding);
    }
    let kid = parts.next().ok_or(KeyError::Encoding)?;
    let sig_b64 = parts.next().ok_or(KeyError::Encoding)?;
    let key = trusted_pubkeys
        .iter()
        .find(|k| key_id(k) == kid)
        .ok_or(KeyError::Signature)?;
    ed::verify_b64(key, sums, sig_b64)?;
    Ok(kid.to_string())
}

/// What a release signature covers: the version and the sums (`azlin-release-v2`).
pub fn release_message(version: &str, sums: &[u8]) -> Vec<u8> {
    let mut m = format!("azlin-release-v2\n{version}\n").into_bytes();
    m.extend_from_slice(sums);
    m
}

/// `SHA256SUMS.sig` for release `version`.
pub fn sign_release(signing_key: &ed25519_dalek::SigningKey, version: &str, sums: &[u8]) -> String {
    let pubkey = crate::b64(signing_key.verifying_key().as_bytes());
    let sig = ed::sign_b64(signing_key, &release_message(version, sums));
    format!("azlin-sig-v2 {} {version} {sig}\n", key_id(&pubkey))
}

/// Verifies a `SHA256SUMS.sig` for release `version` against any of the trusted public keys
/// (base64): a v2 signature naming that version. Returns the key id used.
pub fn verify_release(
    trusted_pubkeys: &[String],
    version: &str,
    sums: &[u8],
    sig: &str,
) -> Result<String, KeyError> {
    let mut parts = sig.split_whitespace();
    if parts.next() != Some("azlin-sig-v2") {
        return Err(KeyError::Encoding);
    }
    let kid = parts.next().ok_or(KeyError::Encoding)?;
    let named = parts.next().ok_or(KeyError::Encoding)?;
    let sig_b64 = parts.next().ok_or(KeyError::Encoding)?;
    if named != version {
        return Err(KeyError::Signature);
    }
    let key = trusted_pubkeys
        .iter()
        .find(|k| key_id(k) == kid)
        .ok_or(KeyError::Signature)?;
    ed::verify_b64(key, &release_message(version, sums), sig_b64)?;
    Ok(kid.to_string())
}

/// A release version as numbers: `v1`, `v1.2`, `v1.2.3`, `1.2.3`. Anything else (a test label like
/// `v-chaos-12`, a pre-release suffix) is not ordered and never counts as a downgrade.
pub fn version_key(v: &str) -> Option<(u64, u64, u64)> {
    let digits = v.strip_prefix('v').unwrap_or(v);
    let parts: Vec<&str> = digits.split('.').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut n = [0u64; 3];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        n[i] = p.parse().ok()?;
    }
    Some((n[0], n[1], n[2]))
}

/// Whether `want` is below `floor` (both ordered versions).
pub fn is_downgrade(want: &str, floor: &str) -> bool {
    match (version_key(want), version_key(floor)) {
        (Some(w), Some(f)) => w < f,
        _ => false,
    }
}

/// What a downgrade permission covers (`azlin-downgrade-v1`): one release version that may run
/// again on a node whose floor is above it.
pub fn downgrade_message(version: &str) -> Vec<u8> {
    format!("azlin-downgrade-v1\n{version}\n").into_bytes()
}

/// A downgrade permission for `version`, signed with a release key:
/// `azlin-downgrade-v1 <key id> <version> <base64 signature>\n`.
pub fn sign_downgrade(signing_key: &ed25519_dalek::SigningKey, version: &str) -> String {
    let pubkey = crate::b64(signing_key.verifying_key().as_bytes());
    let sig = ed::sign_b64(signing_key, &downgrade_message(version));
    format!("azlin-downgrade-v1 {} {version} {sig}\n", key_id(&pubkey))
}

/// Verifies a downgrade permission for `version` against the trusted release keys. Returns the
/// key id used.
pub fn verify_downgrade(
    trusted_pubkeys: &[String],
    version: &str,
    permission: &str,
) -> Result<String, KeyError> {
    let mut parts = permission.split_whitespace();
    if parts.next() != Some("azlin-downgrade-v1") {
        return Err(KeyError::Encoding);
    }
    let kid = parts.next().ok_or(KeyError::Encoding)?;
    let named = parts.next().ok_or(KeyError::Encoding)?;
    let sig_b64 = parts.next().ok_or(KeyError::Encoding)?;
    if named != version {
        return Err(KeyError::Signature);
    }
    let key = trusted_pubkeys
        .iter()
        .find(|k| key_id(k) == kid)
        .ok_or(KeyError::Signature)?;
    ed::verify_b64(key, &downgrade_message(version), sig_b64)?;
    Ok(kid.to_string())
}

/// The release floor `init` keeps in the ESP, as it read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandoverFloor {
    /// No floor recorded yet: the first boot of this ESP.
    Open,
    /// The highest release this node promoted.
    At(String),
    /// The floor file exists and does not read; the reason.
    Unreadable(String),
}

/// Whether `init` may stage `version` on a node that runs `running` under `floor`. init is the
/// half that acts, so it decides this itself rather than trusting s3d, which asks.
///
/// A version the ordering does not understand is refused: it could never count as a downgrade.
/// Otherwise the version must not be below the higher of `running` and the floor, unless
/// `permission` is a downgrade permission a trusted release key signed for exactly this version.
/// An unreadable floor refuses everything except such a permission, which is also how an
/// operator gets a node with a broken floor file moving again.
pub fn handover_allowed(
    version: &str,
    running: &str,
    floor: &HandoverFloor,
    permission: Option<&str>,
    trusted_pubkeys: &[String],
) -> Result<(), String> {
    if version_key(version).is_none() {
        return Err(format!(
            "{version:?} is not an ordered release version (v1, v1.2, v1.2.3): a version the \
             floor cannot order is never installed"
        ));
    }
    let permitted =
        permission.is_some_and(|p| verify_downgrade(trusted_pubkeys, version, p).is_ok());
    let floor_at = match floor {
        HandoverFloor::Unreadable(why) if !permitted => {
            return Err(format!(
                "the release floor does not read ({why}): nothing is installed without a \
                 downgrade permission signed with a release key"
            ))
        }
        HandoverFloor::Unreadable(_) | HandoverFloor::Open => None,
        HandoverFloor::At(f) => Some(f.as_str()),
    };
    let highest = [Some(running), floor_at]
        .into_iter()
        .flatten()
        .filter_map(|v| version_key(v).map(|k| (k, v)))
        .max_by_key(|(k, _)| *k)
        .map(|(_, v)| v);
    let Some(highest) = highest else {
        return Ok(());
    };
    if !is_downgrade(version, highest) || permitted {
        return Ok(());
    }
    Err(match permission {
        Some(_) => format!(
            "{version} is below {highest}, and the downgrade permission is not one a trusted \
             release key signed for {version}"
        ),
        None => format!(
            "{version} is below {highest}, the highest release this node ran: a downgrade needs \
             a permission signed with a release key (`azctl release allow-downgrade {version}`)"
        ),
    })
}

/// A release file stored in the control database is split into rows of this size
/// (`release_blobs`): Hrana is JSON, so a blob travels as base64, and one row per message keeps
/// each answer small.
pub const BLOB_CHUNK: usize = 1 << 20;
/// How many chunks one query reads: two rows are about 2.8 MB of JSON, well under the pinned
/// sqld's answer limit ([`SQLD_MAX_RESPONSE_BYTES`]).
pub const BLOB_ROWS_PER_READ: usize = 2;
/// The `target` a release's `SHA256SUMS` is stored under, beside its kernels.
pub const SUMS_TARGET: &str = "SHA256SUMS";
/// The pinned sqld's default `--max-response-size`: an answer above it is an error, so a page of
/// [`read_blob`] has to stay well below it.
pub const SQLD_MAX_RESPONSE_BYTES: usize = 10_000_000;

/// The target a release file is the kernel of (`cloud-x86.bzImage`, `qemu-arm64.Image`); none
/// for anything else (a disk image, the ISO, a binary).
pub fn kernel_target(file: &str) -> Option<&str> {
    file.strip_suffix(".bzImage")
        .or_else(|| file.strip_suffix(".Image"))
        .filter(|t| !t.is_empty())
}

/// Whether the handed-over `file` is the kernel of this machine's `target` (`azlin.target=`).
/// Whoever writes `releases` rows can hand a node any signed file of a release; only the kernel
/// built for this machine may be staged.
pub fn kernel_is_for(file: &str, target: Option<&str>) -> Result<(), String> {
    let Some(target) = target else {
        return Err("this machine's target (azlin.target=) is unknown: no kernel is staged".into());
    };
    match kernel_target(file) {
        Some(t) if t == target => Ok(()),
        Some(t) => Err(format!(
            "{file} is the {t} kernel, this machine is {target}"
        )),
        None => Err(format!("{file} is not a kernel")),
    }
}

/// The statements that store `bytes` as release `version`'s file for `target`: the old rows go
/// first, then one row per [`BLOB_CHUNK`], numbered from 0. Nothing here is trusted: a node
/// checks what it reads against the signed `SHA256SUMS`, so a wrong row only costs a fallback.
pub fn blob_stmts(version: &str, target: &str, bytes: &[u8]) -> Vec<crate::hrana::Stmt> {
    use crate::hrana::{Stmt, Value};
    let mut out = vec![Stmt::new(
        "delete from release_blobs where version = ? and target = ?",
        crate::args![version, target],
    )];
    for (seq, chunk) in bytes.chunks(BLOB_CHUNK).enumerate() {
        out.push(Stmt::new(
            "insert into release_blobs(version, target, seq, bytes) values(?, ?, ?, ?)",
            vec![
                Value::from(version),
                Value::from(target),
                Value::Integer(seq as i64),
                Value::Blob(chunk.to_vec()),
            ],
        ));
    }
    out
}

/// Release `version`'s file for `target` from the control database, at most `cap` bytes. The
/// rows are read in order, a few per query; a gap in their numbers or nothing stored is an
/// error, and the caller goes on to its other sources.
pub async fn read_blob<H: crate::hrana::HttpPost>(
    c: &crate::hrana::Client<H>,
    version: &str,
    target: &str,
    cap: usize,
) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::new();
    let mut next: i64 = 0;
    loop {
        let rows = c
            .query(
                &format!(
                    "select seq, bytes from release_blobs where version = ? and target = ? and \
                     seq >= ? order by seq limit {BLOB_ROWS_PER_READ}"
                ),
                crate::args![version, target, next],
            )
            .await
            .map_err(|e| format!("release_blobs: {e}"))?;
        for r in rows.iter() {
            let seq = r.i64("seq");
            if seq != next {
                return Err(format!(
                    "release_blobs {version}/{target}: row {next} is missing"
                ));
            }
            let bytes = r.blob("bytes");
            if out.len().saturating_add(bytes.len()) > cap {
                return Err(format!(
                    "release_blobs {version}/{target}: over {cap} bytes"
                ));
            }
            out.extend_from_slice(&bytes);
            next += 1;
        }
        if rows.len() < BLOB_ROWS_PER_READ {
            break;
        }
    }
    if next == 0 {
        return Err(format!(
            "release_blobs: nothing stored for {version}/{target}"
        ));
    }
    Ok(out)
}

/// The versions whose stored files can go: every ordered version below the lowest release a node
/// runs or is told to run, except the newest one below each of those, the version a rollback
/// goes back to. Anything older needs a release key's downgrade permission to run again.
pub fn blobs_to_retire(stored: &[String], running: &[String]) -> Vec<String> {
    let running: Vec<(u64, u64, u64)> = running.iter().filter_map(|r| version_key(r)).collect();
    let Some(lowest) = running.iter().min().copied() else {
        return Vec::new();
    };
    let ordered: Vec<(u64, u64, u64)> = stored.iter().filter_map(|v| version_key(v)).collect();
    // the rollback target of each running release: the newest stored version below it
    let rollback: Vec<(u64, u64, u64)> = running
        .iter()
        .filter_map(|r| ordered.iter().filter(|k| *k < r).max().copied())
        .collect();
    stored
        .iter()
        .filter(|v| version_key(v).is_some_and(|k| k < lowest && !rollback.contains(&k)))
        .cloned()
        .collect()
}

/// `manifest.json` next to the artifacts: what `ctl test release` and the nodes (M7) read.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    pub commit: String,
    pub built_at: i64,
    pub source_date_epoch: i64,
    pub artifacts: Vec<Artifact>,
    pub signer_key_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub file: String,
    pub target: String,
    pub sha256: String,
    pub size: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_roundtrip_and_signature() {
        let entries = vec![
            SumEntry {
                sha256: "b".repeat(64),
                file: "zeta".into(),
            },
            SumEntry {
                sha256: "a".repeat(64),
                file: "alpha".into(),
            },
        ];
        let text = format_sums(&entries);
        assert!(text.starts_with(&"a".repeat(64)));
        assert_eq!(parse_sums(&text).len(), 2);
        let key = crate::keys::Seed::generate().identity();
        let sig = sign_sums(&key, text.as_bytes());
        let pk = crate::b64(key.verifying_key().as_bytes());
        assert!(verify_sums(std::slice::from_ref(&pk), text.as_bytes(), &sig).is_ok());
        assert!(verify_sums(&[pk], format!("{text}x").as_bytes(), &sig).is_err());
        assert!(verify_sums(&["AAAA".into()], text.as_bytes(), &sig).is_err());
        let other = vec![SumEntry {
            sha256: "c".repeat(64),
            file: "alpha".into(),
        }];
        assert_eq!(diff_sums(&entries, &other).len(), 2);
    }

    #[test]
    fn a_release_signature_names_its_version_and_verifies_for_that_version_only() {
        let sums = b"aaaa  cloud-x86.img.zst\n";
        let key = crate::keys::Seed::generate().identity();
        let pk = vec![crate::b64(key.verifying_key().as_bytes())];
        let sig = sign_release(&key, "v2", sums);
        assert!(sig.starts_with("azlin-sig-v2 "), "{sig}");
        assert!(sig.contains(" v2 "), "the version is in the file: {sig}");
        let kid = verify_release(&pk, "v2", sums, &sig).unwrap();
        assert_eq!(kid, key_id(&pk[0]));
        assert!(
            verify_release(&pk, "v9", sums, &sig).is_err(),
            "old bytes as a new version"
        );
        assert!(verify_release(&pk, "v2", b"bbbb  cloud-x86.img.zst\n", &sig).is_err());
        let other = vec![crate::b64(
            crate::keys::Seed::generate()
                .identity()
                .verifying_key()
                .as_bytes(),
        )];
        assert!(verify_release(&other, "v2", sums, &sig).is_err());
        // a signature that names v9 but was made over v2's message
        let forged = sig.replace(" v2 ", " v9 ");
        assert!(verify_release(&pk, "v9", sums, &forged).is_err());
        // the unversioned v1 format is no longer taken
        let v1 = sign_sums(&key, sums);
        assert!(verify_release(&pk, "v2", sums, &v1).is_err());
        assert_eq!(
            release_message("v2", b"x"),
            b"azlin-release-v2\nv2\nx".to_vec()
        );
    }

    #[test]
    fn release_versions_are_ordered_and_test_labels_are_not() {
        assert_eq!(version_key("v1"), Some((1, 0, 0)));
        assert_eq!(version_key("v1.2"), Some((1, 2, 0)));
        assert_eq!(version_key("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(version_key("0.1.0"), Some((0, 1, 0)));
        assert_eq!(version_key("v-chaos-12345"), None);
        assert_eq!(version_key("1.2.3-rc1"), None);
        assert_eq!(version_key("v1.2.3.4"), None);
        assert_eq!(version_key(""), None);
        assert!(is_downgrade("v1", "v2"));
        assert!(is_downgrade("v1.9", "v2"));
        assert!(!is_downgrade("v2", "v1"));
        assert!(
            !is_downgrade("v2", "v2"),
            "the same release is no downgrade"
        );
        assert!(!is_downgrade("v1", "0.1.0"));
        assert!(!is_downgrade("v-chaos-1", "v2"), "a label is not ordered");
        assert!(!is_downgrade("v1", "v-mixed-7"));
    }

    /// A control database holding only `release_blobs`, answering the statements the blob
    /// helpers send.
    #[derive(Default, Clone)]
    struct Blobs {
        rows: std::sync::Arc<
            std::sync::Mutex<std::collections::BTreeMap<(String, String, i64), Vec<u8>>>,
        >,
    }

    #[cfg(not(target_family = "wasm"))]
    impl crate::hrana::HttpPost for Blobs {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            _bearer: Option<&'a str>,
            body: Vec<u8>,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
        > {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let text = |a: &serde_json::Value| a["value"].as_str().unwrap_or("").to_string();
            let int = |a: &serde_json::Value| text(a).parse::<i64>().unwrap_or(-1);
            let mut results = Vec::new();
            for r in v["requests"].as_array().unwrap() {
                if r["type"] != "execute" {
                    results.push(serde_json::json!({"type": "ok", "response": {"type": "close"}}));
                    continue;
                }
                let sql = r["stmt"]["sql"].as_str().unwrap_or("");
                let a = r["stmt"]["args"].as_array().cloned().unwrap_or_default();
                let mut rows = self.rows.lock().unwrap();
                let mut out = Vec::new();
                if sql.starts_with("delete from release_blobs") {
                    rows.retain(|(v, t, _), _| !(*v == text(&a[0]) && *t == text(&a[1])));
                } else if sql.starts_with("insert into release_blobs") {
                    let bytes = crate::b64_decode(a[3]["base64"].as_str().unwrap()).unwrap();
                    rows.insert((text(&a[0]), text(&a[1]), int(&a[2])), bytes);
                } else if sql.starts_with("select seq, bytes from release_blobs") {
                    let (v, t, from) = (text(&a[0]), text(&a[1]), int(&a[2]));
                    for ((rv, rt, seq), b) in rows.iter() {
                        if *rv == v && *rt == t && *seq >= from && out.len() < BLOB_ROWS_PER_READ {
                            out.push(serde_json::json!([
                                {"type": "integer", "value": seq.to_string()},
                                {"type": "blob", "base64": crate::b64(b)}
                            ]));
                        }
                    }
                }
                let result = serde_json::json!({
                    "cols": [{"name": "seq"}, {"name": "bytes"}],
                    "rows": out,
                    "affected_row_count": 1
                });
                results.push(serde_json::json!({"type": "ok", "response": {"type": "execute", "result": result}}));
            }
            let body = serde_json::to_vec(&serde_json::json!({ "results": results })).unwrap();
            Box::pin(async move { Ok((200, body)) })
        }
    }

    fn file(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    fn stored(bytes: &[u8]) -> crate::hrana::Client<Blobs> {
        let c = crate::hrana::Client::new(Blobs::default(), "http://127.0.0.1:1", None);
        crate::hrana::ready(c.execute_many(&blob_stmts("v9", "cloud-x86", bytes))).unwrap();
        c
    }

    /// The image in the control database comes back byte for byte, in 1 MiB rows; a version
    /// without rows is an error, so the node goes on to its other sources.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn a_release_file_stored_in_the_control_database_comes_back_from_its_chunks() {
        let bytes = file(5 * BLOB_CHUNK / 2);
        let c = stored(&bytes);
        assert_eq!(c.http().rows.lock().unwrap().len(), 3);
        let back = crate::hrana::ready(read_blob(&c, "v9", "cloud-x86", 64 << 20)).unwrap();
        assert_eq!(crate::sha256(&back), crate::sha256(&bytes));
        assert!(crate::hrana::ready(read_blob(&c, "v8", "cloud-x86", 64 << 20)).is_err());
        // a second store of the same file replaces it, it does not append
        crate::hrana::ready(c.execute_many(&blob_stmts("v9", "cloud-x86", &bytes[..10]))).unwrap();
        let back = crate::hrana::ready(read_blob(&c, "v9", "cloud-x86", 64 << 20)).unwrap();
        assert_eq!(back, &bytes[..10]);
    }

    /// The signed hash catches what the chunks get wrong: a missing row is refused outright, two
    /// rows in each other's place give bytes whose SHA-256 is not the signed one.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn a_missing_or_reordered_chunk_never_passes_for_the_release() {
        let bytes = file(5 * BLOB_CHUNK / 2);
        let c = stored(&bytes);
        let key = |s: i64| ("v9".to_string(), "cloud-x86".to_string(), s);
        let second = c.http().rows.lock().unwrap().remove(&key(1)).unwrap();
        assert!(crate::hrana::ready(read_blob(&c, "v9", "cloud-x86", 64 << 20)).is_err());
        {
            let mut rows = c.http().rows.lock().unwrap();
            let first = rows.insert(key(0), second).unwrap();
            rows.insert(key(1), first);
        }
        let swapped = crate::hrana::ready(read_blob(&c, "v9", "cloud-x86", 64 << 20)).unwrap();
        assert_eq!(swapped.len(), bytes.len());
        assert_ne!(crate::sha256(&swapped), crate::sha256(&bytes));
    }

    #[test]
    fn the_newest_release_below_every_running_one_is_kept_for_rollback() {
        let stored: Vec<String> = ["v1", "v2", "v2.1", "v3", "v-chaos-4"]
            .map(String::from)
            .into();
        let running: Vec<String> = ["v2.1", "v3", "v-dev"].map(String::from).into();
        assert_eq!(
            blobs_to_retire(&stored, &running),
            ["v1"],
            "v2 stays: v2.1's rollback target"
        );
        // below each running release, not only the lowest
        let stored: Vec<String> = ["v1", "v2", "v4"].map(String::from).into();
        let running: Vec<String> = ["v3", "v5"].map(String::from).into();
        assert_eq!(blobs_to_retire(&stored, &running), ["v1"]);
        assert!(
            blobs_to_retire(&stored, &[]).is_empty(),
            "no node: nothing known, nothing goes"
        );
    }

    /// Hrana is JSON and a blob travels as base64: a page of rows has to fit the pinned sqld's
    /// answer limit with room to spare, or the control database never serves a kernel.
    #[test]
    fn a_page_of_release_blobs_fits_one_hrana_response() {
        let base64 = BLOB_CHUNK.div_ceil(3) * 4;
        let page = BLOB_ROWS_PER_READ * (base64 + 256) + 4096;
        assert!(
            page < SQLD_MAX_RESPONSE_BYTES / 2,
            "a page of {BLOB_ROWS_PER_READ} rows is {page} bytes of JSON"
        );
    }

    /// The signed sums list every target's kernel; a node stages only its own.
    #[test]
    fn init_stages_only_the_kernel_of_its_own_target() {
        assert_eq!(kernel_target("cloud-x86.bzImage"), Some("cloud-x86"));
        assert_eq!(kernel_target("qemu-arm64.Image"), Some("qemu-arm64"));
        assert_eq!(kernel_target("cloud-x86.img.zst"), None);
        assert_eq!(
            kernel_is_for("cloud-x86.bzImage", Some("cloud-x86")),
            Ok(())
        );
        assert!(kernel_is_for("qemu-arm64.Image", Some("cloud-x86")).is_err());
        assert!(kernel_is_for("cloud-x86.img.zst", Some("cloud-x86")).is_err());
        assert!(
            kernel_is_for("cloud-x86.bzImage", None).is_err(),
            "a machine that does not know its target stages nothing"
        );
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn a_stored_release_file_over_the_cap_is_refused() {
        let c = stored(&file(5 * BLOB_CHUNK / 2));
        let err =
            crate::hrana::ready(read_blob(&c, "v9", "cloud-x86", 2 * BLOB_CHUNK)).unwrap_err();
        assert!(err.contains("over"), "{err}");
    }

    fn release_key() -> (ed25519_dalek::SigningKey, Vec<String>) {
        let k = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let public = crate::b64(k.verifying_key().as_bytes());
        (k, vec![public])
    }

    /// Every release ever published stays validly signed, so the version check is what keeps an
    /// old kernel out: `init` refuses a signed release below what runs, or below the floor it
    /// keeps, unless a release key signed a permission for that very version.
    #[test]
    fn init_refuses_an_older_signed_release_unless_a_release_key_allowed_that_version() {
        let (k, keys) = release_key();
        let open = HandoverFloor::Open;
        assert_eq!(
            handover_allowed("v2.1.0", "v2.0.0", &open, None, &keys),
            Ok(())
        );
        assert_eq!(
            handover_allowed("v2.0.0", "v2.0.0", &open, None, &keys),
            Ok(()),
            "the running release again"
        );
        let why = handover_allowed("v1.9.0", "v2.0.0", &open, None, &keys).unwrap_err();
        assert!(why.contains("below"), "{why}");
        // the ESP's floor counts where it is above what runs (a rollback booted the old slot)
        let at = HandoverFloor::At("v2.1.0".into());
        assert!(handover_allowed("v2.0.5", "v2.0.0", &at, None, &keys).is_err());
        assert_eq!(
            handover_allowed("v2.1.0", "v2.0.0", &at, None, &keys),
            Ok(())
        );

        let p = sign_downgrade(&k, "v1.9.0");
        assert_eq!(
            handover_allowed("v1.9.0", "v2.0.0", &open, Some(&p), &keys),
            Ok(())
        );
        assert!(
            handover_allowed("v1.8.0", "v2.0.0", &open, Some(&p), &keys).is_err(),
            "a permission names one version"
        );
        let other = ed25519_dalek::SigningKey::from_bytes(&[4; 32]);
        let foreign = sign_downgrade(&other, "v1.9.0");
        assert!(
            handover_allowed("v1.9.0", "v2.0.0", &open, Some(&foreign), &keys).is_err(),
            "a key the image does not trust"
        );
        let release_sig = sign_release(&k, "v1.9.0", b"sums");
        assert!(
            handover_allowed("v1.9.0", "v2.0.0", &open, Some(&release_sig), &keys).is_err(),
            "a release signature is not a downgrade permission"
        );
    }

    #[test]
    fn init_installs_nothing_while_its_floor_does_not_read_and_nothing_it_cannot_order() {
        let (_, keys) = release_key();
        let broken = HandoverFloor::Unreadable("not a version".into());
        assert!(handover_allowed("v3", "v2", &broken, None, &keys).is_err());
        for label in ["v-chaos-12", "1.2.3-rc1", "v2.x", ""] {
            assert!(
                handover_allowed(label, "v2", &HandoverFloor::Open, None, &keys).is_err(),
                "{label:?}"
            );
        }
        // a running label (a dev image) has no order: the floor alone decides
        assert_eq!(
            handover_allowed("v2", "v-dev", &HandoverFloor::Open, None, &keys),
            Ok(())
        );
    }
}
