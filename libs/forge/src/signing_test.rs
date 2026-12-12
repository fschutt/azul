use super::*;

use azul_crypto::registry::{SUITE_HYBRID_768, SUITE_STRONG_1024};
use azul_crypto::rng::testing::SeqRng;

use crate::ops::{seal, EntityKind, Op, Pack};
use crate::store::{
    parse_sidecar_path, sidecar_path, ShardKind, MAX_SIDECAR_BYTES, SIDECAR_TAG_LEN,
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
            body: String::new(),
            number: None,
            nonce: text.as_bytes().to_vec(),
            pull: None,
        }],
        source: None,
    };
    seal(pack, &hasher(), None).unwrap()
}

fn keys(seed: u8) -> (VerifyKeys, SigningKeys) {
    sig::sig_keygen(sig::default_suite(false), &mut SeqRng::counting(seed, 4096)).unwrap()
}

/// A policy that may write under the weaker suite 2, for the tests of compatibility.
fn writing_weaker() -> Policy {
    Policy {
        min_strength: 0,
        accept: vec![SUITE_HYBRID_768, SUITE_STRONG_1024],
        kx_required: false,
        ..Policy::strongest()
    }
}

fn signed(sealed: &Sealed, signing: &SigningKeys, rng_seed: u8) -> Sidecar {
    sign_pack(
        &Policy::strongest(),
        signing,
        sealed,
        &hasher(),
        &mut SeqRng::counting(rng_seed, 4096),
    )
    .unwrap()
}

#[test]
fn a_signed_pack_is_verified_after_a_round_trip_through_the_store() {
    let (verify, signing) = keys(1);
    let a = born("the issue");
    let side = signed(&a, &signing, 100);
    let mut st = store();
    st.append(std::slice::from_ref(&a)).unwrap();
    let report = st.append_sidecars(std::slice::from_ref(&side)).unwrap();
    assert_eq!((report.written, report.existing, report.commits), (1, 0, 1));
    st.save_key(&KeyRecord::of("user:mia", &verify, 10), &hasher())
        .unwrap();

    let trust = st.trust(&hasher()).unwrap();
    assert_eq!(trust.key_count(), 2, "Ed25519 and ML-DSA-87");
    assert_eq!(trust.identity_of(&verify.parts[0].key_id()), Some("user:mia"));
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert_eq!(loaded.set.len(), 1);
    assert_eq!(loaded.sidecars.len(), 1);
    assert!(loaded.skipped.is_empty(), "{:?}", loaded.skipped);

    let all = standings(&loaded, &trust.policy(0), &trust);
    assert_eq!(
        all[&a.id],
        Standing::Verified {
            suite: SUITE_STRONG_1024,
            post_quantum: true
        }
    );
    assert_eq!(all[&a.id].code(), "sig-verified");
}

#[test]
fn a_pack_without_a_signature_file_is_unsigned() {
    let a = born("the issue");
    let mut st = store();
    st.append(std::slice::from_ref(&a)).unwrap();
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    let trust = Trust::default();
    let all = standings(&loaded, &trust.policy(0), &trust);
    assert_eq!(all[&a.id], Standing::Unsigned);
    assert_eq!(all[&a.id].code(), "sig-none");
}

#[test]
fn a_signature_of_another_pack_does_not_count() {
    let (verify, signing) = keys(1);
    let a = born("the first");
    let b = born("the second");
    let side = signed(&a, &signing, 100);
    // The same bytes, put beside the other pack.
    let moved = Sidecar::new(
        EntityKind::Issue,
        b.id.clone(),
        b.id.clone(),
        side.bytes.clone(),
        &hasher(),
    )
    .unwrap();
    let trust = Trust::with_keys("user:mia", &verify);
    let verdict = standing(&trust.policy(0), &trust, &b.id, &[&moved]);
    assert_eq!(verdict, Standing::Unverified(Reason::BadSignature));
    assert_eq!(verdict.code(), "sig-unverified-bad-signature");
    let own = standing(&trust.policy(0), &trust, &a.id, &[&side]);
    assert!(matches!(own, Standing::Verified { .. }));
}

