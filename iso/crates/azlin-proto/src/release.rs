//! Releases (D34, D40, D59): `SHA256SUMS`, its Ed25519 signature, and the release record in Turso.
//!
//! `SHA256SUMS` is the `sha256sum` format (`<hex>  <file>`), sorted by file name so it is reproducible.
//! `SHA256SUMS.sig` is `azlin-sig-v2 <key id> <version> <base64 signature>\n` over
//! `azlin-release-v2\n<version>\n` and the exact bytes of `SHA256SUMS` ([`sign_release`]): the
//! signature names the release it is for, so a release row cannot pass old bytes off as a new version
//! (F17). Nodes refuse a signed version below the highest they ran ([`is_downgrade`]) unless the
//! operator allowed it through the admin port. (`azlin-sig-v1`, over the sums alone, is no longer
//! taken.)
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
        let sums = b"aaaa  sx65.img.zst\n";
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
        assert!(verify_release(&pk, "v2", b"bbbb  sx65.img.zst\n", &sig).is_err());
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
}
