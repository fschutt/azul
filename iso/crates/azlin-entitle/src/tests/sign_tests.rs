//! N10 and N11: signing covers every field and the domain, and only a payments key the map key vouches for verifies.
//! Every test enters through `sign` and `verify_signed` (keycert's `Directory::verify` underneath).

use azlin_keycert::{KeyRefusal, SignError as KeySignError, SignerId};

use super::*;
use crate::{
    sign, verify_signed, Canon, CanonError, DraftError, Enqueued, EntState, EntitlementDraft,
    MemOutbox, Outbox, OutboxConfig, ProvisionalCanon, SignError, ENTITLEMENT_DOMAIN, MAX_SIGNED,
};

fn sample() -> EntitlementDraft {
    EntitlementDraft {
        account: acct(1),
        kind: Kind::Team,
        seats: 25,
        quota: ByteSize::gb(5_000),
        retention: Days::new(90),
        features: Features::new(["audit", "sso", "team"]).unwrap(),
        period_until: Some(day(2000)),
        state: EntState::Active,
        regions_allowed: Regions::new([1, 2, 3]).unwrap(),
        issued_at: day(1500),
        version: 7,
    }
}

/// The draft with one field changed, for each field (the period twice: another day and none).
fn variants(d: &EntitlementDraft) -> Vec<(&'static str, EntitlementDraft)> {
    // exhaustive: a field added to or removed from the draft breaks this line
    let EntitlementDraft {
        account: _,
        kind: _,
        seats: _,
        quota: _,
        retention: _,
        features: _,
        period_until: _,
        state: _,
        regions_allowed: _,
        issued_at: _,
        version: _,
    } = d;
    vec![
        (
            "account",
            EntitlementDraft {
                account: acct(2),
                ..d.clone()
            },
        ),
        (
            "kind",
            EntitlementDraft {
                kind: Kind::Business,
                ..d.clone()
            },
        ),
        (
            "seats",
            EntitlementDraft {
                seats: 26,
                ..d.clone()
            },
        ),
        (
            "quota",
            EntitlementDraft {
                quota: ByteSize::new(d.quota.get() + 1),
                ..d.clone()
            },
        ),
        (
            "retention",
            EntitlementDraft {
                retention: Days::new(91),
                ..d.clone()
            },
        ),
        (
            "features",
            EntitlementDraft {
                features: Features::new(["audit", "sso"]).unwrap(),
                ..d.clone()
            },
        ),
        (
            "period_until",
            EntitlementDraft {
                period_until: Some(day(2001)),
                ..d.clone()
            },
        ),
        (
            "period_until",
            EntitlementDraft {
                period_until: None,
                ..d.clone()
            },
        ),
        (
            "state",
            EntitlementDraft {
                state: EntState::Lapsed,
                ..d.clone()
            },
        ),
        (
            "regions_allowed",
            EntitlementDraft {
                regions_allowed: Regions::new([1, 2]).unwrap(),
                ..d.clone()
            },
        ),
        (
            "issued_at",
            EntitlementDraft {
                issued_at: day(1501),
                ..d.clone()
            },
        ),
        (
            "version",
            EntitlementDraft {
                version: 8,
                ..d.clone()
            },
        ),
    ]
}

