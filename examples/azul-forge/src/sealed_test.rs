use super::*;

use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::{SUITE_HYBRID_768, SUITE_STRONG_1024};
use azul_crypto::rng::testing::SeqRng;

use crate::fold::fold;
use crate::ops::{seal, EntityKind, Op, Pack};
use crate::store::{
    parse_sealed_path, sealed_path, ShardKind, ShardRepo, ShardStore, StoreError, SEALED_KEY_LEN,
};
use crate::testkit::{FakeHasher, MemRepo, MemServer};

fn hasher() -> FakeHasher {
    FakeHasher::new()
}

fn store() -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::new())
}

fn born(text: &str) -> Sealed {
    let pack = Pack {
        kind: EntityKind::Issue,
        entity: None,
        author: String::from("alice"),
        lamport: 1000,
        parents: Vec::new(),
        ops: vec![Op::Create {
            title: text.to_string(),
            body: String::from("a text nobody else may read"),
            number: None,
            nonce: text.as_bytes().to_vec(),
            pull: None,
        }],
        source: None,
    };
    seal(pack, &hasher(), None).unwrap()
}

fn reader(seed: u8) -> (KemPublic, KemSecret) {
    kem_keygen(SUITE_STRONG_1024, &mut SeqRng::counting(seed, 4096)).unwrap()
}

fn sealed_for(pack: &Sealed, to: &KemPublic, seed: u8) -> SealedFile {
    seal_pack(
        &Policy::strongest(),
        pack,
        to,
        &mut SeqRng::counting(seed, 4096),
    )
    .unwrap()
}

#[test]
fn a_sealed_pack_is_read_by_its_recipient_and_the_tree_has_no_plain_pack() {
    let (public, secret) = reader(1);
    let a = born("a private issue");
    let file = sealed_for(&a, &public, 100);
    assert!(
        !file
            .bytes
            .windows(b"a text nobody else may read".len())
            .any(|w| w == b"a text nobody else may read"),
        "the envelope does not show the text"
    );
    let mut st = store();
    let report = st.append_sealed(std::slice::from_ref(&file)).unwrap();
    assert_eq!((report.written, report.commits), (1, 1));

    let mut loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert_eq!(loaded.set.len(), 0, "no plain pack in the repository");
    assert_eq!(loaded.sealed.len(), 1);
    assert!(loaded.skipped.is_empty(), "{:?}", loaded.skipped);

    let opening = open_sealed(&Policy::strongest(), &secret, &loaded.sealed, &hasher());
    assert_eq!(opening.packs, vec![a.clone()]);
    assert_eq!((opening.for_others, opening.failed.len()), (0, 0));
    opening.add_to(&mut loaded.set);
    assert_eq!(loaded.set.len(), 1);
    assert!(fold(&loaded.set, &a.id).is_some());
}

#[test]
fn a_file_sealed_to_someone_else_is_counted_and_kept() {
    let (alice, alice_secret) = reader(1);
    let (bob, bob_secret) = reader(2);
    let a = born("for both");
    let files = [sealed_for(&a, &alice, 100), sealed_for(&a, &bob, 101)];
    assert_ne!(files[0].path(), files[1].path());
    let mut st = store();
    st.append_sealed(&files).unwrap();
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert_eq!(loaded.sealed.len(), 2);

    let for_alice = open_sealed(&Policy::strongest(), &alice_secret, &loaded.sealed, &hasher());
    assert_eq!((for_alice.packs.len(), for_alice.for_others), (1, 1));
    let for_bob = open_sealed(&Policy::strongest(), &bob_secret, &loaded.sealed, &hasher());
    assert_eq!((for_bob.packs.len(), for_bob.for_others), (1, 1));
    let (_, nobody) = reader(3);
    let none = open_sealed(&Policy::strongest(), &nobody, &loaded.sealed, &hasher());
    assert_eq!((none.packs.len(), none.for_others, none.failed.len()), (0, 2, 0));
}

#[test]
fn an_altered_envelope_does_not_open_and_the_rest_still_do() {
    let (public, secret) = reader(1);
    let a = born("one");
    let b = born("two");
    let mut bad = sealed_for(&a, &public, 100);
    let last = bad.bytes.len() - 1;
    bad.bytes[last] ^= 1;
    let good = sealed_for(&b, &public, 101);
    let opening = open_sealed(&Policy::strongest(), &secret, &[bad, good], &hasher());
    assert_eq!(opening.packs, vec![b]);
    assert_eq!(opening.failed, vec![(a.id.clone(), "crypto-auth-failed")]);
}

