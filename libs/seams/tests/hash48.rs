//! `Hash48`, `hash48` and `Hash48Writer`: SHA-384 over a layout that names its domain and frames its
//! parts, with one strict text.
//!
//! Implements planning/architecture.md section 5.9 (hash chains: `prev` is a hash) and section 2.5
//! (a domain string per structure).

use std::collections::BTreeSet;

use azlin_seams::sim::Rng;
use azlin_seams::{hash32, hash48, Hash32, Hash48, Hash48Writer, IdError};
use azul_crypto::hash::{hash_role, HashRole};

mod common;
use common::to_hex;

/// The bytes `hash48` hashes, written out: the prefix, the domain and the parts, each behind its
/// length (`u64`, little-endian).
fn layout(domain: &str, parts: &[&[u8]]) -> Vec<u8> {
    let mut out = b"azlin-hash48-v1\0".to_vec();
    for part in std::iter::once(domain.as_bytes()).chain(parts.iter().copied()) {
        out.extend_from_slice(&(part.len() as u64).to_le_bytes());
        out.extend_from_slice(part);
    }
    out
}

#[test]
fn hash48_is_sha_384_of_the_written_layout() {
    // Known answers, made with Python's hashlib over the same layout.
    let known: [(&str, &[&[u8]], &str); 3] = [
        (
            "azlin-test-v1",
            &[b"hello", b"world"],
            "fdc30c00c4a6e6a9ad6423d4cb0fec7deb209e27d28d317603c056d721462a42c822c81261f2682f23be7b18c727de7c",
        ),
        (
            "azlin-test-v1",
            &[],
            "fe7bf4d5e44bb7216c3f42811a99ab647339ea14f14d568744cd94f569475a1e672cf67b662df27dc6c761c86aec3e31",
        ),
        (
            "",
            &[b""],
            "c79b8704bfae7214bc375ea52e733a90dbc1b2410f8cf727046f93b3d441e5b5873708ac760ec1c4f3d938079b859d50",
        ),
    ];
    for (domain, parts, text) in known {
        let hash = hash48(domain, parts);
        assert_eq!(hash.to_string(), text, "{domain:?} {parts:?}");
        assert_eq!(
            hash.as_bytes().as_slice(),
            hash_role(HashRole::Id, &layout(domain, parts)).bytes
        );
    }
}

#[test]
fn the_same_parts_under_another_domain_give_another_hash() {
    let parts: [&[u8]; 2] = [b"hello", b"world"];
    for (one, other) in [
        ("azlin-test-v1", "azlin-test-v2"),
        ("azlin-test-v1", "azlin-other-v1"),
        ("a", ""),
    ] {
        assert_ne!(hash48(one, &parts), hash48(other, &parts), "{one:?}");
        assert_ne!(hash32(one, &parts), hash32(other, &parts), "{one:?}");
    }
    // The domain is no part: moved from one to the other it gives another hash.
    assert_ne!(
        hash48("azlin-test-v1", &[b"x"]),
        hash48("", &[b"azlin-test-v1", b"x"])
    );
    assert_ne!(hash48("ab", &[b"c"]), hash48("a", &[b"bc"]));
}

#[test]
fn the_same_bytes_cut_into_other_parts_give_another_hash() {
    let cuts: [&[&[u8]]; 7] = [
        &[b"abc"],
        &[b"ab", b"c"],
        &[b"a", b"bc"],
        &[b"c", b"ab"],
        &[b"", b"abc"],
        &[b"abc", b""],
        &[b"abc", b"", b""],
    ];
    let hashes: BTreeSet<Hash48> = cuts.iter().map(|parts| hash48("d", parts)).collect();
    assert_eq!(hashes.len(), cuts.len());
    let short: BTreeSet<Hash32> = cuts.iter().map(|parts| hash32("d", parts)).collect();
    assert_eq!(short.len(), cuts.len());
    assert_ne!(
        hash48("d", &[]),
        hash48("d", &[b""]),
        "no part is not an empty one"
    );
    // A part that looks like a length and a part does not become one.
    let mut forged = 1u64.to_le_bytes().to_vec();
    forged.push(b'a');
    assert_ne!(hash48("d", &[&forged]), hash48("d", &[b"a"]));
}

#[test]
fn the_writer_gives_the_hash_of_the_same_parts() {
    let mut rng = Rng::new(0x4845);
    for _ in 0..100 {
        let count = rng.below(5).unwrap_or(0) as usize;
        let parts: Vec<Vec<u8>> = (0..count)
            .map(|_| {
                let len = rng.below(200).unwrap_or(0) as usize;
                rng.bytes(len)
            })
            .collect();
        let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
        let mut writer = Hash48Writer::new("azlin-prop-v1");
        for part in &refs {
            writer.part(part);
        }
        assert_eq!(writer.finish(), hash48("azlin-prop-v1", &refs));
    }
}

#[test]
fn hash48_zero_and_order() {
    assert_eq!(Hash48::LEN, 48);
    assert!(Hash48::ZERO.is_zero());
    assert_eq!(Hash48::ZERO.to_string(), "0".repeat(96));
    assert!(!hash48("d", &[]).is_zero());
    let (mut last, mut first) = ([0u8; 48], [0u8; 48]);
    last[47] = 1;
    first[0] = 1;
    let (last, first) = (Hash48::from_bytes(last), Hash48::from_bytes(first));
    assert!(!last.is_zero() && !first.is_zero());
    // Ordered as bytes, the first byte counts most: a key of a map.
    assert!(Hash48::ZERO < last && last < first);
}

#[test]
fn the_text_of_a_hash48_is_strict() {
    let hash = hash48("azlin-test-v1", &[b"x"]);
    let text = hash.to_string();
    assert_eq!(text, to_hex(hash.as_bytes()));
    assert_eq!(text.len(), 96);
    assert_eq!(text.parse::<Hash48>(), Ok(hash));
    assert_eq!(format!("{hash:?}"), format!("Hash48({text})"));

    for len in [0usize, 1, 64, 94, 95, 97, 98, 192] {
        assert_eq!(
            "a".repeat(len).parse::<Hash48>(),
            Err(IdError::Length),
            "{len} digits"
        );
    }
    let valid = "0123456789abcdef".repeat(6);
    assert_eq!(
        valid.parse::<Hash48>().map(|h| h.to_string()),
        Ok(valid.clone())
    );
    for bad in [
        'A', 'F', 'g', 'x', ' ', '\n', '\0', '-', '+', '/', ':', '`', '@',
    ] {
        for position in [0usize, 1, 47, 48, 94, 95] {
            let mut bytes = valid.clone().into_bytes();
            bytes[position] = bad as u8;
            let text = String::from_utf8(bytes).expect("ascii");
            assert_eq!(
                text.parse::<Hash48>(),
                Err(IdError::BadDigit),
                "{bad:?} at {position}"
            );
        }
    }

    // The text of a short hash is none of an id, and the other way round.
    let short = hash32("azlin-test-v1", &[b"x"]).to_string();
    assert_eq!(short.parse::<Hash48>(), Err(IdError::Length));
    assert_eq!(text.parse::<Hash32>(), Err(IdError::Length));
}
