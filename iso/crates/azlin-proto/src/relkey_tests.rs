use super::*;

const MESSAGE: &[u8] = b"azlin-image-v1\nthe manifest";

#[test]
fn a_signature_holds_for_its_key_and_its_message_only() {
    let (key, public) = fixture(Purpose::Release, 1);
    let (_, other) = fixture(Purpose::Release, 2);
    let sig = key.sign(MESSAGE);
    assert!(verify(&public, MESSAGE, &sig).is_ok());
    assert!(verify(&public, b"azlin-image-v1\nanother", &sig).is_err());
    assert!(verify(&other, MESSAGE, &sig).is_err());
    assert!(verify_by_id(
        &[other.clone(), public.clone()],
        &key.key_id(),
        MESSAGE,
        &sig
    )
    .is_ok());
    assert!(verify_by_id(&[other], &key.key_id(), MESSAGE, &sig).is_err());
    assert_eq!(key_id(&public), key.key_id());
    assert_eq!(key.key_id().len(), 32);
}

#[test]
fn both_algorithms_must_hold() {
    let (key, public) = fixture(Purpose::Release, 1);
    let bytes = crate::b64_decode(&key.sign(MESSAGE)).unwrap();
    let set = SigSet::from_bytes(&bytes, &Policy::strongest().limits).unwrap();
    assert_eq!(set.records.len(), 2, "Ed25519 and ML-DSA-87");
    for broken in 0..2 {
        let mut one = set.clone();
        one.records[broken].bytes[10] ^= 1;
        assert!(
            verify(&public, MESSAGE, &crate::b64(&one.to_bytes())).is_err(),
            "record {broken} is wrong"
        );
        let mut one = set.clone();
        one.records.remove(broken);
        assert!(
            verify(&public, MESSAGE, &crate::b64(&one.to_bytes())).is_err(),
            "record {broken} is missing"
        );
    }
}

/// A signature under a weaker suite by the same Ed25519 key is refused, although it verifies.
#[test]
fn a_set_of_another_suite_is_refused() {
    let (key, public) = fixture(Purpose::Release, 1);
    let mut set = SigSet::from_bytes(
        &crate::b64_decode(&key.sign(MESSAGE)).unwrap(),
        &Policy::strongest().limits,
    )
    .unwrap();
    set.suite = azul_crypto::registry::SUITE_HYBRID_768;
    assert!(matches!(
        verify(&public, MESSAGE, &crate::b64(&set.to_bytes())),
        Err(KeyError::Signature)
    ));
}

/// The same seed gives keys that have nothing in common for the two purposes, and neither's
/// signature is taken for the other's.
#[test]
fn a_test_key_is_never_a_release_key() {
    let (release, release_public) = fixture(Purpose::Release, 7);
    let (test, test_public) = fixture(Purpose::Test, 7);
    let bytes = |public: &str| parse_public(public).unwrap().1.to_bytes();
    let (a, b) = (bytes(&release_public), bytes(&test_public));
    assert_ne!(a[..32], b[..32], "the Ed25519 halves");
    assert_ne!(a[32..], b[32..], "the ML-DSA halves");
    assert!(is_release_key(&release_public) && !is_release_key(&test_public));
    assert!(is_test_id(&test.key_id()) && !is_test_id(&release.key_id()));
    // the test key's own bytes, written as a release key: the domain of the signature differs
    let dressed = test_public.replace("azlin-test-key-1:", "azlin-release-key-1:");
    assert!(is_release_key(&dressed));
    assert!(verify(&dressed, MESSAGE, &test.sign(MESSAGE)).is_err());
    assert_eq!(
        release_only(vec![
            test_public,
            release_public.clone(),
            "nonsense".into(),
            String::new()
        ]),
        vec![release_public]
    );
}

#[test]
fn a_list_for_a_trial_has_test_keys_and_no_other_ones() {
    let ((_, release), (_, one), (_, two)) = (
        fixture(Purpose::Release, 1),
        fixture(Purpose::Test, 1),
        fixture(Purpose::Test, 2),
    );
    for good in [one.clone(), format!("{one},{two}")] {
        assert!(names_only_test_keys(&good), "{good}");
    }
    for bad in [
        String::new(),
        release.clone(),
        format!("{one},{release}"),
        format!("{release},{one}"),
        format!("{one},"),
        format!(",{one}"),
        format!("{one},,{two}"),
        format!(" {one}"),
        "azlin-test-key-1".into(),
        "nonsense".into(),
    ] {
        assert!(!names_only_test_keys(&bad), "{bad}");
    }
}

#[test]
fn what_is_no_key_has_no_usable_id() {
    let ed25519 = crate::b64(&[5u8; 32]);
    for text in [
        "",
        "nonsense",
        ed25519.as_str(),
        "azlin-release-key-1:",
        "azlin-release-key-1:AAAA",
        "azlin-release-key-1:!",
    ] {
        assert!(parse_public(text).is_err(), "{text:?}");
        assert_eq!(key_id(text), "unreadable");
        assert!(verify(text, MESSAGE, "AAAA").is_err());
    }
    let (_, public) = fixture(Purpose::Release, 1);
    for sig in ["", "!", "AAAA"] {
        assert!(verify(&public, MESSAGE, sig).is_err(), "{sig:?}");
    }
    assert!(verify_by_id(&["nonsense".into()], "unreadable", MESSAGE, "AAAA").is_err());
}

#[test]
fn a_key_prints_no_secret() {
    let (key, _) = fixture(Purpose::Release, 7);
    let text = format!("{key:?}");
    assert!(text.contains(&key.key_id()) && text.len() < 80, "{text}");
}

/// The size a stored signature line has: what the files and requests that carry one must take.
#[test]
fn the_size_of_a_signature_is_known() {
    let (key, public) = fixture(Purpose::Release, 1);
    assert_eq!(key.sign(MESSAGE).len(), 6356);
    assert_eq!(public.len(), "azlin-release-key-1:".len() + 3500);
    let image = crate::image::sign_image(&key, b"a manifest");
    let permission = crate::release::sign_downgrade(&key, "v100.200.300");
    for line in [image, permission] {
        assert!((line.len() as u64) < LINE_MAX, "{}", line.len());
    }
}
