//! K11 (domain separation), K12 (signer round trip), K15 (`Vouched` is a witness) and the signer seam.

use std::cell::RefCell;

use azlin_keys::{Entropy, EntropyError};
use azlin_proto::hex;

use super::{at, cert, document_key, map_id, signer, statement, with_flipped, MapDouble};
use crate::{
    key_id_text, key_text, signing_input, Cert, CertRefusal, Directory, Domain, IssueError,
    KeyRefusal, KeySigner, MemorySigner, Role, SignError, SignatureSet, SignerId, CERT_DOMAIN,
    REVOKE_DOMAIN,
};

// K15: `Vouched` has no `Clone`, no `Default` and no `From<&str>`. This registration is a compile error (E0283)
// the day it has one, even if the line beside the type is deleted; the three `compile_fail` doctests that show
// the macro refusing each form, with their controls, are on `Vouched` itself.
azlin_proto::witness!(crate::Vouched);

const MAP: u8 = 0x6d;

/// A domain of this test.
fn domain(text: &'static str) -> Domain {
    Domain::new(text)
}

/// K11: a signature over (domain A, m) fails under domain B and under a moved boundary between the domain and the
/// message; the two domains differ; the framed bytes are written by hand.
#[test]
fn k11_signature_domain_separation() {
    assert_ne!(CERT_DOMAIN, REVOKE_DOMAIN);
    assert_eq!(CERT_DOMAIN.as_str(), "azlin-key-v1");
    assert_eq!(REVOKE_DOMAIN.as_str(), "azlin-key-revoke-v1");

    // the one rule, by hand: domain, one NUL, message
    assert_eq!(
        hex(&signing_input(&CERT_DOMAIN, b"hello")),
        "617a6c696e2d6b65792d76310068656c6c6f"
    );
    // two (domain, message) pairs never frame to the same bytes: moving the boundary changes the bytes
    assert_ne!(
        signing_input(&CERT_DOMAIN, b"\0hello"),
        signing_input(&CERT_DOMAIN, b"hello")
    );
    assert_ne!(
        signing_input(&domain("azlin-key-v"), b"1\0hello"),
        signing_input(&CERT_DOMAIN, b"hello")
    );
    let map = signer(MAP);

    // through the directory: verifies under A, fails under B and under every moved boundary
    let double = MapDouble::new().with("g1", &map);
    let key = signer(0x70);
    let mut d = Directory::new();
    d.add_cert(
        &double,
        at(100),
        cert(statement(Role::Payments, 1, &key, 0, None, "k"), "g1", &map),
    )
    .unwrap();
    let id = key.key_id();
    let sig = key.sign(&CERT_DOMAIN, b"hello").unwrap();
    let check = |text: &'static str, message: &[u8]| {
        d.verify(Role::Payments, &id, at(1_000), &domain(text), message, &sig)
            .map(|_| ())
    };
    assert_eq!(check("azlin-key-v1", b"hello"), Ok(()));
    let moved: [(&'static str, &[u8], &str); 6] = [
        ("azlin-key-revoke-v1", b"hello", "another domain"),
        (
            "azlin-key-v",
            b"1\0hello",
            "the boundary moved into the domain",
        ),
        ("azlin-key-v1", b"\0hello", "a NUL moved into the message"),
        ("azlin-key-v1x", b"hello", "a longer domain"),
        ("azlin-key-v1", b"hellO", "another message"),
        ("azlin-key-v1", b"", "no message"),
    ];
    for (text, message, label) in moved {
        assert_eq!(
            check(text, message),
            Err(KeyRefusal::BadSignature),
            "{label}"
        );
    }

    // a domain a signature may not carry: it signs nothing and nothing verifies under it
    const TOO_LONG: &str = "ddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    assert_eq!(TOO_LONG.len(), Domain::MAX_LEN + 1);
    for bad in ["", "a b", "a\0b", "a\nb", "é", TOO_LONG] {
        assert_eq!(
            key.sign(&domain(bad), b"m"),
            Err(SignError::BadDomain),
            "{bad:?}"
        );
        assert_eq!(check(bad, b"m"), Err(KeyRefusal::BadDomain), "{bad:?}");
    }

    // a certificate signed under the revocation's domain is not a certificate
    let mut tampered = cert(
        statement(Role::Payments, 2, &signer(0x71), 0, None, "k2"),
        "g1",
        &map,
    );
    let text = tampered.signed_text().unwrap();
    tampered.sig = map.sign(&REVOKE_DOMAIN, text.as_bytes()).unwrap();
    assert_eq!(
        Directory::new().add_cert(&double, at(100), tampered),
        Err(CertRefusal::BadVoucherSignature)
    );
}

