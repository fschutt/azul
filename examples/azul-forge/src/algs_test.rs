//! The registry (numbers of the crypto audit), the suites, the strength rule, the accept list, and
//! the judgement of signature sets: an unknown or unaccepted part is "unverified", never dropped,
//! never trusted; a component cannot be stripped and replayed under a weaker suite.

use super::*;

/// A verifier whose "signature" is good when it equals the exact bytes it is asked to check
/// (so a signature made for one preimage fails for any other).
struct Echo {
    alg: AlgId,
}

impl Verifier for Echo {
    fn alg(&self) -> AlgId {
        self.alg
    }
    fn ver(&self) -> u16 {
        1
    }
    fn verify(&self, _key: &KeyRecord, message: &[u8], signature: &[u8]) -> bool {
        signature == message
    }
}

const DOMAIN: &str = "azlin-ops/test";

fn echo_all(algs: &[AlgId]) -> Verifiers {
    let mut v = Verifiers::none();
    for alg in algs {
        v.add(Box::new(Echo { alg: *alg }));
    }
    v
}

/// The key table: `k-<alg>` is a key of algorithm `<alg>`.
fn keys(id: &str) -> Option<KeyRecord> {
    let alg: u16 = id.strip_prefix("k-")?.parse().ok()?;
    Some(KeyRecord {
        alg: AlgId(alg),
        ver: 1,
        key_id: id.to_string(),
        public: vec![7; 40],
    })
}

fn key_id(alg: AlgId) -> String {
    format!("k-{}", alg.0)
}

/// A set that signs `message` under `suite_id` the way a signer would: every component over the
/// same preimage.
fn signed(suite_id: u16, message: &[u8]) -> SigSet {
    let info = suite(suite_id).expect("suite exists");
    let ids: Vec<String> = info.components.iter().map(|c| key_id(c.alg)).collect();
    let parts: Vec<(Component, &str)> = info
        .components
        .iter()
        .zip(ids.iter())
        .map(|(c, id)| (*c, id.as_str()))
        .collect();
    let bytes = preimage(DOMAIN, suite_id, &parts, message);
    SigSet {
        suite: suite_id,
        records: info
            .components
            .iter()
            .map(|c| SignatureRecord {
                alg: c.alg,
                ver: c.ver,
                key_id: key_id(c.alg),
                bytes: bytes.clone(),
            })
            .collect(),
    }
}

fn judge_with(set: &SigSet, accept: &AcceptList, verifiers: &Verifiers) -> Verdict {
    judge(set, DOMAIN, b"m", &keys, accept, verifiers)
}

#[test]
fn the_numbers_are_the_ones_of_the_crypto_audit() {
    assert_eq!(
        [ED25519.0, ML_DSA_65.0, ML_DSA_87.0, SLH_DSA_SHAKE_256S.0],
        [1, 2, 3, 4]
    );
    assert_eq!(
        [SHA256.0, SHA384.0, SHA512.0, SHA3_512.0, BLAKE3_256.0],
        [32, 33, 34, 35, 36]
    );
    // Signatures live below 16, hashes in 32 to 47: the ranges of the audit's flat registry.
    assert!(SIG_ALGS.iter().all(|a| (1..16).contains(&a.id.0)));
    assert!(HASH_ALGS.iter().all(|a| (32..48).contains(&a.id.0)));
    assert_eq!(SUITE_STRONG_1024, 3);
}

#[test]
fn ids_are_unique_and_never_zero() {
    let mut ids: Vec<u16> = SIG_ALGS.iter().map(|a| a.id.0).collect();
    ids.extend(HASH_ALGS.iter().map(|a| a.id.0));
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);
    assert!(!ids.contains(&0));
    let mut suites: Vec<u16> = SUITES.iter().map(|s| s.id).collect();
    suites.sort_unstable();
    suites.dedup();
    assert_eq!(suites.len(), SUITES.len());
    assert!(!suites.contains(&0));
}