#[test]
fn n10_signing_covers_every_field() {
    let map = signer(9);
    let pay = signer(1);
    let dir = directory(
        &map,
        vec![statement(Role::Payments, 1, &pay, 100, None, "payments-1")],
        vec![],
    );
    let d = sample();
    let signed = sign(&d, &ProvisionalCanon, &pay).unwrap();
    assert_eq!(
        (signed.account, signed.version, signed.issued_at, signed.key),
        (d.account, 7, day(1500), pay.key_id())
    );
    verify_signed(&signed, &dir, at(1000)).unwrap();

    // every field of the draft is in the bytes, and the signature of the old bytes is no signature of the new
    let mut names = Vec::new();
    for (name, changed) in variants(&d) {
        let other = ProvisionalCanon.signing_bytes(&changed).unwrap();
        assert_ne!(
            other, signed.bytes,
            "changing {name} must change the signed bytes"
        );
        let verdict = dir.verify(
            Role::Payments,
            &signed.key,
            at(1000),
            &ENTITLEMENT_DOMAIN,
            &other,
            &signed.sig,
        );
        assert_eq!(
            verdict.err(),
            Some(KeyRefusal::BadSignature),
            "changing {name} must break the signature"
        );
        let resigned = sign(&changed, &ProvisionalCanon, &pay).unwrap();
        verify_signed(&resigned, &dir, at(1000)).unwrap();
        if names.last() != Some(&name) {
            names.push(name);
        }
    }
    assert_eq!(
        names,
        EntitlementDraft::FIELDS.to_vec(),
        "a test for every field of the draft, in the draft's order"
    );
}

#[test]
fn n10_the_domain_is_inside_the_signed_bytes() {
    let map = signer(9);
    let pay = signer(1);
    let dir = directory(
        &map,
        vec![statement(Role::Payments, 1, &pay, 100, None, "payments-1")],
        vec![],
    );
    let signed = sign(&sample(), &ProvisionalCanon, &pay).unwrap();
    assert_eq!(ENTITLEMENT_DOMAIN.as_str(), "azlin-entitlement-v2");
    // the signer framed domain || 0x00 || bytes: the same bytes under any other domain do not verify
    let framed = signing_input(&ENTITLEMENT_DOMAIN, &signed.bytes);
    assert!(framed.starts_with(b"azlin-entitlement-v2\0"));
    assert_eq!(&framed[21..], signed.bytes.as_slice());
    for other in [
        "azlin-entitlement-v1",
        "azlin-credential-v2",
        "azlin-team-log-v1",
        "azlin-entitlement-v",
    ] {
        let verdict = dir.verify(
            Role::Payments,
            &signed.key,
            at(1000),
            &Domain::new(other),
            &signed.bytes,
            &signed.sig,
        );
        assert_eq!(
            verdict.err(),
            Some(KeyRefusal::BadSignature),
            "under {other}"
        );
    }
    // a boundary moved between the domain and the message does not verify either
    let verdict = dir.verify(
        Role::Payments,
        &signed.key,
        at(1000),
        &Domain::new("azlin-entitlement-v"),
        &[b"2".as_slice(), &signed.bytes].concat(),
        &signed.sig,
    );
    assert_eq!(verdict.err(), Some(KeyRefusal::BadSignature));
}

#[test]
fn n10_the_bytes_of_a_draft_have_one_spelling_and_a_second_signing_is_a_repeat() {
    let map = signer(9);
    let pay = signer(1);
    let dir = directory(
        &map,
        vec![statement(Role::Payments, 1, &pay, 100, None, "payments-1")],
        vec![],
    );
    let a = sign(&sample(), &ProvisionalCanon, &pay).unwrap();
    let b = sign(&sample(), &ProvisionalCanon, &pay).unwrap();
    assert_eq!((&a.bytes, a.key), (&b.bytes, b.key));
    // the post-quantum signature takes random bytes: the second signature is another one, and both verify
    assert_ne!(a.sig, b.sig);
    verify_signed(&a, &dir, at(1000)).unwrap();
    verify_signed(&b, &dir, at(1000)).unwrap();
    // a draft that is handed over twice (the service stopped before its mark) is queued once
    let mut queue = Outbox::new(MemOutbox::new(), OutboxConfig::default()).unwrap();
    assert_eq!(queue.enqueue(secs(0), a.clone()), Ok(Enqueued::Queued));
    assert_eq!(queue.enqueue(secs(1), b), Ok(Enqueued::AlreadyQueued));
    assert_eq!(queue.due(secs(1), 10).unwrap(), vec![a]);
    // the features are a set: two spellings of it are one value
    let one = EntitlementDraft {
        features: Features::new(["team", "audit", "sso", "audit"]).unwrap(),
        ..sample()
    };
    assert_eq!(one, sample());
    assert_eq!(
        ProvisionalCanon.signing_bytes(&one).unwrap(),
        ProvisionalCanon.signing_bytes(&sample()).unwrap()
    );
}

