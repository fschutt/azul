use super::*;

const V4: &str = "D1A6 6E1A 23B1 82C9 980F 788C FBFC C82A 015E 7330";

#[test]
fn a_fingerprint_reads_what_it_writes_and_gives_the_key_id() {
    let fp = Fingerprint::parse(V4).unwrap();
    assert_eq!(fp.groups(), V4);
    assert_eq!(fp.key_id().hex(), "FBFCC82A015E7330");
    assert_eq!(Fingerprint::parse(&fp.hex().to_lowercase()), Some(fp.clone()));
    let v6 = Fingerprint::new(&[7u8; 32]).unwrap();
    assert_eq!(v6.key_id(), KeyId([7; 8]));
    for bad in ["", "D1A6", "zz", &V4[1..]] {
        assert_eq!(Fingerprint::parse(bad), None, "{bad}");
    }
    assert_eq!(KeyId::parse("FBFCC82A015E7330"), Some(fp.key_id()));
    assert_eq!(KeyId::parse("+BFCC82A015E7330"), None);
}

#[test]
fn a_key_is_valid_for_what_it_has_until_it_expires() {
    let mut cert = Cert {
        data: Vec::new(),
        fingerprint: Fingerprint::new(&[1; 20]).unwrap(),
        algorithm: Algorithm::Curve25519,
        created: 0,
        expires: Some(100),
        revoked: false,
        user_ids: vec!["ceo@company.org <ada@example.org>".into()],
        encryption_ids: vec![KeyId([2; 8])],
        signing_ids: Vec::new(),
    };
    assert_eq!(cert.for_encryption(99), Validity::Valid);
    assert_eq!(cert.for_encryption(100), Validity::Expired(100));
    assert_eq!(cert.for_signing(99), Validity::NotForThis);
    assert!(cert.has_address("Ada@Example.org") && !cert.has_address("ceo@company.org"));
    assert!(cert.has_id(KeyId([2; 8])) && cert.has_id(KeyId([1; 8])) && !cert.has_id(KeyId([3; 8])));
    cert.revoked = true;
    assert_eq!(cert.for_encryption(1), Validity::Revoked);
}