#[test]
fn every_suite_component_is_a_registered_signature_algorithm() {
    for info in &SUITES {
        assert!(!info.components.is_empty(), "{}", info.name);
        for c in info.components {
            assert!(sig_alg(c.alg).is_some(), "{} names {:?}", info.name, c.alg);
        }
    }
    assert_eq!(sig_alg(AlgId(9999)), None);
    // A hash id is not a signature algorithm.
    assert_eq!(sig_alg(SHA384), None);
}

#[test]
fn the_recommended_suite_is_the_strongest_pair() {
    let info = suite(SUITE_STRONG_1024).expect("suite 3");
    assert_eq!(info.status, SuiteStatus::Recommended);
    assert_eq!(
        info.components,
        &[Component::new(ED25519, 1), Component::new(ML_DSA_87, 1)]
    );
    assert!(info.post_quantum());
    // The roots add the hash-based signature.
    let root = suite(4).expect("suite 4");
    assert!(root.root_only);
    assert!(root.components.contains(&Component::new(SLH_DSA_SHAKE_256S, 1)));
    // The weaker ML-DSA set sits only in the compatibility suite, flagged as such.
    assert_eq!(sig_alg(ML_DSA_65).map(|a| a.strength), Some(Strength::Compatibility));
    for info in SUITES.iter().filter(|s| s.status == SuiteStatus::Recommended) {
        assert!(!info.components.iter().any(|c| c.alg == ML_DSA_65), "{}", info.name);
    }
    // Suite 1 is classical only and is never produced.
    let old = suite(1).expect("suite 1");
    assert!(!old.post_quantum());
    assert_eq!(old.status, SuiteStatus::Deprecated);
}

#[test]
fn the_default_hash_is_sha384() {
    assert_eq!(HASH_ALGS[DEFAULT_HASH_INDEX].id, SHA384);
    let hash = default_hash();
    assert_eq!(hash.id, SHA384);
    assert_eq!(hash.strength, Strength::Strongest);
    assert_eq!(hash.digest_len, 48);
    assert!(hash.for_ids);
}

#[test]
fn old_and_keyed_hashes_stay_readable_but_are_not_for_new_ids() {
    for id in [SHA256, BLAKE3_256] {
        let info = hash_alg(id).expect("registered");
        assert_eq!(info.digest_len, 32);
        assert!(!info.for_ids);
        assert_eq!(info.strength, Strength::Compatibility);
    }
    assert!(!HashId { alg: SHA256, digest: vec![0; 32] }.is_for_new_ids());
    assert!(HashId { alg: SHA384, digest: vec![0; 48] }.is_for_new_ids());
    assert!(HashId { alg: SHA3_512, digest: vec![0; 64] }.is_for_new_ids());
    // An unknown algorithm is not for new ids.
    assert!(!HashId { alg: AlgId(77), digest: vec![0; 5] }.is_for_new_ids());
}

#[test]
fn a_hash_id_knows_its_length_and_carries_an_unknown_one() {
    assert!(HashId { alg: SHA256, digest: vec![0; 32] }.well_formed());
    assert!(!HashId { alg: SHA256, digest: vec![0; 31] }.well_formed());
    assert!(HashId { alg: SHA384, digest: vec![0; 48] }.well_formed());
    assert!(!HashId { alg: SHA384, digest: vec![0; 32] }.well_formed());
    // An algorithm this build does not know is carried, not judged; only the cap applies.
    assert!(HashId { alg: AlgId(77), digest: vec![0; 5] }.well_formed());
    assert!(!HashId { alg: AlgId(77), digest: vec![0; MAX_DIGEST_BYTES + 1] }.well_formed());
}