#[test]
fn an_envelope_moved_under_another_pack_id_does_not_open() {
    let (public, secret) = reader(1);
    let a = born("one");
    let b = born("two");
    let mut moved = sealed_for(&a, &public, 100);
    moved.pack = b.id.clone();
    moved.entity = b.id.clone();
    let opening = open_sealed(&Policy::strongest(), &secret, &[moved], &hasher());
    assert!(opening.packs.is_empty());
    assert_eq!(opening.failed, vec![(b.id, "crypto-auth-failed")]);
}

#[test]
fn a_sealed_pack_in_the_wrong_folder_is_listed_not_shown() {
    let (public, secret) = reader(1);
    let a = born("one");
    let other = born("other");
    let mut file = sealed_for(&a, &public, 100);
    file.entity = other.id.clone();
    let opening = open_sealed(&Policy::strongest(), &secret, &[file], &hasher());
    assert!(opening.packs.is_empty());
    assert_eq!(opening.failed, vec![(a.id, "store-wrong-folder")]);
}

#[test]
fn the_policy_refuses_to_seal_under_a_weaker_suite() {
    let (weak, _) = kem_keygen(SUITE_HYBRID_768, &mut SeqRng::counting(1, 4096)).unwrap();
    let a = born("one");
    let err = seal_pack(
        &Policy::strongest(),
        &a,
        &weak,
        &mut SeqRng::counting(5, 4096),
    )
    .unwrap_err();
    assert!(matches!(err, SealError::Crypto(CryptoError::Refused(_))), "{err:?}");
    assert_eq!(err.code(), "crypto-refused");
}

#[test]
fn a_sealed_path_reads_back_and_odd_paths_do_not() {
    let (public, _) = reader(1);
    let a = born("one");
    let b = born("two");
    let key = public.key_id();
    let path = sealed_path(&a.id, &b.id, &key);
    assert_eq!(
        parse_sealed_path(&path),
        Some((a.id.clone(), b.id.clone(), key))
    );
    let folder = id_text(&a.id);
    let pack = id_text(&b.id);
    let hex = key.to_hex();
    assert_eq!(hex.len(), SEALED_KEY_LEN);
    for odd in [
        String::new(),
        String::from("x.sealed"),
        format!("{folder}/{pack}.sealed"),
        format!("{folder}/{pack}.abcd.sealed"),
        format!("{folder}/{pack}.{}.sealed", hex.to_uppercase()),
        format!("{folder}/{pack}.{hex}.cbor"),
        format!("{folder}/{pack}.{hex}.sealed/extra"),
    ] {
        assert_eq!(parse_sealed_path(&odd), None, "{odd:?}");
    }
}

#[test]
fn a_sealed_file_over_its_bound_is_refused_to_write_and_skipped_to_read() {
    let (public, _) = reader(1);
    let a = born("one");
    let mut file = sealed_for(&a, &public, 100);
    file.bytes = vec![3u8; MAX_SEALED_BYTES + 1];
    let mut st = store();
    let err = st.append_sealed(std::slice::from_ref(&file)).unwrap_err();
    assert!(matches!(err, StoreError::Limit(_)), "{err:?}");

    // Another writer put one into the tree anyway.
    st.append(std::slice::from_ref(&a)).unwrap();
    let shard = file.shard_ref();
    let tip = st.repo.ref_tip(&shard).unwrap();
    st.repo
        .commit_add(
            &shard,
            tip.as_ref(),
            &[],
            &[(file.path(), file.bytes.clone())],
            "a big file",
        )
        .unwrap();
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert!(loaded.sealed.is_empty());
    let codes: Vec<&str> = loaded.skipped.iter().map(|s| s.code).collect();
    assert_eq!(codes, vec!["store-sealed-too-large"]);
}

#[test]
fn sealed_files_travel_with_the_sync() {
    let server = MemServer::new();
    let mut one = ShardStore::new(MemRepo::with_remote(&server));
    let mut two = ShardStore::new(MemRepo::with_remote(&server));
    let (public, secret) = reader(1);
    let a = born("a private issue");
    one.append_sealed(&[sealed_for(&a, &public, 100)]).unwrap();
    one.sync("origin").unwrap();
    two.sync("origin").unwrap();

    let loaded = two.load(&hasher(), &[ShardKind::Issues]).unwrap();
    let opening = open_sealed(&Policy::strongest(), &secret, &loaded.sealed, &hasher());
    assert_eq!(opening.packs, vec![a]);
}

#[test]
fn the_error_codes_are_distinct() {
    let codes: std::collections::BTreeSet<&str> = [
        SealError::Crypto(CryptoError::Rng),
        SealError::TooLarge(1),
    ]
    .iter()
    .map(SealError::code)
    .collect();
    assert_eq!(codes.len(), 2);
    assert!(SealError::TooLarge(7).to_string().contains('7'));
}
