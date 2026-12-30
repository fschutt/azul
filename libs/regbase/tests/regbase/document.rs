//! The keys and the signature sets of the registry's documents (`azlin_regbase::document`): a set has
//! exactly one signature for each algorithm of its suite, and a key is named by a hash of all of it.

use azlin_regbase::sign::REFRESH_V2;
use azlin_regbase::{
    bundle_lens, document_verifier, new_key_suite, signing_input, BoundError, DocumentKey, Domain,
    KeyFault, SetError, SignatureSet, SignerPublic, SuiteId,
};
use azul_crypto::registry::{SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::sig::sigset_len;

use crate::common::{hex, records, signing_key, Counting, Failing};

const DOMAIN: Domain = REFRESH_V2;

fn signed(key: &DocumentKey, message: &[u8]) -> SignatureSet {
    key.sign(&DOMAIN, message, &mut Counting(90)).unwrap()
}

fn holds(public: &SignerPublic, message: &[u8], set: &SignatureSet) -> bool {
    public
        .check(&document_verifier(), &signing_input(&DOMAIN, message), set)
        .is_ok()
}

/// New keys are of suite 3: Ed25519 and ML-DSA-87 together. A stronger suite changes this test and no
/// other line of the registry.
#[test]
fn a_new_key_is_of_suite_3_and_signs_with_both_algorithms() {
    assert_eq!(new_key_suite(), SUITE_STRONG_1024);
    let key = signing_key(1);
    assert_eq!(key.public().suite(), SUITE_STRONG_1024);
    assert_eq!(key.public().keys().len(), 2624);
    let set = signed(&key, b"a document");
    assert_eq!(set.as_bytes().len(), sigset_len(SUITE_STRONG_1024).unwrap());
    let set = records(set.as_bytes());
    let lens: Vec<usize> = set.records.iter().map(|r| r.bytes.len()).collect();
    assert_eq!(lens, [64, 4627], "Ed25519, then ML-DSA-87");
}

#[test]
fn a_signature_holds_for_its_key_and_its_message_only() {
    let (key, other) = (signing_key(1), signing_key(2));
    let set = signed(&key, b"a document");
    assert!(holds(key.public(), b"a document", &set));
    assert!(!holds(key.public(), b"another document", &set));
    assert!(!holds(other.public(), b"a document", &set));
    let another_domain = signing_input(&Domain::new("azlin-other-v1"), b"a document");
    assert!(key
        .public()
        .check(&document_verifier(), &another_domain, &set)
        .is_err());
}

/// Half a signature is no signature: a set with the Ed25519 signature alone, or with the ML-DSA one
/// alone, is refused when it is read, and the caller is told what is missing.
#[test]
fn a_document_with_one_signature_of_two_is_refused() {
    let set = signed(&signing_key(1), b"a document");
    for left in 0..2 {
        let mut half = records(set.as_bytes());
        half.records = vec![half.records[left].clone()];
        assert_eq!(
            SignatureSet::from_bytes(&half.to_bytes()),
            Err(SetError::Missing),
            "only signature {left}"
        );
    }
    // the same signature twice is still one of two
    let mut twice = records(set.as_bytes());
    twice.records[1] = twice.records[0].clone();
    assert!(SignatureSet::from_bytes(&twice.to_bytes()).is_err());
}

/// One changed bit in either of the two signatures is enough: neither covers for the other.
#[test]
fn both_signatures_must_hold() {
    let key = signing_key(1);
    let set = signed(&key, b"a document");
    for broken in 0..2 {
        let mut changed = records(set.as_bytes());
        changed.records[broken].bytes[5] ^= 1;
        let changed = SignatureSet::from_bytes(&changed.to_bytes()).unwrap();
        assert!(
            !holds(key.public(), b"a document", &changed),
            "signature {broken}"
        );
    }
    // half from this key and half from another: a thief of one algorithm's key gains nothing
    let other = signed(&signing_key(2), b"a document");
    for foreign in 0..2 {
        let mut mixed = records(set.as_bytes());
        mixed.records[foreign] = records(other.as_bytes()).records[foreign].clone();
        let mixed = SignatureSet::from_bytes(&mixed.to_bytes()).unwrap();
        assert!(!holds(key.public(), b"a document", &mixed), "{foreign}");
    }
    assert!(holds(key.public(), b"a document", &set), "the control");
}

/// A set has one form. A third signature, another order, bytes after the end, a cut and the header of
/// another suite are all refused, so nobody can add something to a signed document.
#[test]
fn a_set_has_one_form() {
    let set = signed(&signing_key(1), b"a document");
    let bytes = set.as_bytes();
    let mut third = records(bytes);
    third.records.push(third.records[0].clone());
    assert!(SignatureSet::from_bytes(&third.to_bytes()).is_err());
    let mut turned = records(bytes);
    turned.records.reverse();
    assert_eq!(
        SignatureSet::from_bytes(&turned.to_bytes()),
        Err(SetError::Malformed)
    );
    let mut longer = bytes.to_vec();
    longer.push(0);
    assert!(SignatureSet::from_bytes(&longer).is_err());
    for cut in [0, 1, 24, 64, 88, bytes.len() - 1] {
        assert!(
            SignatureSet::from_bytes(&bytes[..cut]).is_err(),
            "{cut} bytes"
        );
    }
    for (suite, what) in [
        (SUITE_CLASSIC, "a weaker one"),
        (SUITE_HYBRID_768, "a weaker one"),
        (SUITE_ROOT_1024, "one for root keys"),
        (SuiteId(999), "an unknown one"),
    ] {
        let mut other = records(bytes);
        other.suite = suite;
        assert!(
            SignatureSet::from_bytes(&other.to_bytes()).is_err(),
            "suite {}: {what}",
            suite.0
        );
    }
    assert_eq!(SignatureSet::from_bytes(bytes), Ok(set));
}

/// The id of a key is of the suite and of every byte of both algorithms' keys.
#[test]
fn a_key_has_one_id_and_another_key_another() {
    let suite = new_key_suite();
    let (_, len) = bundle_lens(suite).unwrap();
    let keys = vec![3u8; len];
    let public = SignerPublic::new(suite, &keys).unwrap();
    assert_eq!(public.id(), SignerPublic::new(suite, &keys).unwrap().id());
    // the first 32 bytes are the Ed25519 key, the rest the ML-DSA key
    for at in [0, 31, 32, len - 1] {
        let mut other = keys.clone();
        other[at] ^= 1;
        assert_ne!(
            public.id(),
            SignerPublic::new(suite, &other).unwrap().id(),
            "byte {at}"
        );
    }
}

#[test]
fn a_public_key_reads_back_and_a_wrong_length_or_suite_is_refused() {
    let public = signing_key(1).public().clone();
    let bytes = public.to_bytes();
    assert_eq!(bytes.len(), 2626);
    assert_eq!(SignerPublic::from_bytes(&bytes), Ok(public));
    for len in [0, 1, 2, 34, 2625] {
        assert!(
            matches!(
                SignerPublic::from_bytes(&bytes[..len]),
                Err(BoundError::WrongLength { .. })
            ),
            "{len} bytes"
        );
    }
    for suite in [
        SUITE_CLASSIC,
        SUITE_HYBRID_768,
        SUITE_ROOT_1024,
        SuiteId(999),
    ] {
        let mut other = bytes.clone();
        other[..2].copy_from_slice(&suite.0.to_be_bytes());
        assert!(
            matches!(
                SignerPublic::from_bytes(&other),
                Err(BoundError::UnknownSuite { .. })
            ),
            "suite {}",
            suite.0
        );
    }
}

/// The secret reads back as the same key, and bytes that are not the seeds of such a key are refused.
#[test]
fn a_secret_reads_back_as_the_same_key() {
    let key = signing_key(1);
    let secret = key.secret();
    assert_eq!(secret.len(), 2 + 64, "the suite and one seed per algorithm");
    let again = DocumentKey::from_secret(&secret).unwrap();
    assert_eq!(again.public(), key.public());
    assert!(holds(key.public(), b"x", &signed(&again, b"x")));
    let mut old = secret.to_vec();
    old[..2].copy_from_slice(&SUITE_CLASSIC.0.to_be_bytes());
    for bad in [
        &secret[..0],
        &secret[..1],
        &secret[..2],
        &secret[..34],
        &old[..],
    ] {
        assert_eq!(
            DocumentKey::from_secret(bad).map(drop),
            Err(KeyFault::BadSecret),
            "{} bytes",
            bad.len()
        );
    }
}

/// Without random bytes there is no key and no signature, never one made of zeroes.
#[test]
fn a_failed_random_source_gives_no_key_and_no_signature() {
    assert!(matches!(
        DocumentKey::generate(&mut Failing).map(drop),
        Err(KeyFault::Entropy(_))
    ));
    assert!(matches!(
        signing_key(1).sign(&DOMAIN, b"x", &mut Failing).map(drop),
        Err(KeyFault::Entropy(_))
    ));
}

#[test]
fn a_domain_that_is_not_well_formed_signs_nothing() {
    let signed = signing_key(1).sign(&Domain::new("two words"), b"x", &mut Counting(1));
    assert_eq!(signed, Err(KeyFault::BadDomain));
}

/// What a log line shows of a secret key is a fixed word, and of a public key its suite and the start
/// of its id.
#[test]
fn debug_shows_no_key() {
    let key = signing_key(1);
    assert_eq!(format!("{key:?}"), "DocumentKey(<redacted>)");
    let shown = format!("{:?}", key.public());
    assert!(
        shown.starts_with("SignerPublic(suite 3, SignerId("),
        "{shown}"
    );
    assert!(!shown.contains(&hex(&key.public().keys()[..4])), "{shown}");
    let set = signed(&key, b"x");
    assert_eq!(format!("{set:?}"), "SignatureSet(suite 3, len 4765)");
}
