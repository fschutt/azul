//! S9E-10 `the_issuer_probes_before_it_issues` [M] (planning/architecture.md section 1.4 rule 9) for the
//! credential issuer, and the behaviour of the signer seam: a holder that refuses, a holder that
//! returns a signature that does not verify, the domain that must be well formed.

use azlin_creds::{
    certify, CertError, CredError, CredentialIssuer, IssueError, IssuerError, ProbeFailure,
    SeedSigner, SignError, SignFor, SignOrder, Signer, CREDENTIAL_CERT_V1, CREDENTIAL_V3,
    MAX_CERT_SPAN,
};
use azlin_keys::Entropy;
use azlin_regbase::{AnchorSet, KeyFault, SignatureSet, SignerPublic};

use crate::support::*;

fn probe_error(
    signer: &dyn Signer,
    cert: azlin_creds::Certificate,
    anchors: &AnchorSet,
    secs: u64,
) -> Option<IssuerError> {
    CredentialIssuer::new(signer, cert.clone(), anchors, at(secs), &mut ent()).err()
}

fn failed(e: CredError) -> Option<IssuerError> {
    Some(IssuerError::ProbeFailed(ProbeFailure::Credential(e)))
}

#[test]
fn s9e_10_an_issuer_exists_only_after_the_probe_verified() {
    let f = fixture();
    let issuer = CredentialIssuer::new(&f.cred, f.cert.clone(), &f.anchors, at(ISSUED), &mut ent())
        .expect("the probe verifies");
    assert_eq!(issuer.key_epoch(), EPOCH);
    assert_eq!(issuer.certificate(), &f.cert);
}

#[test]
fn s9e_10_a_certificate_that_does_not_verify_fails_the_probe() {
    let f = fixture();
    // Signed by an identity key the anchors do not know.
    let foreign = signer(9);
    let cert = signed_cert(
        &foreign,
        GROUP,
        EPOCH,
        f.cred.public(),
        CERT_FROM,
        CERT_FROM + CERT_SPAN,
    );
    assert_eq!(
        probe_error(&f.cred, cert, &f.anchors, ISSUED),
        failed(CredError::UnknownIdentity)
    );
    // A certificate whose signature was tampered with.
    let mut tampered = f.cert.clone();
    tampered.identity_sig = spoiled(&tampered.identity_sig);
    assert_eq!(
        probe_error(&f.cred, tampered, &f.anchors, ISSUED),
        failed(CredError::BadCert)
    );
}

#[test]
fn s9e_10_a_window_that_does_not_cover_the_moment_fails_the_probe() {
    let f = fixture();
    assert_eq!(
        probe_error(&f.cred, f.cert.clone(), &f.anchors, CERT_FROM - 1),
        failed(CredError::CertWindow),
        "before the window"
    );
    assert_eq!(
        probe_error(&f.cred, f.cert.clone(), &f.anchors, CERT_FROM + CERT_SPAN),
        failed(CredError::CertWindow),
        "at the window's end"
    );
    // The last second that can hold a one-second probe is the second before the end.
    assert!(CredentialIssuer::new(
        &f.cred,
        f.cert.clone(),
        &f.anchors,
        at(CERT_FROM + CERT_SPAN - 1),
        &mut ent()
    )
    .is_ok());
    assert!(CredentialIssuer::new(
        &f.cred,
        f.cert.clone(),
        &f.anchors,
        at(CERT_FROM),
        &mut ent()
    )
    .is_ok());
}

#[test]
fn s9e_10_a_signer_that_is_not_the_certified_key_fails_the_probe() {
    let f = fixture();
    let impostor = signer(77);
    assert_eq!(
        probe_error(&impostor, f.cert.clone(), &f.anchors, ISSUED),
        failed(CredError::BadSignature)
    );
}

#[test]
fn s9e_10_anchors_that_do_not_know_the_identity_key_fail_the_probe() {
    let f = fixture();
    assert_eq!(
        probe_error(&f.cred, f.cert.clone(), &AnchorSet::empty(), ISSUED),
        failed(CredError::UnknownIdentity)
    );
    let other_group = fixture_anchors(azlin_regbase::MetaGroupId::new(2), 1, &[(0, None)]);
    assert_eq!(
        probe_error(&f.cred, f.cert.clone(), &other_group, ISSUED),
        failed(CredError::UnknownIdentity)
    );
    let retired = fixture_anchors(GROUP, 1, &[(0, Some(ISSUED))]);
    assert_eq!(
        probe_error(&f.cred, f.cert.clone(), &retired, ISSUED),
        failed(CredError::IdentityWindow)
    );
}

