//! The registry, the strength rule, the accept list, and the judgement of signatures: an
//! unknown or unaccepted algorithm is "unverified", never dropped, never trusted.

use super::*;

/// A verifier that accepts one fixed signature text.
struct Fixed {
    alg: AlgId,
    ver: u16,
    good: Vec<u8>,
}

impl Verifier for Fixed {
    fn alg(&self) -> AlgId {
        self.alg
    }
    fn ver(&self) -> u16 {
        self.ver
    }
    fn verify(&self, _key: &KeyRecord, _message: &[u8], signature: &[u8]) -> bool {
        signature == self.good.as_slice()
    }
}

fn key(alg: AlgId, id: &str) -> KeyRecord {
    KeyRecord {
        alg,
        ver: 1,
        key_id: id.to_string(),
        public: vec![1, 2, 3],
    }
}

fn record(alg: AlgId, ver: u16, id: &str, bytes: &[u8]) -> SignatureRecord {
    SignatureRecord {
        alg,
        ver,
        key_id: id.to_string(),
        bytes: bytes.to_vec(),
    }
}

fn keys_for(alg: AlgId) -> impl Fn(&str) -> Option<KeyRecord> {
    move |id| (id == "k1").then(|| key(alg, "k1"))
}

fn verifiers(alg: AlgId) -> Verifiers {
    let mut v = Verifiers::none();
    v.add(Box::new(Fixed {
        alg,
        ver: 1,
        good: b"good".to_vec(),
    }));
    v
}

#[test]
fn ids_are_unique_and_never_zero() {
    let mut ids: Vec<u16> = SIG_ALGS.iter().map(|a| a.id.0).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), SIG_ALGS.len());
    assert!(!ids.contains(&0));
    let mut hashes: Vec<u16> = HASH_ALGS.iter().map(|a| a.id).collect();
    hashes.sort_unstable();
    hashes.dedup();
    assert_eq!(hashes.len(), HASH_ALGS.len());
    assert!(!hashes.contains(&0));
}

#[test]
fn the_registry_holds_the_strongest_sets_and_ed25519_as_compatibility() {
    assert_eq!(sig_alg(ED25519).map(|a| a.strength), Some(Strength::Compatibility));
    assert_eq!(sig_alg(ED25519).map(|a| a.post_quantum), Some(false));
    for id in [ML_DSA_87, SLH_DSA_SHA2_256S, HYBRID_ED25519_ML_DSA_87] {
        assert_eq!(sig_alg(id).map(|a| a.strength), Some(Strength::Strongest));
        assert_eq!(sig_alg(id).map(|a| a.post_quantum), Some(true));
    }
    // No weaker parameter set is registered: nothing named 44, 65, 128 or 192.
    for info in &SIG_ALGS {
        for weak in ["-44", "-65", "128", "192"] {
            assert!(!info.name.contains(weak), "{} is a weaker set", info.name);
        }
    }
    assert_eq!(sig_alg(AlgId(9999)), None);
}

#[test]
fn the_default_hash_is_the_strongest_and_has_the_right_length() {
    let hash = default_hash();
    assert_eq!(hash.id, SHA512);
    assert_eq!(hash.strength, Strength::Strongest);
    assert_eq!(hash.digest_len, 64);
    assert_eq!(hash_alg(SHA256).map(|h| h.digest_len), Some(32));
}

#[test]
fn a_hash_id_knows_its_length_and_carries_an_unknown_one() {
    assert!(HashId { alg: SHA256, digest: vec![0; 32] }.well_formed());
    assert!(!HashId { alg: SHA256, digest: vec![0; 31] }.well_formed());
    assert!(HashId { alg: SHA512, digest: vec![0; 64] }.well_formed());
    // An algorithm this build does not know is carried, not judged.
    assert!(HashId { alg: 77, digest: vec![0; 5] }.well_formed());
}

#[test]
fn a_new_policy_accepts_the_strongest_only() {
    let accept = AcceptList::strongest();
    assert!(accept.accepts(ML_DSA_87, 1));
    assert!(accept.accepts(SLH_DSA_SHA2_256S, 1));
    assert!(accept.accepts(HYBRID_ED25519_ML_DSA_87, 1));
    assert!(!accept.accepts(ED25519, 1));
    // A compatibility entry is a choice of the policy's owner.
    let with = accept.with_compatibility(ED25519, 1);
    assert!(with.accepts(ED25519, 1));
    // Adding it twice does not duplicate it.
    let twice = with.clone().with_compatibility(ED25519, 1);
    assert_eq!(twice.entries.len(), with.entries.len());
    // A version is part of the entry.
    assert!(!with.accepts(ML_DSA_87, 2));
}

#[test]
fn a_verified_signature_reports_its_strength() {
    let accept = AcceptList::strongest();
    let sigs = [record(ML_DSA_87, 1, "k1", b"good")];
    let verdict = judge(&sigs, &keys_for(ML_DSA_87), &accept, &verifiers(ML_DSA_87), b"m");
    assert_eq!(verdict, Verdict::Verified(Strength::Strongest));
}

