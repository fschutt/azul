//! S9E-14 `the_signing_input_is_pinned`: the signing input of a fixed credential and of a fixed certificate
//! equal HEX LITERALS written here (the domain, a NUL, the canonical bytes: no length byte, no other
//! prefix), and the signature sets of the fixture's keys hold over exactly those literals. The literals are
//! the wire form of `azlin-credential-v3` and `azlin-credential-cert-v1` as this crate writes them; the
//! signatures themselves are pinned by the vectors of `tests/vectors/`.
//!
//! The ids and the public key in here are filler (48 times 0x77, 2,624 times 0x66), so that every byte of
//! the literal can be read: a certificate names its key whole, and a real one is 2,624 bytes of noise.

use azlin_creds::{
    signing_preimage, Canonical, CertBody, Holder, Signer, CREDENTIAL_CERT_V1, CREDENTIAL_V3,
};
use azlin_regbase::{new_key_suite, SignerId, SignerPublic};

use crate::support::*;

/// The canonical claims of `claims_of(grant())` with the filler holder: a map of twelve entries, key 0
/// (what a reader must understand: 13), keys 1 to 5, 7 to 10, 13 (the holder: kind 1, a key's id) and 14
/// (the place in the team log: entry 58, its hash, two restores).
const CREDENTIAL_PAYLOAD_HEX: &str = "ac00810d0150111111111111111111111111111111110250222222222222222222222222222222220350333333333333333333333333333333330450444444444444444444444444444444440503071a000186a0081a000194b009070a50555555555555555555555555555555550da201010258307777777777777777777777777777777777777777777777777777777777777777777777777777777777777777777777770ea301183a025830b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b70302";

#[test]
fn s9e_14_the_signing_input_of_a_fixed_credential_is_a_literal() {
    let mut claims = claims_of(grant());
    claims.holder = Holder::Key(SignerId::from_bytes([0x77; 48]));
    let payload = claims.canonical_bytes().expect("canonical bytes");
    assert_eq!(
        to_hex(&payload),
        CREDENTIAL_PAYLOAD_HEX,
        "the canonical claims"
    );
    let preimage = signing_preimage(&claims).expect("a preimage");
    let expected = [
        b"azlin-credential-v3\0".as_slice(),
        from_hex(CREDENTIAL_PAYLOAD_HEX).as_slice(),
    ]
    .concat();
    assert_eq!(preimage, expected, "domain || 0x00 || bytes");
    assert_eq!(preimage[19], 0, "the NUL ends the 19 bytes of the domain");
    assert_eq!(preimage.len(), 20 + 223, "no length byte, no other prefix");
    let f = fixture();
    let credential = signed_credential(&f.cred, &f.cert, claims);
    assert!(holds(
        &CREDENTIAL_V3,
        &from_hex(CREDENTIAL_PAYLOAD_HEX),
        &f.cred.public(),
        credential.signature()
    ));
}

/// The body of a certificate: a map of six entries, keys 1 to 6. Key 3 is the credential key (two bytes
/// for the suite, then the keys of its algorithms), key 4 the id of the identity key.
fn cert_body_hex() -> String {
    [
        "a6010102070359",
        "0a420003",
        "66".repeat(2624).as_str(),
        "045830",
        "77".repeat(48).as_str(),
        "0519c350061a00285050",
    ]
    .concat()
}

#[test]
fn s9e_14_the_signing_input_of_a_fixed_certificate_is_a_literal() {
    let cred_pub =
        SignerPublic::new(new_key_suite(), &[0x66; 2624]).expect("filler of the right length");
    let body = CertBody {
        group: GROUP,
        epoch: EPOCH,
        cred_pub: &cred_pub,
        identity: SignerId::from_bytes([0x77; 48]),
        not_before: at(CERT_FROM),
        not_after: at(CERT_FROM + CERT_SPAN),
    };
    let bytes = body.canonical_bytes().expect("the body");
    assert_eq!(to_hex(&bytes), cert_body_hex(), "the canonical body");
    let preimage = signing_preimage(&body).expect("a preimage");
    let expected = [
        b"azlin-credential-cert-v1\0".as_slice(),
        from_hex(&cert_body_hex()).as_slice(),
    ]
    .concat();
    assert_eq!(preimage, expected, "domain || 0x00 || bytes");
    assert_eq!(preimage[24], 0, "the NUL ends the 24 bytes of the domain");
}

#[test]
fn s9e_14_a_certificates_signature_is_over_its_body() {
    let f = fixture();
    let body = f.cert.body().canonical_bytes().expect("the body");
    assert_eq!(f.cert.canonical_bytes().as_deref(), Ok(body.as_slice()));
    assert!(holds(
        &CREDENTIAL_CERT_V1,
        &body,
        &f.identity.public(),
        &f.cert.identity_sig
    ));
}
