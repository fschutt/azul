//! N10 and N11: the signature covers every field of a draft, and only a payments key of the map verifies.
//! Every test enters through `sign`; the check is the registry's own, `azlin_creds::verify_entitlement`.

use azlin_creds::{
    sign_entitlement, verify_entitlement, EntitlementClaims, EntitlementError, EntitlementFor,
    SignError as KeySignError, SignOrder, SignedEntitlement,
};
use azlin_keys::{Secret, Span};
use azlin_regbase::{LeaderTime, MetaGroupId, SignatureSet, SignerPublic};
use azlin_seams::ByteCount;

use super::*;
use crate::{
    sign, DraftError, Enqueued, EntitlementDraft, Issued, Issuer, MemOutbox, NotIssued, Outbox,
    OutboxConfig, PaymentsKey, SignError,
};

/// The first second of day `n`: a registry's clock.
fn on(n: u32) -> LeaderTime {
    day(n).start().start()
}

fn verdict(entitlement: &Issued, map: &AnchorSet, now: LeaderTime) -> Result<(), EntitlementError> {
    verify_entitlement(entitlement.paper(), map, now).map(|_| ())
}

fn sample() -> EntitlementDraft {
    EntitlementDraft {
        account: acct(1),
        kind: AccountKind::Team,
        seats: 25,
        quota: ByteSize::gb(5_000),
        retention: Days::new(90),
        features: features(&["audit", "sso", "team"]),
        period_until: Some(day(2000)),
        state: EntitlementState::Active,
        regions_allowed: regions(&[1, 2, 3]),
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
                kind: AccountKind::Business,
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
                features: features(&["audit", "sso"]),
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
                state: EntitlementState::Lapsed,
                ..d.clone()
            },
        ),
        (
            "regions_allowed",
            EntitlementDraft {
                regions_allowed: regions(&[1, 2]),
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
fn the_claims_say_what_the_draft_says() {
    // exhaustive: a field added to the claims breaks this line
    let EntitlementClaims {
        whom,
        kind,
        seats,
        quota,
        retention,
        features: names,
        period_until,
        state,
        regions_allowed,
        issued_at,
        version,
    } = sample().claims();
    assert_eq!(whom, EntitlementFor::Account(acct(1)));
    assert_eq!((kind, seats, version), (AccountKind::Team, 25, 7));
    assert_eq!(quota, ByteCount::new(5_000_000_000_000));
    assert_eq!(retention, Span::days(90));
    assert_eq!(names, features(&["team", "sso", "audit"]));
    assert_eq!(regions_allowed, regions(&[3, 2, 1]));
    assert_eq!(state, EntitlementState::Active);
    // a day is its first second
    assert_eq!(issued_at.start().as_secs(), 1500 * 86_400);
    assert_eq!(
        period_until.map(|end| end.start().as_secs()),
        Some(2000 * 86_400)
    );
    // no end stays no end, and is not the day 0
    let endless = EntitlementDraft {
        period_until: None,
        ..sample()
    };
    assert_eq!(endless.claims().period_until, None);
}

#[test]
fn n10_signing_covers_every_field() {
    let pay = signer(1);
    let map = anchors(vec![window(&pay, 1000, None)]);
    let d = sample();
    let signed = sign(&d, &pay, &mut random(1)).unwrap();
    assert_eq!(
        (signed.account(), signed.version(), signed.issued_at()),
        (d.account, 7, day(1500))
    );
    assert_eq!(*signed.paper().key(), pay.public().id());
    assert_eq!(verdict(&signed, &map, on(1501)), Ok(()));

    // every field of the draft is in the bytes, and the signature of the old bytes is no signature of the new
    let mut names = Vec::new();
    for (name, changed) in variants(&d) {
        let forged = SignedEntitlement::from_parts(
            changed.claims(),
            *signed.paper().key(),
            signed.paper().signature().clone(),
        )
        .unwrap();
        assert_ne!(
            forged.payload(),
            signed.paper().payload(),
            "changing {name} must change the signed bytes"
        );
        assert_eq!(
            verify_entitlement(&forged, &map, on(1501)).map(|_| ()),
            Err(EntitlementError::BadSignature),
            "changing {name} must break the signature"
        );
        let resigned = sign(&changed, &pay, &mut random(2)).unwrap();
        assert_eq!(verdict(&resigned, &map, on(1501)), Ok(()), "{name}");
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
fn n10_the_bytes_of_a_draft_have_one_spelling_and_a_second_signing_is_a_repeat() {
    let pay = signer(1);
    let map = anchors(vec![window(&pay, 1000, None)]);
    let mut drawn = random(3);
    let a = sign(&sample(), &pay, &mut drawn).unwrap();
    let b = sign(&sample(), &pay, &mut drawn).unwrap();
    assert!(a.says_the_same(&b));
    // the post-quantum signature takes random bytes: the second signature is another one, and both verify
    assert_ne!(a, b);
    assert_eq!(verdict(&a, &map, on(1501)), Ok(()));
    assert_eq!(verdict(&b, &map, on(1501)), Ok(()));
    // a draft that is handed over twice (the service stopped before its mark) is queued once
    let mut queue = Outbox::new(MemOutbox::new(), OutboxConfig::default()).unwrap();
    assert_eq!(queue.enqueue(secs(0), a.clone()), Ok(Enqueued::Queued));
    assert_eq!(queue.enqueue(secs(1), b), Ok(Enqueued::AlreadyQueued));
    assert_eq!(queue.due(secs(1), 10).unwrap(), vec![a]);
}

#[test]
fn n10_a_draft_that_may_not_be_signed_makes_no_entitlement() {
    let zero = EntitlementDraft {
        version: 0,
        ..sample()
    };
    assert_eq!(
        sign(&zero, &signer(1), &mut random(1)),
        Err(SignError::Draft(DraftError::VersionZero))
    );
}

/// A holder of a key that does not sign the way it should.
enum BadHolder {
    /// The person at the prompt says no.
    Declines(SeedSigner),
    /// It says it is one key and signs with another.
    SignsWithAnother(SeedSigner, SeedSigner),
}

impl Signer for BadHolder {
    fn public(&self) -> SignerPublic {
        match self {
            BadHolder::Declines(key) | BadHolder::SignsWithAnother(key, _) => key.public(),
        }
    }

    fn sign(&self, order: &SignOrder, ent: &mut dyn Entropy) -> Result<SignatureSet, KeySignError> {
        match self {
            BadHolder::Declines(_) => Err(KeySignError::Refused),
            BadHolder::SignsWithAnother(_, other) => other.sign(order, ent),
        }
    }
}

#[test]
fn n10_a_holder_that_declines_or_signs_with_another_key_makes_no_entitlement() {
    for (holder, why) in [
        (
            BadHolder::Declines(signer(1)),
            EntitlementError::Sign(KeySignError::Refused),
        ),
        (
            BadHolder::SignsWithAnother(signer(1), signer(2)),
            EntitlementError::SignerFault,
        ),
    ] {
        assert_eq!(
            sign(&sample(), &holder, &mut random(1)),
            Err(SignError::Entitlement(why))
        );
    }
}

#[test]
fn n11_only_a_payments_key_of_the_map_verifies() {
    let old = signer(1); // the payments key until day 1600
    let new = signer(2); // the payments key from day 1590 on
    let group = signer(3); // the identity key of a metadata group
    let stolen = signer(4); // a payments key, revoked from day 1550 on
    let stranger = signer(5); // in no map
    let map = AnchorSet {
        identity: vec![(MetaGroupId::FIRST, window(&group, 0, None))],
        ..anchors(vec![
            window(&old, 1000, Some(1600)),
            window(&new, 1590, None),
            KeyWindow {
                revoked_from: Some(on(1550)),
                ..window(&stolen, 1000, None)
            },
        ])
    };
    let by = |who: &SeedSigner, issued: u32| {
        let draft = EntitlementDraft {
            issued_at: day(issued),
            ..sample()
        };
        verdict(
            &sign(&draft, who, &mut random(1)).unwrap(),
            &map,
            on(10_000),
        )
    };
    // the payments key verifies, and what it signed in its time stays good after it was replaced
    assert_eq!(by(&old, 1500), Ok(()));
    // the key of a group does not, however good it is for the papers of the group, and a stranger's does not
    assert_eq!(by(&group, 1500), Err(EntitlementError::UnknownKey));
    assert_eq!(by(&stranger, 1500), Err(EntitlementError::UnknownKey));
    // around the change of the key: both on the days they share, then only the new one
    assert_eq!((by(&old, 1595), by(&new, 1595)), (Ok(()), Ok(())));
    assert_eq!(by(&old, 1600), Err(EntitlementError::KeyWindow));
    assert_eq!(by(&new, 1589), Err(EntitlementError::KeyWindow));
    // a revoked key: from the day of the revocation on
    assert_eq!(by(&stolen, 1549), Ok(()));
    assert_eq!(by(&stolen, 1550), Err(EntitlementError::Revoked));
}

#[test]
fn n11_a_program_that_has_the_key_at_hand_issues_through_the_same_call() {
    // AzCtl's `account invite` signs an Invited draft with the payments key: `PaymentsKey`
    let book = book();
    let mut l = ledger(&book);
    let draft = l
        .apply(day(1000), invite(1, "B10", Some(2000)))
        .unwrap()
        .draft
        .unwrap();
    let pay = signer(1);
    let map = anchors(vec![window(&pay, 100, None)]);
    let signed = PaymentsKey {
        signer: &pay,
        random: &mut random(1),
    }
    .issue(&draft)
    .unwrap();
    assert_eq!(verdict(&signed, &map, on(1001)), Ok(()));
    assert_eq!((signed.account(), signed.version()), (acct(1), 1));
}

#[test]
fn an_entitlement_reads_back_from_its_row_and_an_invitation_is_none_of_an_account() {
    let pay = signer(1);
    let signed = sign(&sample(), &pay, &mut random(1)).unwrap();
    let row = signed.paper().encode().unwrap();
    assert_eq!(Issued::decode(&row), Ok(signed));
    // a row that was cut off is an error, never an entitlement
    assert!(matches!(
        Issued::decode(&row[..row.len() - 1]),
        Err(NotIssued::Malformed(_))
    ));
    // an invitation is good for whoever shows its secret first: it has no account to queue it under
    let invitation = sign_entitlement(
        &pay,
        EntitlementClaims {
            whom: EntitlementFor::who_shows(&Secret::from_bytes([7; 32])),
            ..sample().claims()
        },
        &mut random(1),
    )
    .unwrap();
    assert_eq!(Issued::of(invitation), Err(NotIssued::NotForAnAccount));
}