/// K12: a `MemorySigner` signs, `Directory::verify` returns a `Vouched` with the right role, id and generation; a
/// wrong key id is `NoSuchKey`, a flipped bit in either signature `BadSignature`.
#[test]
fn k12_signer_round_trip() {
    let map = signer(MAP);
    let double = MapDouble::new().with("g1", &map);
    let pay = signer(0x70);
    let mut d = Directory::new();
    d.add_cert(
        &double,
        at(100),
        cert(
            statement(Role::Payments, 7, &pay, 0, None, "payments"),
            "g1",
            &map,
        ),
    )
    .unwrap();
    let message = b"entitlement bytes";
    let domain = &domain("azlin-entitlement-v3");
    let sig = pay.sign(domain, message).unwrap();
    let id = pay.key_id();
    let verify = |id: &SignerId, domain: &Domain, message: &[u8], sig: &SignatureSet| {
        d.verify(Role::Payments, id, at(1_000), domain, message, sig)
    };

    let vouched = verify(&id, domain, message, &sig).unwrap();
    assert_eq!(vouched.role(), Role::Payments);
    assert_eq!(*vouched.key_id(), id);
    assert_eq!(vouched.generation(), 7);

    // a wrong key id
    assert_eq!(
        verify(&SignerId::from_bytes([0; 48]), domain, message, &sig).unwrap_err(),
        KeyRefusal::NoSuchKey
    );
    // a flipped bit anywhere in the classical signature (bytes 50 to 113) or in the post-quantum one (from 138)
    let last = sig.as_bytes().len() - 1;
    for byte in (50..114)
        .step_by(9)
        .chain((138..last).step_by(401))
        .chain([last])
    {
        assert_eq!(
            verify(&id, domain, message, &with_flipped(&sig, byte)).unwrap_err(),
            KeyRefusal::BadSignature,
            "byte {byte}"
        );
    }
    // a flipped bit of the message, another domain
    assert_eq!(
        verify(&id, domain, b"entitlement byteS", &sig).unwrap_err(),
        KeyRefusal::BadSignature
    );
    assert_eq!(
        verify(&id, &Domain::new("azlin-other-v1"), message, &sig).unwrap_err(),
        KeyRefusal::BadSignature
    );
    // another key's signature under this key's id: the directory checks with ITS key, never the signer's claim
    let other = signer(0x71);
    let theirs = other.sign(domain, message).unwrap();
    assert_eq!(
        verify(&id, domain, message, &theirs).unwrap_err(),
        KeyRefusal::BadSignature
    );

    // the signer: its id is its key's id, it works behind a trait object, and its Debug shows no key
    assert_eq!(pay.key_id(), pay.public_key().id());
    let dynamic: &dyn KeySigner = &pay;
    assert_eq!(dynamic.key_id(), id);
    // the post-quantum signature is randomised: a second signature of the same message is another one, and both
    // verify
    let again = dynamic.sign(domain, message).unwrap();
    assert_ne!(again, sig);
    verify(&id, domain, message, &again).unwrap();
    let shown = format!("{pay:?}");
    assert!(shown.contains(&key_id_text(&id)[..8]), "{shown}");
    assert!(!shown.contains("7070"), "{shown}");
    assert!(!shown.contains(&key_text(pay.public_key())), "{shown}");
}

/// Without random bytes there is no signature: the signer says that it cannot sign, it does not sign with zeros.
#[test]
fn x6_a_random_source_that_fails_gives_no_signature() {
    struct Dry;
    impl Entropy for Dry {
        fn fill(&mut self, _: &mut [u8]) -> Result<(), EntropyError> {
            Err(EntropyError::Exhausted)
        }
    }
    let dry = MemorySigner::new(document_key(0x70), Box::new(Dry));
    assert_eq!(
        dry.sign(&CERT_DOMAIN, b"hello"),
        Err(SignError::Unavailable)
    );
}

