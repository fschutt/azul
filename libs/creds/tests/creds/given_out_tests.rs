//! `verify_given_out`: a device keeps only a credential that a metadata group has given out. Each link of the
//! chain is broken once, and no clock is asked.

use azlin_creds::{verify_given_out, CredError, Credential, CredentialClaims, Signer};
use azlin_regbase::{AnchorSet, KeyEpoch, MetaGroupId, Place};
use azlin_seams::RestoreEpoch;

use crate::support::*;

/// The claims of the fixture's device, issued at that moment.
fn issued(secs: u64) -> CredentialClaims {
    let mut claims = claims_of(grant());
    claims.issued_at = at(secs);
    claims.expires_at = at(secs + LIFETIME);
    claims
}

#[test]
fn what_the_issuer_gives_out_is_taken_also_by_a_device_without_a_clock() {
    let (f, credential) = issue_fixture();
    assert_eq!(verify_given_out(&credential, &f.anchors), Ok(()));
    let sent = credential.encode().unwrap();
    let came = Credential::decode(&sent).unwrap();
    assert_eq!(verify_given_out(&came, &f.anchors), Ok(()));
}

/// A server needs no key to write these down: the account, the device and the name of its key are no secrets,
/// and a true certificate stands in every credential.
#[test]
fn a_true_certificate_beside_false_claims_is_refused() {
    let (f, credential) = issue_fixture();
    let far_away = CERT_FROM + CERT_SPAN - 1;
    let restored = CredentialClaims {
        place: Place {
            restores: RestoreEpoch::new(u64::MAX),
            ..place()
        },
        ..issued(ISSUED)
    };
    for claims in [issued(ISSUED + 1), issued(far_away), restored] {
        let signature = credential.signature().clone();
        let forged = Credential::from_parts(claims, f.cert.clone(), signature).unwrap();
        let said = verify_given_out(&forged, &f.anchors);
        assert_eq!(said, Err(CredError::BadSignature));
    }
}

/// The key of the group was stolen. With its last certificate the thief can sign until its end and no longer.
#[test]
fn the_claims_lie_in_the_time_of_the_certificate() {
    let f = fixture();
    let end = CERT_FROM + CERT_SPAN;
    for (secs, expected) in [
        (CERT_FROM - 1, Err(CredError::CertWindow)),
        (CERT_FROM, Ok(())),
        (end - 1, Ok(())),
        (end, Err(CredError::CertWindow)),
        (4_102_444_800, Err(CredError::CertWindow)),
    ] {
        let credential = signed_credential(&f.cred, &f.cert, issued(secs));
        let said = verify_given_out(&credential, &f.anchors);
        assert_eq!(said, expected, "issued at {secs}");
    }
}

#[test]
fn nobody_else_vouches_for_the_key() {
    let f = fixture();
    let good = signed_credential(&f.cred, &f.cert, issued(ISSUED));
    let none = AnchorSet::empty();
    let another_key = fixture_anchors(GROUP, 9, &[(0, None)]);
    let another_group = fixture_anchors(MetaGroupId::new(2), 1, &[(0, None)]);
    for anchors in [none, another_key, another_group] {
        let said = verify_given_out(&good, &anchors);
        assert_eq!(said, Err(CredError::UnknownIdentity));
    }
    // the identity key counts from a later day on than the one of the certificate
    let later = fixture_anchors(GROUP, 1, &[(CERT_FROM + 1, None)]);
    let said = verify_given_out(&good, &later);
    assert_eq!(said, Err(CredError::IdentityWindow));
    // a key that the certificate does not name
    let other = signed_credential(&signer(9), &f.cert, issued(ISSUED));
    let said = verify_given_out(&other, &f.anchors);
    assert_eq!(said, Err(CredError::BadSignature));
}

/// The number of the key stands in the claims and in the certificate. The map says by this number which keys
/// are over, so the two have to be the same.
#[test]
fn the_number_of_the_key_is_the_one_of_the_certificate() {
    let f = fixture();
    let claims = CredentialClaims {
        key_epoch: KeyEpoch::new(EPOCH.get() + 1),
        ..issued(ISSUED)
    };
    let credential = signed_credential(&f.cred, &f.cert, claims);
    let said = verify_given_out(&credential, &f.anchors);
    assert_eq!(said, Err(CredError::CertMismatch));
}

/// A certificate that a key signed for another one, or whose bytes were changed.
#[test]
fn a_certificate_that_the_identity_key_did_not_sign_is_refused() {
    let f = fixture();
    let mut cert = f.cert.clone();
    cert.identity_sig = spoiled(&cert.identity_sig);
    let credential = signed_credential(&f.cred, &cert, issued(ISSUED));
    let said = verify_given_out(&credential, &f.anchors);
    assert_eq!(said, Err(CredError::BadCert));
    let cert = signed_cert(
        &signer(9),
        GROUP,
        EPOCH,
        f.cred.public(),
        CERT_FROM,
        CERT_FROM + CERT_SPAN,
    );
    let credential = signed_credential(&f.cred, &cert, issued(ISSUED));
    let said = verify_given_out(&credential, &f.anchors);
    assert_eq!(said, Err(CredError::UnknownIdentity));
}