#[test]
fn n10_a_draft_that_may_not_be_signed_or_a_signer_that_declines_makes_no_entitlement() {
    let pay = signer(1);
    let zero = EntitlementDraft {
        version: 0,
        ..sample()
    };
    assert_eq!(
        sign(&zero, &ProvisionalCanon, &pay),
        Err(SignError::Draft(DraftError::VersionZero))
    );

    struct Declining;
    impl azlin_keycert::KeySigner for Declining {
        fn key_id(&self) -> SignerId {
            SignerId::from_bytes([0; SignerId::LEN])
        }
        fn sign(&self, _: &Domain, _: &[u8]) -> Result<SignatureSet, KeySignError> {
            Err(KeySignError::Declined)
        }
    }
    assert_eq!(
        sign(&sample(), &ProvisionalCanon, &Declining),
        Err(SignError::Signer(KeySignError::Declined))
    );

    struct Broken;
    impl Canon for Broken {
        fn signing_bytes(&self, _: &EntitlementDraft) -> Result<Vec<u8>, CanonError> {
            Err(CanonError::TooLong)
        }
    }
    assert_eq!(
        sign(&sample(), &Broken, &pay),
        Err(SignError::Canon(CanonError::TooLong))
    );

    struct Huge;
    impl Canon for Huge {
        fn signing_bytes(&self, _: &EntitlementDraft) -> Result<Vec<u8>, CanonError> {
            Ok(vec![0; MAX_SIGNED.to_usize() + 1])
        }
    }
    assert_eq!(sign(&sample(), &Huge, &pay), Err(SignError::TooLarge));
}

#[test]
fn n11_only_the_payments_key_signs() {
    const T: i64 = 1_000_000;
    let map = signer(9);
    let old = signer(1); // payments generation 1: until T
    let new = signer(2); // payments generation 2: from T - 1 h
    let ops = signer(3); // an operator key
    let stolen = signer(4); // a payments key, revoked from second 500
    let stranger = signer(5); // vouched for by nobody
    let dir = directory(
        &map,
        vec![
            statement(Role::Payments, 1, &old, 100, Some(T), "payments-1"),
            statement(Role::Payments, 2, &new, T - 3600, None, "payments-2"),
            statement(Role::Operator, 1, &ops, 100, None, "ops"),
            statement(Role::Payments, 3, &stolen, 100, None, "payments-3"),
        ],
        vec![(Role::Payments, &stolen, 500)],
    );
    let draft = sample();
    let by = |who: &MemorySigner| sign(&draft, &ProvisionalCanon, who).unwrap();

    // the payments key signs
    verify_signed(&by(&old), &dir, at(1000)).unwrap();

    // an operator-role key does not, however valid it is in its own role
    let verdict = verify_signed(&by(&ops), &dir, at(1000));
    assert_eq!(verdict.err(), Some(KeyRefusal::NoSuchKey));
    // a key nobody vouches for does not
    assert_eq!(
        verify_signed(&by(&stranger), &dir, at(1000)).err(),
        Some(KeyRefusal::NoSuchKey)
    );

    // a retired key (outside its window) does not, and a not yet valid one does not
    assert_eq!(
        verify_signed(&by(&old), &dir, at(T)).err(),
        Some(KeyRefusal::Expired)
    );
    assert_eq!(
        verify_signed(&by(&new), &dir, at(1000)).err(),
        Some(KeyRefusal::NotYetValid)
    );
    assert_eq!(
        verify_signed(&by(&old), &dir, at(50)).err(),
        Some(KeyRefusal::NotYetValid)
    );

    // a revoked key does not, from the second of the revocation on; before it, it still does (retroactive by design)
    assert_eq!(
        verify_signed(&by(&stolen), &dir, at(500)).err(),
        Some(KeyRefusal::Revoked)
    );
    assert_eq!(
        verify_signed(&by(&stolen), &dir, at(9_999)).err(),
        Some(KeyRefusal::Revoked)
    );
    verify_signed(&by(&stolen), &dir, at(499)).unwrap();

    // a rotation: the old key until T and the new from T - 1 h verify both inside the overlap
    let inside = T - 1800;
    verify_signed(&by(&old), &dir, at(inside)).unwrap();
    verify_signed(&by(&new), &dir, at(inside)).unwrap();
    // after T only the new one
    assert_eq!(
        verify_signed(&by(&old), &dir, at(T + 1)).err(),
        Some(KeyRefusal::Expired)
    );
    verify_signed(&by(&new), &dir, at(T + 1)).unwrap();
}

