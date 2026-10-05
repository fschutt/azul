//! Releases (D34, D40, D59): `SHA256SUMS`, its Ed25519 signature, and the release record in Turso.
//!
//! `SHA256SUMS` is the `sha256sum` format (`<hex>  <file>`), sorted by file name so it is reproducible.
//! `SHA256SUMS.sig` is `azlin-sig-v1 <key id> <base64 signature>\n` over the exact bytes of `SHA256SUMS`.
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
}