#[test]
fn a_key_nobody_vouched_for_is_unverified_and_the_file_is_kept() {
    let (_, signing) = keys(1);
    let a = born("the issue");
    let side = signed(&a, &signing, 100);
    let mut st = store();
    st.append(std::slice::from_ref(&a)).unwrap();
    st.append_sidecars(std::slice::from_ref(&side)).unwrap();
    let trust = st.trust(&hasher()).unwrap();
    assert_eq!(trust.key_count(), 0);
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert_eq!(loaded.sidecars.len(), 1, "kept");
    let all = standings(&loaded, &trust.policy(0), &trust);
    assert_eq!(all[&a.id], Standing::Unverified(Reason::UnknownKey));
}

#[test]
fn a_file_that_is_no_signature_set_is_unverified_not_absent() {
    let a = born("the issue");
    let junk = Sidecar::new(
        EntityKind::Issue,
        a.id.clone(),
        a.id.clone(),
        b"not a signature set".to_vec(),
        &hasher(),
    )
    .unwrap();
    let trust = Trust::default();
    let verdict = standing(&trust.policy(0), &trust, &a.id, &[&junk]);
    assert_eq!(verdict, Standing::Unverified(Reason::NoSignature));
    assert_eq!(verdict.code(), "sig-unverified-none");
}

#[test]
fn a_weaker_suite_counts_only_when_a_rule_lists_it() {
    let (verify, signing) = sig::sig_keygen(SUITE_HYBRID_768, &mut SeqRng::counting(1, 4096)).unwrap();
    let a = born("the issue");
    let set = sig::sign(
        &writing_weaker(),
        &signing,
        DOMAIN,
        &pack_message(&a.id),
        &mut SeqRng::counting(50, 4096),
    )
    .unwrap();
    let side = Sidecar::new(
        EntityKind::Issue,
        a.id.clone(),
        a.id.clone(),
        set.to_bytes(),
        &hasher(),
    )
    .unwrap();
    let mut st = store();
    st.save_key(&KeyRecord::of("user:old", &verify, 5), &hasher())
        .unwrap();

    let trust = st.trust(&hasher()).unwrap();
    assert_eq!(
        standing(&trust.policy(0), &trust, &a.id, &[&side]),
        Standing::Unverified(Reason::NotAccepted),
        "the default accepts the recommended suites only"
    );

    st.save_rule(
        &RuleRecord {
            accept: vec![SUITE_HYBRID_768, SUITE_STRONG_1024],
            set_by: String::from("user:mia"),
            at_ms: 9,
        },
        &hasher(),
    )
    .unwrap();
    let trust = st.trust(&hasher()).unwrap();
    let verdict = standing(&trust.policy(0), &trust, &a.id, &[&side]);
    assert!(
        matches!(verdict, Standing::Verified { suite, .. } if suite == SUITE_HYBRID_768),
        "{verdict:?}"
    );
}

#[test]
fn the_policy_refuses_to_write_under_a_weaker_suite() {
    let (_, signing) = sig::sig_keygen(SUITE_HYBRID_768, &mut SeqRng::counting(1, 4096)).unwrap();
    let a = born("the issue");
    let err = sign_pack(
        &Policy::strongest(),
        &signing,
        &a,
        &hasher(),
        &mut SeqRng::counting(50, 4096),
    )
    .unwrap_err();
    assert!(matches!(err, SignError::Crypto(CryptoError::Refused(_))), "{err:?}");
    assert_eq!(err.code(), "crypto-refused");
}

