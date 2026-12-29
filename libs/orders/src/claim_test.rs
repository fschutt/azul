use super::*;
use crate::testkit::keys;

#[test]
fn a_claim_arrives_as_it_was_sent() {
    let claim = Claim { program: Digest::of(b"the program"), owner: OwnerKey::of(&keys().verify_keys()) };
    let bytes = claim.to_bytes().unwrap();
    assert_eq!(Claim::read(&mut &bytes[..]), Ok(claim));
    for end in [0, 8, 12, bytes.len() - 1] {
        assert!(matches!(Claim::read(&mut &bytes[..end]), Err(NotRead::Cut(_))));
    }
    assert_eq!(Claim::read(&mut &b"AZORDER1...."[..]), Err(NotRead::NoOrder));
    assert_eq!(Claim::read(&mut &b"AZCLAIM1\xff\xff\xff\xff"[..]), Err(NotRead::TooLong));
}

#[test]
fn a_key_of_a_weaker_kind_or_with_a_byte_missing_is_none() {
    let good = OwnerKey::of(&keys().verify_keys());
    assert!(good.read().is_ok());
    for suite in [0, 1, 2, 9999] {
        assert!(!Policy::strongest().accept.contains(&SuiteId(suite)), "the test names a kind that is good enough");
        assert_eq!(OwnerKey { suite, key: good.key.clone() }.read().err(), Some(NoKey::Kind));
    }
    let mut short = good;
    short.key.0.pop();
    assert_eq!(short.read().err(), Some(NoKey::Length));
}
