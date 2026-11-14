//! K11 (domain separation), K12 (signer round trip), K15 (`Vouched` is a witness) and the signer seam.

use std::cell::RefCell;

use azlin_proto::hex;

use super::{at, cert, map_id, signer, statement, MapDouble};
use crate::{
    signing_input, BadDomain, Cert, CertRefusal, Directory, IssueError, KeyId, KeyRefusal,
    KeySigner, MemorySigner, Role, SignError, Signature, CERT_DOMAIN, MAX_DOMAIN, REVOKE_DOMAIN,
};

// K15: `Vouched` has no `Clone`, no `Default` and no `From<&str>`. This registration is a compile error (E0283)
// the day it has one, even if the line beside the type is deleted; the three `compile_fail` doctests that show
// the macro refusing each form, with their controls, are on `Vouched` itself.
azlin_proto::witness!(crate::Vouched);

const MAP: u8 = 0x6d;

/// K11: a signature over (domain A, m) fails under domain B and under a moved boundary between the domain and the
/// message; the two domains differ; the framed bytes and two signatures are pinned against the independent
/// Ed25519 of `scratch/W1-S45a/golden.py`.
#[test]
fn k11_signature_domain_separation() {
    assert_ne!(CERT_DOMAIN, REVOKE_DOMAIN);
    assert_eq!(CERT_DOMAIN, "azlin-key-v1");
    assert_eq!(REVOKE_DOMAIN, "azlin-key-revoke-v1");

    // the one rule, by hand: domain, one NUL, message
    assert_eq!(
        hex(&signing_input("azlin-key-v1", b"hello").unwrap()),
        "617a6c696e2d6b65792d76310068656c6c6f"
    );
    assert_eq!(signing_input("d", b"").unwrap(), b"d\0");
    // two (domain, message) pairs never frame to the same bytes: moving the boundary changes the bytes
    assert_ne!(
        signing_input("ab", b"c").unwrap(),
        signing_input("a", b"bc").unwrap()
    );
    assert_ne!(
        signing_input("azlin-key-v1", b"\0hello").unwrap(),
        signing_input("azlin-key-v1", b"hello").unwrap()
    );
    assert_ne!(
        signing_input("azlin-key-v", b"1\0hello").unwrap(),
        signing_input("azlin-key-v1", b"hello").unwrap()
    );

    // the signatures, computed by the independent Ed25519 over the same bytes
    let map = signer(MAP);
    let under_cert = map.sign("azlin-key-v1", b"hello").unwrap();
    let under_revoke = map.sign("azlin-key-revoke-v1", b"hello").unwrap();
    assert_eq!(
        under_cert.to_b64(),
        "p4lldS91IZEkw0mplcSWxe65EymZ45863MSpv1GmWYddRBe13939dptljLd0Ad3tTU8qzMHxH/iu8is5oNq4DA=="
    );
    assert_eq!(
        under_revoke.to_b64(),
        "u0b1TAukkXlAGAyLEHgUsgKeSDtU5pb9e9s1vHq0zat2pK8RyYksIvATLs0Fp8g/IqosNheREKJH6ZPR5PucCA=="
    );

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
    let sig = key.sign("azlin-key-v1", b"hello").unwrap();
    let check = |domain: &str, message: &[u8]| {
        d.verify(Role::Payments, &id, at(1_000), domain, message, &sig)
            .map(|_| ())
    };
    assert_eq!(check("azlin-key-v1", b"hello"), Ok(()));
    let moved: [(&str, &[u8], &str); 6] = [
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
    for (domain, message, label) in moved {
        assert_eq!(
            check(domain, message),
            Err(KeyRefusal::BadSignature),
            "{label}"
        );
    }

    // a domain a signature may not carry
    let long = "d".repeat(MAX_DOMAIN + 1);
    for bad in ["", "a b", "a\0b", "a\nb", "é", long.as_str()] {
        assert_eq!(signing_input(bad, b"m"), Err(BadDomain), "{bad:?}");
        assert_eq!(key.sign(bad, b"m"), Err(SignError::BadDomain), "{bad:?}");
        assert_eq!(check(bad, b"m"), Err(KeyRefusal::BadDomain), "{bad:?}");
    }
    assert!(signing_input(&"d".repeat(MAX_DOMAIN), b"m").is_ok());

    // a certificate signed under the revocation's domain is not a certificate
    let mut tampered = cert(
        statement(Role::Payments, 2, &signer(0x71), 0, None, "k2"),
        "g1",
        &map,
    );
    let text = tampered.signed_text().unwrap();
    tampered.sig = map.sign(REVOKE_DOMAIN, text.as_bytes()).unwrap();
    assert_eq!(
        Directory::new().add_cert(&double, at(100), tampered),
        Err(CertRefusal::BadVoucherSignature)
    );
}

/// K12: a `MemorySigner` signs, `Directory::verify` returns a `Vouched` with the right role, id and generation; a
/// wrong key id is `NoSuchKey`, a flipped bit in the signature `BadSignature`.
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
    let domain = "azlin-entitlement-v2";
    let sig = pay.sign(domain, message).unwrap();
    let id = pay.key_id();
    let verify = |id: &KeyId, domain: &str, message: &[u8], sig: &Signature| {
        d.verify(Role::Payments, id, at(1_000), domain, message, sig)
    };

    let vouched = verify(&id, domain, message, &sig).unwrap();
    assert_eq!(vouched.role(), Role::Payments);
    assert_eq!(*vouched.key_id(), id);
    assert_eq!(vouched.generation(), 7);

    // a wrong key id
    assert_eq!(
        verify(&KeyId::from_bytes([0; 8]), domain, message, &sig).unwrap_err(),
        KeyRefusal::NoSuchKey
    );
    // a flipped bit anywhere in the signature
    for bit in (0..512).step_by(37).chain([0, 511]) {
        let mut bytes = *sig.as_bytes();
        bytes[bit / 8] ^= 1 << (bit % 8);
        assert_eq!(
            verify(&id, domain, message, &Signature::from_bytes(bytes)).unwrap_err(),
            KeyRefusal::BadSignature,
            "bit {bit}"
        );
    }
    // a flipped bit of the message, another domain
    assert_eq!(
        verify(&id, domain, b"entitlement byteS", &sig).unwrap_err(),
        KeyRefusal::BadSignature
    );
    assert_eq!(
        verify(&id, "azlin-other-v1", message, &sig).unwrap_err(),
        KeyRefusal::BadSignature
    );
    // another key's signature under this key's id: the directory checks with ITS key, never the signer's claim
    let other = signer(0x71);
    let theirs = other.sign(domain, message).unwrap();
    assert_eq!(
        verify(&id, domain, message, &theirs).unwrap_err(),
        KeyRefusal::BadSignature
    );

    // the signer: its id is its key's id, it is deterministic, it works behind a trait object, and its Debug
    // shows no seed
    assert_eq!(pay.key_id(), pay.public_key().id());
    let dynamic: &dyn KeySigner = &pay;
    assert_eq!(dynamic.key_id(), id);
    assert_eq!(dynamic.sign(domain, message).unwrap(), sig);
    let shown = format!("{pay:?}");
    assert!(shown.contains(&id.to_hex()), "{shown}");
    assert!(!shown.contains("7070"), "{shown}");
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
    let sig = key.sign("azlin-test-v1", b"m").unwrap();
    let id = key.key_id();
    for time in [9, 20, 21] {
        assert!(
            d.verify(Role::Operator, &id, at(time), "azlin-test-v1", b"m", &sig)
                .is_err(),
            "outside the window at {time}: no Vouched"
        );
    }
    assert!(d
        .verify(Role::Operator, &id, at(10), "azlin-test-v1", b"x", &sig)
        .is_err());
    let vouched = d
        .verify(Role::Operator, &id, at(10), "azlin-test-v1", b"m", &sig)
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
        seen: RefCell<Vec<(String, Vec<u8>)>>,
        inner: MemorySigner,
    }
    impl KeySigner for Recording {
        fn key_id(&self) -> KeyId {
            self.inner.key_id()
        }
        fn sign(&self, domain: &str, message: &[u8]) -> Result<Signature, SignError> {
            self.seen
                .borrow_mut()
                .push((domain.to_owned(), message.to_vec()));
            self.inner.sign(domain, message)
        }
    }
    let recording = Recording {
        seen: RefCell::new(Vec::new()),
        inner: signer(MAP),
    };
    let st = statement(Role::Payments, 1, &signer(0x70), 5, None, "k");
    let issued = Cert::issue(st, map_id("g1"), &recording).unwrap();
    let revoked = crate::Revocation::issue(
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
        fn key_id(&self) -> KeyId {
            KeyId::from_bytes([0; 8])
        }
        fn sign(&self, _domain: &str, _message: &[u8]) -> Result<Signature, SignError> {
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