#[test]
fn ed25519_is_unverified_until_the_policy_accepts_it() {
    let sigs = [record(ED25519, 1, "k1", b"good")];
    let strict = AcceptList::strongest();
    let verdict = judge(&sigs, &keys_for(ED25519), &strict, &verifiers(ED25519), b"m");
    assert_eq!(verdict, Verdict::Unverified(Unverified::NotAccepted));
    let lenient = AcceptList::strongest().with_compatibility(ED25519, 1);
    let verdict = judge(&sigs, &keys_for(ED25519), &lenient, &verifiers(ED25519), b"m");
    assert_eq!(verdict, Verdict::Verified(Strength::Compatibility));
}

#[test]
fn an_unknown_algorithm_is_unverified_not_dropped() {
    let accept = AcceptList::strongest();
    let sigs = [record(AlgId(4242), 1, "k1", b"good")];
    let verdict = judge(&sigs, &keys_for(ED25519), &accept, &Verifiers::none(), b"m");
    assert_eq!(verdict, Verdict::Unverified(Unverified::UnknownAlgorithm));
    // The record is still there: judging does not consume or filter it.
    assert_eq!(sigs.len(), 1);
}

#[test]
fn accepted_but_not_implemented_says_so() {
    let accept = AcceptList::strongest();
    let sigs = [record(ML_DSA_87, 1, "k1", b"good")];
    let verdict = judge(&sigs, &keys_for(ML_DSA_87), &accept, &Verifiers::none(), b"m");
    assert_eq!(verdict, Verdict::Unverified(Unverified::NoVerifier));
}

#[test]
fn a_bad_signature_and_a_missing_key_are_told_apart() {
    let accept = AcceptList::strongest();
    let bad = [record(ML_DSA_87, 1, "k1", b"forged")];
    assert_eq!(
        judge(&bad, &keys_for(ML_DSA_87), &accept, &verifiers(ML_DSA_87), b"m"),
        Verdict::Unverified(Unverified::BadSignature)
    );
    let lost = [record(ML_DSA_87, 1, "k-unknown", b"good")];
    assert_eq!(
        judge(&lost, &keys_for(ML_DSA_87), &accept, &verifiers(ML_DSA_87), b"m"),
        Verdict::Unverified(Unverified::UnknownKey)
    );
    // A key of another algorithm than the record's does not count.
    let crossed = [record(ML_DSA_87, 1, "k1", b"good")];
    assert_eq!(
        judge(&crossed, &keys_for(SLH_DSA_SHA2_256S), &accept, &verifiers(ML_DSA_87), b"m"),
        Verdict::Unverified(Unverified::UnknownKey)
    );
}

#[test]
fn no_signature_is_its_own_verdict() {
    let verdict = judge(&[], &keys_for(ED25519), &AcceptList::strongest(), &Verifiers::none(), b"m");
    assert_eq!(verdict, Verdict::Unverified(Unverified::NoSignature));
}

#[test]
fn a_second_signature_added_later_lifts_the_verdict() {
    // History is not rewritten: the Ed25519 sidecar stays, an ML-DSA one is added beside it.
    let accept = AcceptList::strongest().with_compatibility(ED25519, 1);
    let mut v = Verifiers::none();
    v.add(Box::new(Fixed { alg: ED25519, ver: 1, good: b"good".to_vec() }));
    v.add(Box::new(Fixed { alg: ML_DSA_87, ver: 1, good: b"pq".to_vec() }));
    let keys = |id: &str| match id {
        "k1" => Some(key(ED25519, "k1")),
        "k2" => Some(key(ML_DSA_87, "k2")),
        _ => None,
    };
    let mut sigs = vec![record(ED25519, 1, "k1", b"good")];
    assert_eq!(judge(&sigs, &keys, &accept, &v, b"m"), Verdict::Verified(Strength::Compatibility));
    sigs.push(record(ML_DSA_87, 1, "k2", b"pq"));
    assert_eq!(judge(&sigs, &keys, &accept, &v, b"m"), Verdict::Verified(Strength::Strongest));
}

#[test]
fn a_new_signature_uses_the_strongest_algorithm_the_build_has() {
    assert_eq!(default_sig_alg(&[]), None);
    assert_eq!(default_sig_alg(&[ED25519]).map(|a| a.id), Some(ED25519));
    assert_eq!(
        default_sig_alg(&[ED25519, ML_DSA_87]).map(|a| a.id),
        Some(ML_DSA_87)
    );
}

#[test]
fn records_round_trip_through_json_with_their_ids() {
    let sig = record(ML_DSA_87, 1, "k1", b"x");
    let json = serde_json::to_string(&sig).unwrap_or_default();
    assert!(json.contains("\"alg\":2"), "{json}");
    assert!(json.contains("\"ver\":1"), "{json}");
    let back: Result<SignatureRecord, _> = serde_json::from_str(&json);
    assert_eq!(back.ok(), Some(sig));
}