/// A holder that refuses.
struct Refusing;

impl Signer for Refusing {
    fn public(&self) -> SignerPublic {
        signer(2).public()
    }

    fn sign(&self, _: &SignOrder, _: &mut dyn Entropy) -> Result<SignatureSet, SignError> {
        Err(SignError::Refused)
    }
}

/// A holder whose module returns a signature of something else.
struct Garbage(TestKey);

impl Signer for Garbage {
    fn public(&self) -> SignerPublic {
        self.0.public()
    }

    fn sign(&self, order: &SignOrder, _: &mut dyn Entropy) -> Result<SignatureSet, SignError> {
        Ok(self.0.over(order.domain(), b"not what was asked"))
    }
}

#[test]
fn s9e_10_a_holder_that_refuses_or_lies_fails_the_probe() {
    let f = fixture();
    assert_eq!(
        probe_error(&Refusing, f.cert.clone(), &f.anchors, ISSUED),
        Some(IssuerError::ProbeFailed(ProbeFailure::Sign(
            SignError::Refused
        )))
    );
    assert_eq!(
        probe_error(&Garbage(signer(2)), f.cert.clone(), &f.anchors, ISSUED),
        Some(IssuerError::ProbeFailed(ProbeFailure::SignerFault))
    );
}

#[test]
fn s9e_10_certify_checks_the_holders_signature_against_its_own_key() {
    let f = fixture();
    let made = certify(
        &Garbage(signer(1)),
        GROUP,
        EPOCH,
        f.cred.public(),
        at(CERT_FROM),
        at(CERT_FROM + 1_000),
        &mut ent(),
    );
    assert_eq!(made.err(), Some(CertError::SignerFault));
    let made = certify(
        &Refusing,
        GROUP,
        EPOCH,
        f.cred.public(),
        at(CERT_FROM),
        at(CERT_FROM + 1_000),
        &mut ent(),
    );
    assert_eq!(made.err(), Some(CertError::Sign(SignError::Refused)));
    // The window of 45 days exactly is made; one second more is not.
    assert!(certify(
        &f.identity,
        GROUP,
        EPOCH,
        f.cred.public(),
        at(CERT_FROM),
        at(CERT_FROM + MAX_CERT_SPAN.as_secs()),
        &mut ent()
    )
    .is_ok());
    assert_eq!(
        certify(
            &f.identity,
            GROUP,
            EPOCH,
            f.cred.public(),
            at(CERT_FROM),
            at(CERT_FROM + MAX_CERT_SPAN.as_secs() + 1),
            &mut ent()
        )
        .err(),
        Some(CertError::Malformed)
    );
}

#[test]
fn s9e_10_the_issuer_refuses_a_signer_that_goes_bad_after_the_probe() {
    // A holder that signs the probe and then lies: `issue` checks each signature against the holder's
    // own public key, so nothing that does not verify leaves.
    use std::cell::Cell;
    struct Flaky {
        inner: TestKey,
        calls: Cell<u32>,
    }
    impl Signer for Flaky {
        fn public(&self) -> SignerPublic {
            self.inner.public()
        }
        fn sign(
            &self,
            order: &SignOrder,
            ent: &mut dyn Entropy,
        ) -> Result<SignatureSet, SignError> {
            self.calls.set(self.calls.get() + 1);
            if self.calls.get() == 1 {
                self.inner.sign(order, ent)
            } else {
                Ok(self.inner.over(order.domain(), b"garbage"))
            }
        }
    }
    let f = fixture();
    let flaky = Flaky {
        inner: signer(2),
        calls: Cell::new(0),
    };
    let issuer = CredentialIssuer::new(&flaky, f.cert.clone(), &f.anchors, at(ISSUED), &mut ent())
        .expect("the probe");
    assert_eq!(
        issuer.issue(grant(), &mut ent()).err(),
        Some(IssueError::SignerFault)
    );
}