#[test]
fn a_revoked_key_no_longer_counts_and_a_newer_record_brings_it_back() {
    let (verify, signing) = keys(1);
    let a = born("the issue");
    let side = signed(&a, &signing, 100);
    let mut st = store();
    let record = KeyRecord::of("user:mia", &verify, 10);
    st.save_key(&record, &hasher()).unwrap();
    st.save_key(&record.revoking(20), &hasher()).unwrap();

    let trust = st.trust(&hasher()).unwrap();
    assert_eq!((trust.key_count(), trust.revoked), (0, 1));
    assert_eq!(
        standing(&trust.policy(0), &trust, &a.id, &[&side]),
        Standing::Unverified(Reason::UnknownKey)
    );

    st.save_key(&KeyRecord::of("user:mia", &verify, 30), &hasher())
        .unwrap();
    let trust = st.trust(&hasher()).unwrap();
    assert_eq!((trust.key_count(), trust.revoked), (2, 0));
    assert!(matches!(
        standing(&trust.policy(0), &trust, &a.id, &[&side]),
        Standing::Verified { .. }
    ));
}

#[test]
fn the_newest_rule_wins_and_an_empty_list_means_the_default() {
    let mut st = store();
    let rule = |accept: Vec<SuiteId>, at_ms: u64| RuleRecord {
        accept,
        set_by: String::from("user:mia"),
        at_ms,
    };
    assert!(st.trust(&hasher()).unwrap().rule.is_none());
    st.save_rule(&rule(vec![SUITE_STRONG_1024], 5), &hasher())
        .unwrap();
    st.save_rule(&rule(vec![SUITE_STRONG_1024, SUITE_HYBRID_768], 9), &hasher())
        .unwrap();
    let trust = st.trust(&hasher()).unwrap();
    assert_eq!(trust.rule.as_ref().map(|r| r.at_ms), Some(9));
    assert_eq!(
        trust.policy(0).accept,
        vec![SUITE_STRONG_1024, SUITE_HYBRID_768]
    );

    st.save_rule(&rule(Vec::new(), 12), &hasher()).unwrap();
    let trust = st.trust(&hasher()).unwrap();
    assert_eq!(trust.policy(0).accept, Policy::strongest().accept);
}

#[test]
fn the_records_read_back_and_odd_ones_do_not() {
    let (verify, _) = keys(1);
    let key = KeyRecord::of("user:mia", &verify, 7);
    let bytes = key.to_bytes().unwrap();
    assert_eq!(KeyRecord::from_bytes(&bytes).unwrap(), key);
    assert_eq!(bytes, key.to_bytes().unwrap(), "the same bytes every time");
    assert!(KeyRecord::from_bytes(b"").is_err());

    let rule = RuleRecord {
        accept: vec![SUITE_STRONG_1024],
        set_by: String::from("user:mia"),
        at_ms: 3,
    };
    assert_eq!(
        RuleRecord::from_bytes(&rule.to_bytes().unwrap()).unwrap(),
        rule
    );
    assert!(RuleRecord::from_bytes(&bytes).is_err(), "a key record is no rule");
    let long = RuleRecord {
        accept: vec![SUITE_STRONG_1024; MAX_ACCEPT + 1],
        ..rule
    };
    assert!(matches!(
        long.to_bytes(),
        Err(OpsError::TooLarge { .. })
    ));
}

#[test]
fn a_record_with_a_bundle_that_is_no_key_is_skipped_with_a_reason() {
    let mut st = store();
    let bad = KeyRecord {
        identity: String::from("user:mia"),
        suite: SUITE_STRONG_1024,
        bundle: vec![1, 2, 3],
        revoked: false,
        at_ms: 1,
    };
    st.save_key(&bad, &hasher()).unwrap();
    let trust = st.trust(&hasher()).unwrap();
    assert_eq!(trust.key_count(), 0);
    let codes: Vec<&str> = trust.skipped.iter().map(|s| s.code).collect();
    assert_eq!(codes, vec!["sig-bad-key-bundle"]);
}

