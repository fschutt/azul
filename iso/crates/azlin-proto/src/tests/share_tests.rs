//! The share link and the AZS1 manifest, sealed here the way azul-storage's `crypto::share`
//! documents and seals it.

use super::*;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};

const KEY: [u8; 32] = [5; 32];

/// A manifest of `entries` (`(object hex, stored size, name)`), sealed for `key` with `version`.
fn sealed(key: &[u8; 32], entries: &[(&str, u64, &str)], version: u8) -> Vec<u8> {
    let entries: Vec<serde_json::Value> = entries
        .iter()
        .map(|(object, size, name)| {
            serde_json::json!({
                "name": name, "object": object, "stored_size": size, "size": size,
                "blake3": "00".repeat(32), "wrapped_key": "00".repeat(88),
            })
        })
        .collect();
    let json = serde_json::json!({
        "v": 1, "created": 1_791_255_600u64, "expires": null, "title": "holiday", "entries": entries,
    });
    let full = blake3::derive_key(SHARE_KEY_ID_CONTEXT, key);
    let mut aad = MAGIC.to_vec();
    aad.push(version);
    aad.extend_from_slice(&full[..16]);
    let sealing = blake3::derive_key(SHARE_MANIFEST_CONTEXT, key);
    let nonce = [9u8; NONCE_LEN];
    let plain = serde_json::to_vec(&json).expect("json");
    let ct = XChaCha20Poly1305::new(Key::from_slice(&sealing))
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &plain,
                aad: &aad,
            },
        )
        .expect("sealed");
    let mut out = MAGIC.to_vec();
    out.push(version);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

const A: &str = "ab12cd34ef56ab12cd34ef56ab12cd34";
const B: &str = "00ff00ff00ff00ff00ff00ff00ff00ff";

#[test]
fn a_manifest_opened_with_its_share_key_names_its_objects_and_never_their_names() {
    let m = sealed(&KEY, &[(A, 1200, "films/a.mkv"), (B, 34, "b.txt")], VERSION);
    let objects = open_manifest(&KEY, &m).expect("opens");
    let keys: Vec<&str> = objects.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            format!("data/ab/{A}").as_str(),
            format!("data/00/{B}").as_str()
        ]
    );
    assert_eq!(objects[0].stored_size, 1200);
    assert!(!format!("{objects:?}").contains("films"), "no names");
}

#[test]
fn another_key_changed_bytes_or_another_format_do_not_open() {
    let m = sealed(&KEY, &[(A, 1, "a")], VERSION);
    assert_eq!(open_manifest(&[6; 32], &m), Err(ShareError::WrongKey));
    let mut changed = m.clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    assert_eq!(open_manifest(&KEY, &changed), Err(ShareError::WrongKey));
    let mut magic = m.clone();
    magic[0] = b'X';
    assert_eq!(open_manifest(&KEY, &magic), Err(ShareError::NotAManifest));
    let v2 = sealed(&KEY, &[(A, 1, "a")], 2);
    assert_eq!(open_manifest(&KEY, &v2), Err(ShareError::Unsupported(2)));
    assert_eq!(open_manifest(&KEY, b"AZS1"), Err(ShareError::NotAManifest));
}

#[test]
fn a_share_s_manifest_is_named_by_its_key_s_id() {
    let full = blake3::derive_key(SHARE_KEY_ID_CONTEXT, &KEY);
    assert_eq!(&share_id(&KEY)[..], &full[..16]);
    let id = share_id(&KEY);
    let want = format!(".azlin/shares/{}.azs", hex::encode(id));
    assert_eq!(manifest_key(&id), want);
    assert_eq!(
        object_key(&A.to_ascii_uppercase()),
        Some(format!("data/ab/{A}"))
    );
    assert_eq!(object_key("ab12"), None);
    assert_eq!(object_key(&"zz".repeat(16)), None);
}

/// `s`, percent-encoded as a link's fragment carries a URL.
fn encoded(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[test]
fn a_share_link_names_its_key_and_its_manifest_in_either_form() {
    let id = hex::encode(share_id(&KEY));
    let key = hex::encode(KEY);
    let manifest = format!(".azlin/shares/{id}.azs");
    let url = format!(
        "https://b1.s3.azlin.io/d-x/.azlin/shares/{id}.azs?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature=ab"
    );
    let presigned = format!("https://view.azlin.io/#m={}&k={key}", encoded(&url));
    let l = parse_link(&presigned).expect("reads");
    assert_eq!(*l.key.expose(), KEY);
    assert!(
        !format!("{l:?}").contains(&format!("{:?}", KEY)),
        "the share key never in a Debug (ARCH27 RF10): {l:?}"
    );
    assert_eq!(l.manifest_bucket.as_deref(), Some("d-x"));
    assert_eq!(l.manifest_key, manifest);
    let served = format!("https://dl.azlin.io/s/{id}#k={key}");
    let l = parse_link(&served).expect("reads");
    assert_eq!(
        (l.manifest_bucket, l.manifest_key),
        (None, manifest.clone())
    );
    // the id in the path is the key's
    let other = format!("https://dl.azlin.io/s/{}#k={key}", "0".repeat(32));
    assert!(matches!(parse_link(&other), Err(ShareError::BadLink(_))));
    // without the key nothing opens
    let bare = format!("https://dl.azlin.io/s/{id}");
    assert_eq!(parse_link(&bare), Err(ShareError::NoKey));
    let short = format!("https://dl.azlin.io/s/{id}#k=abcd");
    assert!(matches!(parse_link(&short), Err(ShareError::BadLink(_))));
}