/// K15: a `Vouched` comes from a successful `verify` and from nothing else; a failed check makes none. (The
/// registration at the top of this file and the doctests on the type are the compile-time half.)
#[test]
fn k15_vouched_is_a_witness() {
    let map = signer(MAP);
    let double = MapDouble::new().with("g1", &map);
    let key = signer(0x70);
    let mut d = Directory::new();
    d.add_cert(
        &double,
        at(100),
        cert(
            statement(Role::Operator, 2, &key, 10, Some(20), "op"),
            "g1",
            &map,
        ),
    )
    .unwrap();
    let sig = key.sign(&domain("azlin-test-v1"), b"m").unwrap();
    let id = key.key_id();
    for time in [9, 20, 21] {
        assert!(
            d.verify(
                Role::Operator,
                &id,
                at(time),
                &domain("azlin-test-v1"),
                b"m",
                &sig
            )
            .is_err(),
            "outside the window at {time}: no Vouched"
        );
    }
    assert!(d
        .verify(
            Role::Operator,
            &id,
            at(10),
            &domain("azlin-test-v1"),
            b"x",
            &sig
        )
        .is_err());
    let vouched = d
        .verify(
            Role::Operator,
            &id,
            at(10),
            &domain("azlin-test-v1"),
            b"m",
            &sig,
        )
        .unwrap();
    assert_eq!(
        (
            vouched.role(),
            vouched.generation(),
            vouched.key_id() == &id
        ),
        (Role::Operator, 2, true)
    );
}

/// The signer frames INSIDE `sign`: what `Cert::issue` hands the signer is the domain and the unframed text, never
/// a pre-framed input (COMMON-W1R R4: a double framing would make every signature unverifiable).
#[test]
fn x3_the_signer_is_given_the_domain_and_the_unframed_message() {
    struct Recording {
        seen: RefCell<Vec<(Domain, Vec<u8>)>>,
        inner: MemorySigner,
    }
    impl KeySigner for Recording {
        fn key_id(&self) -> SignerId {
            self.inner.key_id()
        }
        fn sign(&self, domain: &Domain, message: &[u8]) -> Result<SignatureSet, SignError> {
            self.seen.borrow_mut().push((*domain, message.to_vec()));
            self.inner.sign(domain, message)
        }
    }
    let recording = Recording {
        seen: RefCell::new(Vec::new()),
        inner: signer(MAP),
    };
    let st = statement(Role::Payments, 1, &signer(0x70), 5, None, "k");
    let issued = Cert::issue(st, map_id("g1"), &recording).unwrap();
    let revoked = crate::SignerRevocation::issue(
        Role::Payments,
        signer(0x70).key_id(),
        at(9),
        map_id("g1"),
        &recording,
    )
    .unwrap();
    let seen = recording.seen.borrow();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].0, CERT_DOMAIN);
    assert_eq!(seen[0].1, issued.signed_text().unwrap().into_bytes());
    assert_eq!(seen[1].0, REVOKE_DOMAIN);
    assert_eq!(seen[1].1, revoked.signed_text().unwrap().into_bytes());
}

/// A signer that declines or cannot sign makes no statement, and says why.
#[test]
fn x4_a_signer_that_cannot_sign_issues_nothing() {
    struct Refusing(SignError);
    impl KeySigner for Refusing {
        fn key_id(&self) -> SignerId {
            SignerId::from_bytes([0; 48])
        }
        fn sign(&self, _domain: &Domain, _message: &[u8]) -> Result<SignatureSet, SignError> {
            Err(self.0)
        }
    }
    for why in [SignError::Declined, SignError::Unavailable] {
        let st = statement(Role::Payments, 1, &signer(0x70), 5, None, "k");
        assert_eq!(
            Cert::issue(st, map_id("g1"), &Refusing(why)),
            Err(IssueError::Sign(why))
        );
    }
}
