//! `Digest`, `HashVersion`, `digest` and `DigestWriter`: a digest that names its version, with the
//! size a property of the version. Version 1 is `hash32` as it always was; version 2 is SHA-384.
//!
//! Implements planning/architecture.md section 5.9 (a hash of the state that replicas compare) and
//! section 2.5 (a domain string per structure); crypto audit 2026-12-09, CRYPTO-37.

use std::collections::BTreeSet;

use azlin_seams::{digest, hash32, Digest, DigestError, DigestWriter, Hash32, HashVersion};
use azul_crypto::hash::{hash_role, HashRole};
use azul_crypto::kdf::blake3_derive_key;

mod common;
use common::to_hex;

/// The bytes of the parts, each behind its length (`u64`, little-endian).
fn framed(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(&(part.len() as u64).to_le_bytes());
        out.extend_from_slice(part);
    }
    out
}

/// The bytes a digest of version 2 hashes: the prefix, the length of the domain, the domain, then
/// the fields.
fn v2_input(domain: &str, fields: &[u8]) -> Vec<u8> {
    let mut out = b"azlin-digest-v2\0".to_vec();
    out.extend_from_slice(&(domain.len() as u64).to_le_bytes());
    out.extend_from_slice(domain.as_bytes());
    out.extend_from_slice(fields);
    out
}

#[test]
fn the_size_is_a_property_of_the_version() {
    assert_eq!(HashVersion::V1.digest_len(), 32);
    assert_eq!(HashVersion::V2.digest_len(), 48);
    assert_eq!(Digest::MAX_LEN, 48);
    assert_eq!(HashVersion::V1.id(), 1);
    assert_eq!(HashVersion::V2.id(), 2);
    assert_eq!(HashVersion::V1.name(), "BLAKE3-256 derive_key");
    assert_eq!(HashVersion::V2.name(), "SHA-384");
    // A new digest is made with the current version, and that is the stronger one.
    assert_eq!(HashVersion::CURRENT, HashVersion::V2);
    for version in [HashVersion::V1, HashVersion::V2] {
        assert_eq!(HashVersion::from_id(version.id()), Ok(version));
        let made = digest(version, "azlin-test-v1", &[b"a"]);
        assert_eq!(made.as_bytes().len(), version.digest_len());
        assert_eq!(made.version(), version);
        assert_eq!(made.to_string().len(), 2 * version.digest_len());
    }
}

#[test]
fn an_unknown_version_id_is_an_error() {
    for id in [0u8, 3, 4, 100, 255] {
        assert_eq!(
            HashVersion::from_id(id),
            Err(DigestError::UnknownVersion(id))
        );
    }
    assert_eq!(
        DigestError::UnknownVersion(9).to_string(),
        "the digest version 9 is unknown"
    );
}

#[test]
fn version_1_is_hash32_and_reads_as_before() {
    let parts: [&[u8]; 2] = [b"hello", b"world"];
    let old = hash32("azlin-test-v1", &parts);
    let made = digest(HashVersion::V1, "azlin-test-v1", &parts);
    assert_eq!(made.as_bytes(), old.as_bytes().as_slice());
    assert_eq!(made.as_hash32(), Some(old));
    assert_eq!(Digest::from(old), made);
    assert_eq!(made.to_string(), old.to_string());
    // The same layout as the oracle of azlin-crypto, byte for byte.
    assert_eq!(
        made.as_bytes(),
        blake3_derive_key("azlin-test-v1", &framed(&parts)).as_slice()
    );
    // The old text reads as a digest of version 1.
    let text = old.to_string();
    assert_eq!(text.parse::<Digest>(), Ok(made));
    assert_eq!(text.parse::<Hash32>(), Ok(old));
}

#[test]
fn version_2_is_sha_384_of_a_layout_that_names_its_domain() {
    let parts: [&[u8]; 2] = [b"hello", b"world"];
    let made = digest(HashVersion::V2, "azlin-test-v1", &parts);
    // Known answers, made with Python's hashlib over the same layout.
    assert_eq!(
        made.to_string(),
        "8181d8d9173de9fde64cc7d80ab3a6cb1d6642b1531a3f8ee8b7dc1dde8aa845d9a096b27498f8b0689a949e7076db0b"
    );
    assert_eq!(
        digest(HashVersion::V2, "azlin-test-v1", &[]).to_string(),
        "4a421e5b693b49939de16608ebb7706d4fb7d6ebba0192d955bfe46efce1d186705eb3288d258b02d6039e871ab4a5ad"
    );
    assert_eq!(
        digest(HashVersion::V2, "", &[b""]).to_string(),
        "01dca44fbae6ec71e25fafb37630ddf50d7f1c1cfd31fb6df0d7dfce75d6115a395ccab9ef21f99556d0a308f7d60964"
    );
    // And the same through the hash role of azlin-crypto, over the layout written out.
    let expected = hash_role(HashRole::Id, &v2_input("azlin-test-v1", &framed(&parts)));
    assert_eq!(made.as_bytes(), expected.bytes.as_slice());
    // A version 2 digest is no hash32.
    assert_eq!(made.as_hash32(), None);
}