#[test]
fn a_sidecar_path_reads_back_and_odd_paths_do_not() {
    let a = born("one");
    let b = born("two");
    let tag = "0123456789abcdef";
    assert_eq!(tag.len(), SIDECAR_TAG_LEN);
    let path = sidecar_path(&a.id, &b.id, tag);
    assert_eq!(
        parse_sidecar_path(&path),
        Some((a.id.clone(), b.id.clone(), tag.to_string()))
    );
    let folder = id_text(&a.id);
    let pack = id_text(&b.id);
    for odd in [
        String::new(),
        String::from("x.sig"),
        String::from("a/b.sig"),
        format!("{folder}/{pack}.sig"),
        format!("{folder}/{pack}.0123.sig"),
        format!("{folder}/{pack}.0123456789ABCDEF.sig"),
        format!("{folder}/{pack}.{tag}.cbor"),
        format!("{folder}/{pack}.{tag}.sig/extra"),
    ] {
        assert_eq!(parse_sidecar_path(&odd), None, "{odd:?}");
    }
}

#[test]
fn the_same_signature_twice_is_one_file_and_two_signatures_are_two() {
    let (_, signing) = keys(1);
    let a = born("the issue");
    let first = signed(&a, &signing, 100);
    let second = signed(&a, &signing, 200);
    assert_ne!(first.tag, second.tag, "the post-quantum part is hedged");
    let mut st = store();
    st.append(std::slice::from_ref(&a)).unwrap();
    let report = st
        .append_sidecars(&[first.clone(), second.clone(), first.clone()])
        .unwrap();
    assert_eq!((report.written, report.commits), (2, 1));
    let again = st.append_sidecars(&[first, second]).unwrap();
    assert_eq!((again.written, again.existing, again.commits), (0, 2, 0));
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert_eq!(loaded.sidecars.len(), 2);
}

#[test]
fn a_stronger_set_beside_a_weaker_one_gives_the_best_standing() {
    let (verify, signing) = keys(1);
    let (weak_verify, weak_signing) =
        sig::sig_keygen(SUITE_HYBRID_768, &mut SeqRng::counting(9, 4096)).unwrap();
    let a = born("the issue");
    let weak = Sidecar::new(
        EntityKind::Issue,
        a.id.clone(),
        a.id.clone(),
        sig::sign(
            &writing_weaker(),
            &weak_signing,
            DOMAIN,
            &pack_message(&a.id),
            &mut SeqRng::counting(60, 4096),
        )
        .unwrap()
        .to_bytes(),
        &hasher(),
    )
    .unwrap();
    let strong = signed(&a, &signing, 100);
    let mut trust = Trust::with_keys("user:mia", &verify);
    for part in &weak_verify.parts {
        trust.add("user:mia", &VerifyKeys {
            suite: weak_verify.suite,
            parts: vec![part.clone()],
        });
    }
    let policy = Policy::strongest().with_accepted(SUITE_HYBRID_768);
    let verdict = standing(&policy, &trust, &a.id, &[&weak, &strong]);
    assert!(
        matches!(verdict, Standing::Verified { suite, .. } if suite == SUITE_STRONG_1024),
        "{verdict:?}"
    );
}

#[test]
fn a_signature_file_whose_name_does_not_match_its_bytes_is_skipped() {
    let (_, signing) = keys(1);
    let a = born("the issue");
    let side = signed(&a, &signing, 100);
    let mut st = store();
    st.append(std::slice::from_ref(&a)).unwrap();
    let name = side.shard_ref();
    let tip = st.repo.ref_tip(&name).unwrap();
    st.repo
        .commit_add(
            &name,
            tip.as_ref(),
            &[],
            &[(
                sidecar_path(&side.entity, &side.pack, "0000000000000000"),
                side.bytes.clone(),
            )],
            "a wrong name",
        )
        .unwrap();
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert!(loaded.sidecars.is_empty());
    let codes: Vec<&str> = loaded.skipped.iter().map(|s| s.code).collect();
    assert_eq!(codes, vec!["store-sidecar-name"]);
    assert_eq!(loaded.set.len(), 1, "the pack itself is read");
}

