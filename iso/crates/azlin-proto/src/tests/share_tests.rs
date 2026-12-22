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
    seal_json(key, &json, version)
}

/// `json` sealed for `key` with `version`, as azul-storage seals a manifest.
fn seal_json(key: &[u8; 32], json: &serde_json::Value, version: u8) -> Vec<u8> {
    let full = blake3::derive_key(SHARE_KEY_ID_CONTEXT, key);
    let mut aad = MAGIC.to_vec();
    aad.push(version);
    aad.extend_from_slice(&full[..16]);
    let sealing = blake3::derive_key(SHARE_MANIFEST_CONTEXT, key);
    let nonce = [9u8; NONCE_LEN];
    let plain = serde_json::to_vec(json).expect("json");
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
    assert_eq!(objects[0].stored_size, crate::units::ByteSize::new(1200));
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

/// TESTREVIEW27 (share_tests.rs:51): what `drives delete-objects` takes from a manifest is checked:
/// an entry whose object is not 32 hex digits (a path, a short id) is damage, not a key; an
/// inner version other than 1 is unsupported, though the outer one is right.
#[test]
fn a_manifest_entry_that_names_no_object_or_another_inner_version_is_refused() {
    let (zz, longer) = ("zz".repeat(16), format!("{A}0"));
    for object in ["../../.azlin/index", "ab12", zz.as_str(), longer.as_str()] {
        let m = sealed(&KEY, &[(A, 1, "a"), (object, 2, "b")], VERSION);
        assert_eq!(
            open_manifest(&KEY, &m),
            Err(ShareError::Damaged("an entry's object".into())),
            "{object}"
        );
    }
    let inner_v2 = serde_json::json!({"v": 2, "entries": []});
    assert_eq!(
        open_manifest(&KEY, &seal_json(&KEY, &inner_v2, VERSION)),
        Err(ShareError::Unsupported(2))
    );
    let not_json = serde_json::json!("not a manifest");
    assert!(matches!(
        open_manifest(&KEY, &seal_json(&KEY, &not_json, VERSION)),
        Err(ShareError::Damaged(_))
    ));
}

/// TESTREVIEW27 (share_tests.rs:51): a presigned link whose manifest URL names another share's
/// manifest (in the same bucket) is refused, so a link cannot pair one share's key with another
/// share's objects.
#[test]
fn a_link_whose_manifest_url_is_another_share_s_is_refused() {
    let key = hex::encode(KEY);
    let other = hex::encode(share_id(&[6; 32]));
    let url = format!(
        "https://b1.s3.azlin.io/d-x/.azlin/shares/{other}.azs?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature=ab"
    );
    let link = format!("https://view.azlin.io/#m={}&k={key}", encoded(&url));
    assert_eq!(
        parse_link(&link),
        Err(ShareError::BadLink(
            "the manifest's URL is another share's".into()
        ))
    );
    // a URL with no key in its path, or that does not decode
    let bare = format!(
        "https://view.azlin.io/#m={}&k={key}",
        encoded("https://b1.s3.azlin.io/d-x")
    );
    assert!(matches!(parse_link(&bare), Err(ShareError::BadLink(_))));
    let broken = format!("https://view.azlin.io/#m=%ZZ&k={key}");
    assert!(matches!(parse_link(&broken), Err(ShareError::BadLink(_))));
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

/// Where in `shown` the key `key` is printed, in any form a Debug could print it: the encoding's
/// name, none when it is nowhere.
fn key_shown_as(shown: &str, key: &[u8; 32]) -> Option<&'static str> {
    let forms: [(&'static str, String); 6] = [
        ("hex", hex::encode(key)),
        ("upper hex", hex::encode_upper(key)),
        ("base64", crate::b64(key)),
        ("base64url", crate::b64url(key)),
        ("array", format!("{key:?}")),
        (
            "decimal",
            key.iter()
                .map(|b| b.to_string())
                .collect::<Vec<_>>()
                .join(", "),
        ),
    ];
    forms
        .into_iter()
        .find(|(_, form)| shown.contains(form.as_str()))
        .map(|(name, _)| name)
}

/// REVIEW28 P1-TS7: the share key is in no encoding in a link's Debug. The check looked for the
/// key as a Debug array of bytes only, and passed for a Debug that printed it as hex or base64.
/// The key here has distinct bytes (a repeated byte hides an encoding that prints byte by byte),
/// and the check itself is proved on a link type that leaks in each form.
#[test]
fn p1_ts7_a_share_links_debug_shows_its_key_in_no_encoding_at_all() {
    // 0x41, 0x44, ...: distinct and printable
    let key: [u8; 32] = std::array::from_fn(|i| 0x41 + 3 * i as u8);
    let id = hex::encode(share_id(&key));
    let link = format!("https://dl.azlin.io/s/{id}#k={}", hex::encode(key));
    let l = parse_link(&link).expect("reads");
    assert_eq!(*l.key.expose(), key);
    let shown = format!("{l:?} {l:#?}");
    assert!(shown.contains("key: <redacted>"), "{shown}");
    assert_eq!(key_shown_as(&shown, &key), None, "{shown}");
    // the oracle can fail: a Debug that prints the key in each of the forms is found in each
    for (form, text) in [
        ("hex", hex::encode(key)),
        ("base64", crate::b64(&key)),
        ("base64url", crate::b64url(&key)),
        ("array", format!("{key:?}")),
    ] {
        let leaky = format!("ShareLink {{ key: {text} }}");
        assert!(
            key_shown_as(&leaky, &key).is_some(),
            "a Debug that prints the key as {form} is found: {leaky}"
        );
    }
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