#[test]
fn records_have_no_fixed_size_and_round_trip_through_json() {
    // The biggest known: an SLH-DSA-SHAKE-256s signature and an ML-DSA-87 key.
    let sig = SignatureRecord {
        alg: SLH_DSA_SHAKE_256S,
        ver: 1,
        key_id: "00112233445566778899aabbccddeeff".to_string(),
        bytes: vec![9; 29_792],
    };
    let key = KeyRecord {
        alg: ML_DSA_87,
        ver: 1,
        key_id: "ffeeddccbbaa99887766554433221100".to_string(),
        public: vec![5; 2_592],
    };
    assert!(sig.bytes.len() <= MAX_SIGNATURE_BYTES);
    assert!(key.public.len() <= MAX_KEY_BYTES);
    let json = serde_json::to_string(&sig).unwrap_or_default();
    assert!(json.contains("\"alg\":4"), "{}", &json[..40.min(json.len())]);
    assert!(json.contains("\"ver\":1"));
    let back: Result<SignatureRecord, _> = serde_json::from_str(&json);
    assert_eq!(back.ok(), Some(sig));
    let json = serde_json::to_string(&key).unwrap_or_default();
    let back: Result<KeyRecord, _> = serde_json::from_str(&json);
    assert_eq!(back.ok(), Some(key));
}

#[test]
fn a_new_policy_accepts_the_recommended_suites_only() {
    let accept = AcceptList::strongest();
    assert!(accept.accepts(3));
    assert!(accept.accepts(4));
    assert!(!accept.accepts(1));
    assert!(!accept.accepts(2));
    // A compatibility entry is a choice of the policy's owner, and adding it twice is one entry.
    let with = accept.clone().with_compatibility(2);
    assert!(with.accepts(2));
    assert_eq!(with.clone().with_compatibility(2).suites.len(), with.suites.len());
    // An unknown suite is not added.
    assert_eq!(accept.clone().with_compatibility(999), accept);
}

#[test]
fn a_verified_set_reports_its_suite_and_that_it_is_post_quantum() {
    let accept = AcceptList::strongest();
    let set = signed(3, b"m");
    let v = echo_all(&[ED25519, ML_DSA_87]);
    assert_eq!(
        judge_with(&set, &accept, &v),
        Verdict::Verified(Verified { suite: 3, level: 3, post_quantum: true })
    );
}

#[test]
fn ed25519_alone_is_not_accepted_until_the_policy_names_the_old_suite() {
    let set = signed(1, b"m");
    let v = echo_all(&[ED25519]);
    let strict = AcceptList::strongest();
    assert_eq!(
        judge_with(&set, &strict, &v),
        Verdict::Unverified(Failure { reason: Reason::NotAccepted, unchecked: vec![], failed: vec![] })
    );
    // With the owner's choice it verifies, and it says "classical only".
    let lenient = strict.with_compatibility(1);
    assert_eq!(
        judge_with(&set, &lenient, &v),
        Verdict::Verified(Verified { suite: 1, level: 1, post_quantum: false })
    );
}

#[test]
fn a_missing_component_is_unchecked_and_the_set_is_kept() {
    let mut set = signed(3, b"m");
    set.records.retain(|r| r.alg == ED25519);
    let verdict = judge_with(&set, &AcceptList::strongest(), &echo_all(&[ED25519, ML_DSA_87]));
    assert_eq!(
        verdict,
        Verdict::Unverified(Failure {
            reason: Reason::MissingComponent,
            unchecked: vec![ML_DSA_87],
            failed: vec![]
        })
    );
    assert_eq!(set.records.len(), 1, "judging does not consume the records");
}

#[test]
fn a_component_this_build_cannot_check_is_unchecked_not_failed() {
    // The classical half is implemented, the post-quantum half is not (yet).
    let set = signed(3, b"m");
    let verdict = judge_with(&set, &AcceptList::strongest(), &echo_all(&[ED25519]));
    assert_eq!(
        verdict,
        Verdict::Unverified(Failure {
            reason: Reason::NoVerifier,
            unchecked: vec![ML_DSA_87],
            failed: vec![]
        })
    );
    // No verifier at all.
    let none = judge_with(&set, &AcceptList::strongest(), &Verifiers::none());
    assert!(matches!(none, Verdict::Unverified(f) if f.reason == Reason::NoVerifier && f.unchecked.len() == 2));
}