#[test]
fn a_signature_file_over_its_bound_is_refused_to_write_and_skipped_to_read() {
    let a = born("the issue");
    let too_big = vec![7u8; MAX_SIDECAR_BYTES + 1];
    let err = Sidecar::new(
        EntityKind::Issue,
        a.id.clone(),
        a.id.clone(),
        too_big.clone(),
        &hasher(),
    )
    .unwrap_err();
    assert_eq!(err.code(), "store-limit");

    // Another writer put one into the tree anyway.
    let mut st = store();
    st.append(std::slice::from_ref(&a)).unwrap();
    let shard = ShardKind::of(EntityKind::Issue).ref_name(crate::ops::shard_of(&a.id));
    let tip = st.repo.ref_tip(&shard).unwrap();
    let digest = hasher()
        .digest(crate::algs::SHA384, &too_big)
        .unwrap();
    let tag: String = crate::ops::hex(&digest).chars().take(SIDECAR_TAG_LEN).collect();
    st.repo
        .commit_add(
            &shard,
            tip.as_ref(),
            &[],
            &[(sidecar_path(&a.id, &a.id, &tag), too_big)],
            "a big file",
        )
        .unwrap();
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert!(loaded.sidecars.is_empty());
    let codes: Vec<&str> = loaded.skipped.iter().map(|s| s.code).collect();
    assert_eq!(codes, vec!["store-sidecar-too-large"]);
}

fn client(server: &MemServer) -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::with_remote(server))
}

#[test]
fn signatures_and_keys_travel_with_the_sync() {
    let server = MemServer::new();
    let mut one = client(&server);
    let mut two = client(&server);
    let (verify, signing) = keys(1);
    let a = born("the issue");
    let side = signed(&a, &signing, 100);
    one.append(std::slice::from_ref(&a)).unwrap();
    one.append_sidecars(std::slice::from_ref(&side)).unwrap();
    one.save_key(&KeyRecord::of("user:mia", &verify, 10), &hasher())
        .unwrap();
    one.sync("origin").unwrap();
    two.sync("origin").unwrap();

    let trust = two.trust(&hasher()).unwrap();
    let loaded = two.load(&hasher(), &[ShardKind::Issues]).unwrap();
    let all = standings(&loaded, &trust.policy(0), &trust);
    assert!(matches!(all[&a.id], Standing::Verified { .. }), "{:?}", all[&a.id]);
}

#[test]
fn the_error_codes_and_words_are_distinct() {
    let errors = [
        SignError::NoSigner,
        SignError::Crypto(CryptoError::Rng),
        SignError::Store(StoreError::Moved),
    ];
    let codes: std::collections::BTreeSet<&str> = errors.iter().map(SignError::code).collect();
    assert_eq!(codes.len(), 3);
    assert_eq!(
        SignError::NoSigner.to_string(),
        "this build has no post-quantum signer"
    );
    assert!(can_sign_strong());
}

#[test]
fn every_standing_has_its_own_code() {
    let reasons = [
        Reason::NoSignature,
        Reason::UnknownSuite,
        Reason::NotAccepted,
        Reason::MissingComponent,
        Reason::NoVerifier,
        Reason::TooLarge,
        Reason::UnknownKey,
        Reason::BadSignature,
    ];
    let mut codes: std::collections::BTreeSet<&str> = reasons
        .iter()
        .map(|r| Standing::Unverified(*r).code())
        .collect();
    codes.insert(Standing::Unsigned.code());
    codes.insert(
        Standing::Verified {
            suite: SUITE_STRONG_1024,
            post_quantum: true,
        }
        .code(),
    );
    codes.insert(
        Standing::Verified {
            suite: SuiteId(1),
            post_quantum: false,
        }
        .code(),
    );
    assert_eq!(codes.len(), reasons.len() + 3);
}