/// A holder is asked for a document and never for "a signature over these bytes": the order says what
/// the signature is for, about whom and with which number, and its bytes are that document's. A holder
/// that keeps the last key epoch it certified can refuse a lower one by reading the order.
#[test]
fn s9e_10_a_holder_reads_what_it_is_asked_to_sign() {
    use std::cell::RefCell;
    struct Reading {
        inner: TestKey,
        asked: RefCell<Vec<(SignFor, &'static str, Vec<u8>)>>,
    }
    impl Signer for Reading {
        fn public(&self) -> SignerPublic {
            self.inner.public()
        }
        fn sign(
            &self,
            order: &SignOrder,
            ent: &mut dyn Entropy,
        ) -> Result<SignatureSet, SignError> {
            assert_eq!(
                order.preimage(),
                azlin_regbase::signing_input(order.domain(), order.payload())
            );
            self.asked.borrow_mut().push((
                *order.what(),
                order.domain().as_str(),
                order.payload().to_vec(),
            ));
            self.inner.sign(order, ent)
        }
    }
    let reading = |n: u8| Reading {
        inner: signer(n),
        asked: RefCell::new(Vec::new()),
    };
    let f = fixture();
    let identity = reading(1);
    let cert = certify(
        &identity,
        GROUP,
        EPOCH,
        f.cred.public(),
        at(CERT_FROM),
        at(CERT_FROM + CERT_SPAN),
        &mut ent(),
    )
    .expect("a certificate");
    assert_eq!(
        identity.asked.into_inner(),
        vec![(
            SignFor::Certificate {
                group: GROUP,
                epoch: EPOCH,
            },
            CREDENTIAL_CERT_V1.as_str(),
            azlin_creds::Canonical::canonical_bytes(&cert).expect("the body"),
        )]
    );
    let cred = reading(2);
    let issuer = CredentialIssuer::new(&cred, cert, &f.anchors, at(ISSUED), &mut ent())
        .expect("the probe verifies");
    let credential = issuer.issue(grant(), &mut ent()).expect("a credential");
    let asked = cred.asked.borrow();
    assert_eq!(asked.len(), 2, "the probe and the credential");
    assert_eq!(
        asked[1],
        (
            SignFor::Credential {
                account: grant().account,
                policy_epoch: grant().policy_epoch,
                nonce: grant().nonce,
            },
            CREDENTIAL_V3.as_str(),
            credential.payload().to_vec(),
        )
    );
}

struct Failing;

impl Entropy for Failing {
    fn fill(&mut self, _: &mut [u8]) -> Result<(), azlin_keys::EntropyError> {
        Err(azlin_keys::EntropyError::Exhausted)
    }
}

#[test]
fn s9e_10_a_signer_needs_random_bytes_for_its_key_and_for_each_signature() {
    let a = SeedSigner::generate(&mut ent()).expect("a key");
    let b = SeedSigner::generate(&mut Drawn::new(1)).expect("another key");
    assert_ne!(
        a.public(),
        b.public(),
        "the key comes from the random bytes"
    );
    assert!(
        matches!(
            SeedSigner::generate(&mut Failing).map(drop),
            Err(KeyFault::Entropy(_))
        ),
        "no key from no entropy"
    );
    // A signature takes random bytes too, and an issuer whose source fails issues nothing.
    let f = fixture();
    assert!(matches!(
        CredentialIssuer::new(
            &f.cred,
            f.cert.clone(),
            &f.anchors,
            at(ISSUED),
            &mut Failing
        )
        .map(drop),
        Err(IssuerError::ProbeFailed(ProbeFailure::Sign(
            SignError::Key(KeyFault::Entropy(_))
        )))
    ));
    let issuer = CredentialIssuer::new(&f.cred, f.cert.clone(), &f.anchors, at(ISSUED), &mut ent())
        .expect("the probe verifies");
    assert!(matches!(
        issuer.issue(grant(), &mut Failing),
        Err(IssueError::Sign(SignError::Key(KeyFault::Entropy(_))))
    ));
}

#[test]
fn s9e_10_a_secret_that_is_no_key_makes_no_signer() {
    assert!(SeedSigner::from_secret(&secret_of(4)).is_ok());
    let short = secret_of(4);
    for bad in [&short[..0], &short[..34], &short[..65]] {
        assert_eq!(
            SeedSigner::from_secret(bad).map(drop),
            Err(KeyFault::BadSecret),
            "{} bytes",
            bad.len()
        );
    }
}