#[test]
fn a_bad_signature_and_a_missing_key_are_told_apart() {
    let accept = AcceptList::strongest();
    let v = echo_all(&[ED25519, ML_DSA_87]);
    let mut bad = signed(3, b"m");
    bad.records[1].bytes[0] ^= 1;
    assert_eq!(
        judge_with(&bad, &accept, &v),
        Verdict::Unverified(Failure { reason: Reason::BadSignature, unchecked: vec![], failed: vec![ML_DSA_87] })
    );
    // A key table without the Ed25519 key.
    let no_ed = |id: &str| if id == "k-1" { None } else { keys(id) };
    let lost = signed(3, b"m");
    assert!(matches!(
        judge(&lost, DOMAIN, b"m", &no_ed, &accept, &v),
        Verdict::Unverified(f) if f.reason == Reason::UnknownKey && f.failed == vec![ED25519]
    ));
    // A key of another algorithm than the record's does not count.
    let crossed_keys = |id: &str| {
        if id == "k-3" {
            Some(KeyRecord { alg: ED25519, ver: 1, key_id: id.to_string(), public: vec![1] })
        } else {
            keys(id)
        }
    };
    let crossed = signed(3, b"m");
    assert!(matches!(
        judge(&crossed, DOMAIN, b"m", &crossed_keys, &accept, &v),
        Verdict::Unverified(f) if f.reason == Reason::UnknownKey && f.failed == vec![ML_DSA_87]
    ));
}

#[test]
fn a_signed_message_must_be_the_one_judged() {
    let set = signed(3, b"one");
    let v = echo_all(&[ED25519, ML_DSA_87]);
    let verdict = judge(&set, DOMAIN, b"two", &keys, &AcceptList::strongest(), &v);
    assert!(matches!(verdict, Verdict::Unverified(f) if f.reason == Reason::BadSignature));
    // The domain separates uses of the same key.
    let verdict = judge(&set, "azlin-ops/other", b"one", &keys, &AcceptList::strongest(), &v);
    assert!(matches!(verdict, Verdict::Unverified(f) if f.reason == Reason::BadSignature));
}

#[test]
fn a_component_cannot_be_moved_under_a_weaker_or_stronger_suite() {
    // Strip: the Ed25519 record of a suite-1 set, claimed as the classical half of suite 3 with a
    // forged ML-DSA record that copies the same bytes.
    let old = signed(1, b"m");
    let replay = SigSet {
        suite: 3,
        records: vec![
            old.records[0].clone(),
            SignatureRecord {
                alg: ML_DSA_87,
                ver: 1,
                key_id: key_id(ML_DSA_87),
                bytes: old.records[0].bytes.clone(),
            },
        ],
    };
    let v = echo_all(&[ED25519, ML_DSA_87]);
    let verdict = judge_with(&replay, &AcceptList::strongest().with_compatibility(1), &v);
    assert!(matches!(verdict, Verdict::Unverified(f) if f.reason == Reason::BadSignature));
    // The preimages of the two suites differ, and so do the ones with another key id.
    let p1 = preimage(DOMAIN, 1, &[(Component::new(ED25519, 1), "a")], b"m");
    let p3 = preimage(DOMAIN, 3, &[(Component::new(ED25519, 1), "a")], b"m");
    let other_key = preimage(DOMAIN, 1, &[(Component::new(ED25519, 1), "b")], b"m");
    assert_ne!(p1, p3);
    assert_ne!(p1, other_key);
    // Length prefixes keep "ab" + "c" apart from "a" + "bc".
    let a = preimage("ab", 1, &[(Component::new(ED25519, 1), "c")], b"m");
    let b = preimage("a", 1, &[(Component::new(ED25519, 1), "bc")], b"m");
    assert_ne!(a, b);
}

#[test]
fn a_record_beyond_the_suite_is_carried_and_changes_nothing() {
    let mut set = signed(3, b"m");
    set.records.push(SignatureRecord {
        alg: AlgId(4242),
        ver: 7,
        key_id: "later".to_string(),
        bytes: vec![1, 2, 3],
    });
    let v = echo_all(&[ED25519, ML_DSA_87]);
    assert!(matches!(judge_with(&set, &AcceptList::strongest(), &v), Verdict::Verified(_)));
    assert_eq!(set.records.len(), 3);
}

