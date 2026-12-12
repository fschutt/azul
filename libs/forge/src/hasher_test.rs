use azul_crypto::hash::{hash_role, HashRole};

use super::*;
use crate::algs::{default_hash, HashId, BLAKE3_256, SHA256, SHA384, SHA3_512, SHA512};
use crate::ops::{open, seal, EntityKind, Op, OpsError, Pack};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_hashes_are_the_real_ones() {
    let h = CryptoHasher;
    assert_eq!(
        hex(&h.digest(SHA256, b"abc").expect("sha-256")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hex(&h.digest(SHA384, b"abc").expect("sha-384")),
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
    );
}

#[test]
fn every_registered_hash_gives_its_length_and_the_same_digest_twice() {
    let h = CryptoHasher;
    for (alg, len) in [
        (SHA256, 32),
        (SHA384, 48),
        (SHA512, 64),
        (SHA3_512, 64),
        (BLAKE3_256, 32),
    ] {
        let first = h.digest(alg, b"azlin").expect("known");
        assert_eq!(first.len(), len, "{alg:?}");
        assert_eq!(h.digest(alg, b"azlin"), Some(first.clone()));
        assert_ne!(h.digest(alg, b"azlin!"), Some(first));
    }
}

#[test]
fn an_id_that_is_no_hash_is_unknown_not_a_crash() {
    let h = CryptoHasher;
    for id in [0, 1, 3, 16, 48, 64, 999, u16::MAX] {
        assert_eq!(h.digest(AlgId(id), b"x"), None, "{id}");
    }
}

#[test]
fn the_default_role_is_the_hash_new_ids_use() {
    let h = CryptoHasher;
    let by_role = hash_role(HashRole::Content, b"pack");
    assert_eq!(by_role.alg, default_hash().id());
    assert_eq!(h.digest(by_role.alg, b"pack"), Some(by_role.bytes));
}

#[test]
fn a_pack_sealed_with_it_opens_checked() {
    let h = CryptoHasher;
    let pack = Pack {
        kind: EntityKind::Issue,
        entity: None,
        author: String::from("import:github.com:42"),
        lamport: 1_700_000_000_000,
        parents: Vec::new(),
        ops: vec![Op::Create {
            title: String::from("a title"),
            body: String::new(),
            number: Some(1),
            nonce: Vec::new(),
            pull: None,
        }],
        source: None,
    };
    let sealed = seal(pack, &h, None).expect("seal");
    assert_eq!(sealed.id.alg, SHA384);
    assert!(sealed.id.well_formed() && sealed.id.is_for_new_ids());
    let opened = open(&sealed.bytes, &sealed.id, &h).expect("open");
    assert!(opened.verified);
    assert_eq!(opened.sealed.id, sealed.id);
    let other = HashId {
        digest: vec![0; 48],
        ..sealed.id.clone()
    };
    assert_eq!(
        open(&sealed.bytes, &other, &h).unwrap_err(),
        OpsError::IdMismatch
    );
}
