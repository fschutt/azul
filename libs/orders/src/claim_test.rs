use super::*;
use crate::testing::keys;

#[test]
fn a_claim_arrives_as_it_was_sent() {
    let claim = Claim { program: Digest::of(b"the program"), name: "Anna, laptop".into(), key: PublicKey::of(&keys().verify_keys()) };
    let bytes = claim.to_bytes().unwrap();
    assert_eq!(Claim::read(&mut &bytes[..]), Ok(claim));
    for end in [0, 8, 12, bytes.len() - 1] {
        assert!(matches!(Claim::read(&mut &bytes[..end]), Err(NotRead::Cut(_))));
    }
    assert_eq!(Claim::read(&mut &b"AZORDER1...."[..]), Err(NotRead::NoOrder));
    assert_eq!(Claim::read(&mut &b"AZCLAIM1\xff\xff\xff\xff"[..]), Err(NotRead::TooLong));
}