#[test]
fn an_unknown_suite_and_no_signature_have_their_own_reasons() {
    let v = echo_all(&[ED25519, ML_DSA_87]);
    let mut set = signed(3, b"m");
    set.suite = 999;
    assert!(matches!(
        judge_with(&set, &AcceptList::strongest(), &v),
        Verdict::Unverified(f) if f.reason == Reason::UnknownSuite
    ));
    let empty = SigSet { suite: 3, records: vec![] };
    assert!(matches!(
        judge_with(&empty, &AcceptList::strongest(), &v),
        Verdict::Unverified(f) if f.reason == Reason::NoSignature
    ));
}

#[test]
fn an_oversize_signature_is_too_large_not_a_crash() {
    let mut set = signed(3, b"m");
    set.records[1].bytes = vec![0; MAX_SIGNATURE_BYTES + 1];
    let v = echo_all(&[ED25519, ML_DSA_87]);
    assert!(matches!(
        judge_with(&set, &AcceptList::strongest(), &v),
        Verdict::Unverified(f) if f.reason == Reason::TooLarge && f.failed == vec![ML_DSA_87]
    ));
    let mut long_id = signed(3, b"m");
    long_id.records[0].key_id = "k".repeat(MAX_KEY_ID_LEN + 1);
    assert!(matches!(
        judge_with(&long_id, &AcceptList::strongest(), &v),
        Verdict::Unverified(f) if f.failed.contains(&ED25519)
    ));
}

#[test]
fn a_stronger_set_added_later_lifts_the_verdict_and_the_old_one_stays() {
    // History is not rewritten: the suite-1 set stays, a suite-3 set is added beside it.
    let accept = AcceptList::strongest().with_compatibility(1);
    let v = echo_all(&[ED25519, ML_DSA_87]);
    let mut sets = vec![signed(1, b"m")];
    assert_eq!(
        judge_all(&sets, DOMAIN, b"m", &keys, &accept, &v),
        Verdict::Verified(Verified { suite: 1, level: 1, post_quantum: false })
    );
    sets.push(signed(3, b"m"));
    assert_eq!(
        judge_all(&sets, DOMAIN, b"m", &keys, &accept, &v),
        Verdict::Verified(Verified { suite: 3, level: 3, post_quantum: true })
    );
    assert_eq!(sets.len(), 2);
    // A weak set that fails beside a good one never lowers the result.
    sets[0].records[0].bytes[0] ^= 1;
    assert!(matches!(
        judge_all(&sets, DOMAIN, b"m", &keys, &accept, &v),
        Verdict::Verified(Verified { suite: 3, .. })
    ));
    // No sets at all.
    assert!(matches!(
        judge_all(&[], DOMAIN, b"m", &keys, &accept, &v),
        Verdict::Unverified(f) if f.reason == Reason::NoSignature
    ));
}

#[test]
fn a_new_signature_uses_the_strongest_suite_the_build_has_and_never_a_classical_one() {
    let all = [
        Component::new(ED25519, 1),
        Component::new(ML_DSA_87, 1),
        Component::new(SLH_DSA_SHAKE_256S, 1),
    ];
    // Nothing post-quantum implemented: no signature is produced, and the caller says why.
    assert_eq!(default_suite(&[], false), None);
    assert_eq!(default_suite(&[Component::new(ED25519, 1)], false), None);
    assert_eq!(
        default_suite(&[Component::new(ED25519, 1), Component::new(ML_DSA_65, 1)], false),
        None,
        "the weaker ML-DSA set is not produced by default"
    );
    assert_eq!(default_suite(&all[..2], false).map(|s| s.id), Some(3));
    // The root suite only for a root.
    assert_eq!(default_suite(&all, false).map(|s| s.id), Some(3));
    assert_eq!(default_suite(&all, true).map(|s| s.id), Some(4));
}

#[test]
fn the_verifiers_list_what_the_build_can_check() {
    let v = echo_all(&[ED25519, ML_DSA_87]);
    assert_eq!(
        v.implemented(),
        vec![Component::new(ED25519, 1), Component::new(ML_DSA_87, 1)]
    );
    assert_eq!(default_suite(&v.implemented(), false).map(|s| s.id), Some(3));
}