#[test]
fn n11_the_same_code_path_signs_for_the_payments_service_and_for_azctl() {
    // AzCtl's `account invite` signs an Invited draft with the payments key from the Keychain: `sign`, the same function
    let book = book();
    let mut l = ledger(&book);
    let draft = l
        .apply(day(1000), invite(1, "B10", Some(2000)))
        .unwrap()
        .draft
        .unwrap();
    let map = signer(9);
    let pay = signer(1);
    let dir = directory(
        &map,
        vec![statement(Role::Payments, 1, &pay, 100, None, "payments-1")],
        vec![],
    );
    let signed = sign(&draft, &ProvisionalCanon, &pay).unwrap();
    verify_signed(&signed, &dir, at(1000)).unwrap();
    assert_eq!((signed.account, signed.version), (acct(1), 1));
}

#[test]
fn n10_the_provisional_layout_is_the_documented_one() {
    // written from the layout in the documentation of `ProvisionalCanon`, not from its code
    let mut want: Vec<u8> = vec![1]; // the format byte
    want.extend_from_slice(&[1u8; 16]); // the account
    want.push(2); // kind: team
    want.extend_from_slice(&25u32.to_be_bytes()); // seats
    want.extend_from_slice(&5_000_000_000_000u64.to_be_bytes()); // 5,000 GB
    want.extend_from_slice(&90u32.to_be_bytes()); // retention
    want.extend_from_slice(&3u16.to_be_bytes()); // three features, sorted
    for name in ["audit", "sso", "team"] {
        want.push(u8::try_from(name.len()).unwrap());
        want.extend_from_slice(name.as_bytes());
    }
    let tail = |period: &[u8], state: u8| {
        let mut tail = period.to_vec();
        tail.push(state); // 0: active, 1: lapsed
        tail.extend_from_slice(&3u16.to_be_bytes()); // three regions
        for region in [1u16, 2, 3] {
            tail.extend_from_slice(&region.to_be_bytes());
        }
        tail.extend_from_slice(&1500u32.to_be_bytes()); // issued_at
        tail.extend_from_slice(&7u64.to_be_bytes()); // version
        tail
    };
    let mut with_period = want.clone();
    with_period.extend(tail(&[&[1u8][..], &2000u32.to_be_bytes()].concat(), 0));
    assert_eq!(
        ProvisionalCanon.signing_bytes(&sample()).unwrap(),
        with_period
    );

    // the state word is one byte of its own: lapsed is 1
    let mut lapsed = want.clone();
    lapsed.extend(tail(&[&[1u8][..], &2000u32.to_be_bytes()].concat(), 1));
    let draft = EntitlementDraft {
        state: EntState::Lapsed,
        ..sample()
    };
    assert_eq!(ProvisionalCanon.signing_bytes(&draft).unwrap(), lapsed);

    // no end: a single 0 where the period stood
    let mut no_period = want;
    no_period.extend(tail(&[0u8], 0));
    let draft = EntitlementDraft {
        period_until: None,
        ..sample()
    };
    assert_eq!(ProvisionalCanon.signing_bytes(&draft).unwrap(), no_period);
}