#[test]
fn the_writer_puts_nothing_between_the_fields() {
    let known = "339670a6e17d9be0a921d296e464656cd68cc9b5d3879a1d809cd2615e81913ea85cbc9fd775926b57d396788d48cc7b";
    let mut writer = DigestWriter::new(HashVersion::V2, "azlin-state-v2");
    writer.update(b"raw ");
    writer.update(b"fields");
    assert_eq!(writer.finish().to_string(), known);

    let mut whole = DigestWriter::new(HashVersion::V2, "azlin-state-v2");
    whole.update(b"raw fields");
    assert_eq!(whole.finish().to_string(), known);

    // Version 1 of the writer is the derive-key hash of the same fields.
    let mut old = DigestWriter::new(HashVersion::V1, "azlin-state-v2");
    old.update(b"raw fields");
    assert_eq!(
        old.finish().as_bytes(),
        blake3_derive_key("azlin-state-v2", b"raw fields").as_slice()
    );
}

#[test]
fn a_domain_and_a_cut_of_the_parts_change_the_digest_in_both_versions() {
    for version in [HashVersion::V1, HashVersion::V2] {
        let one = digest(version, "d", &[b"ab", b"c"]);
        let two = digest(version, "d", &[b"a", b"bc"]);
        let whole = digest(version, "d", &[b"abc"]);
        assert_ne!(one, two);
        assert_ne!(one, whole);
        assert_ne!(two, whole);
        assert_ne!(digest(version, "d", &[]), digest(version, "d", &[b""]));
        assert_ne!(digest(version, "d", &[b"x"]), digest(version, "e", &[b"x"]));
        assert_ne!(
            digest(version, "a", &[b"x"]),
            digest(version, "", &[b"a", b"x"])
        );
        assert_eq!(digest(version, "d", &[b"x"]), digest(version, "d", &[b"x"]));
    }
    // The two versions of the same input are two digests, never equal and never mixed up.
    let v1 = digest(HashVersion::V1, "d", &[b"x"]);
    let v2 = digest(HashVersion::V2, "d", &[b"x"]);
    assert_ne!(v1, v2);
    assert_ne!(v1.as_bytes(), &v2.as_bytes()[..32]);
}

#[test]
fn the_text_form_is_strict_and_its_length_names_the_version() {
    for version in [HashVersion::V1, HashVersion::V2] {
        let made = digest(version, "azlin-test-v1", &[b"a"]);
        let text = made.to_string();
        assert_eq!(text, to_hex(made.as_bytes()));
        assert_eq!(text.parse::<Digest>(), Ok(made));
        assert_eq!(text.parse::<Digest>().map(|d| d.version()), Ok(version));
        // No uppercase, no spaces, no prefix.
        assert_eq!(
            text.to_uppercase().parse::<Digest>(),
            Err(DigestError::BadDigit)
        );
        assert_eq!(
            format!(" {text}").parse::<Digest>(),
            Err(DigestError::Length)
        );
        assert_eq!(
            format!("0x{text}").parse::<Digest>(),
            Err(DigestError::Length)
        );
        let mut bad = text.clone();
        bad.replace_range(..1, "g");
        assert_eq!(bad.parse::<Digest>(), Err(DigestError::BadDigit));
    }
    // A length that is no version's is a length error.
    for length in [0usize, 1, 62, 63, 65, 94, 95, 97, 128] {
        assert_eq!(
            "a".repeat(length).parse::<Digest>(),
            Err(DigestError::Length),
            "{length}"
        );
    }
    assert_eq!(
        "a".repeat(64).parse::<Digest>().map(|d| d.version()),
        Ok(HashVersion::V1)
    );
    assert_eq!(
        "a".repeat(96).parse::<Digest>().map(|d| d.version()),
        Ok(HashVersion::V2)
    );
}

#[test]
fn the_binary_form_starts_with_the_version() {
    for version in [HashVersion::V1, HashVersion::V2] {
        let made = digest(version, "azlin-test-v1", &[b"a"]);
        let bytes = made.to_versioned_bytes();
        assert_eq!(bytes.len(), 1 + version.digest_len());
        assert_eq!(bytes.first(), Some(&version.id()));
        assert_eq!(Digest::from_versioned_bytes(&bytes), Ok(made));
        // A byte too few or too many is a length error, never a guess.
        assert_eq!(
            Digest::from_versioned_bytes(&bytes[..bytes.len() - 1]),
            Err(DigestError::Length)
        );
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(
            Digest::from_versioned_bytes(&longer),
            Err(DigestError::Length)
        );
        // The raw bytes need the length of their version.
        assert_eq!(Digest::from_bytes(version, made.as_bytes()), Ok(made));
        assert_eq!(
            Digest::from_bytes(version, &[0u8; 5]),
            Err(DigestError::Length)
        );
    }
    assert_eq!(Digest::from_versioned_bytes(&[]), Err(DigestError::Length));
    assert_eq!(
        Digest::from_versioned_bytes(&[0, 1, 2, 3]),
        Err(DigestError::UnknownVersion(0))
    );
    assert_eq!(
        Digest::from_versioned_bytes(&[7; 49]),
        Err(DigestError::UnknownVersion(7))
    );
    // A 32-byte form under version 2 is not read as a short digest.
    let mut short = vec![2u8];
    short.extend_from_slice(&[0u8; 32]);
    assert_eq!(
        Digest::from_versioned_bytes(&short),
        Err(DigestError::Length)
    );
}

#[test]
fn a_digest_is_ordered_hashable_and_debug_names_the_version() {
    let a = digest(HashVersion::V1, "d", &[b"1"]);
    let b = digest(HashVersion::V2, "d", &[b"1"]);
    let set: BTreeSet<Digest> = [a, b, a].into_iter().collect();
    assert_eq!(set.len(), 2);
    assert_eq!(format!("{a:?}"), format!("Digest(v1:{a})"));
    assert_eq!(format!("{b:?}"), format!("Digest(v2:{b})"));
}
