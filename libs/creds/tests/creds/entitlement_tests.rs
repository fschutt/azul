//! S9E-09 `an_entitlement_is_valid_for_the_key_of_its_day` [M] (planning/architecture.md section 2.4,
//! COMMANDS2 `keys rotate payments`: "entitlements signed by the old key stay valid until they expire"),
//! the entitlement half of S9E-02, S9E-08 and S9E-18, and the guards that keep the rule from being a
//! hole: a key staged for the future cannot sign into its window, and the verified value hands the
//! registry the key and the day.

use azlin_cbor::{encode, IntMapBuilder, ShapeError, Value};
use azlin_creds::{
    sign_entitlement, verify_entitlement, Canonical, CanonicalError, EntitlementClaims,
    EntitlementError, EntitlementFor, SignError, SignOrder, SignedEntitlement, Signer, WireError,
    ENTITLEMENT_V3, ISSUE_SKEW,
};
use azlin_keys::{Entropy, Secret};
use azlin_regbase::{
    AccountKind, AnchorSet, DayStart, EntitlementState, Features, KeyWindow, LeaderTime, RegionId,
    RegionSet, SignatureSet, SignerPublic, SmallText,
};
use azlin_seams::ByteCount;

use crate::support::*;

const DAY: u64 = 86_400;

fn day(n: u64) -> DayStart {
    DayStart::from_start(at(n * DAY)).expect("a day start")
}

fn features(words: &[&str]) -> Features {
    Features::new(
        words
            .iter()
            .map(|w| SmallText::new(w).expect("a word"))
            .collect(),
    )
    .expect("features")
}

fn claims(issued_day: u64) -> EntitlementClaims {
    EntitlementClaims {
        whom: EntitlementFor::Account(ACCOUNT),
        kind: AccountKind::Team,
        seats: 25,
        quota: ByteCount::gib(500),
        retention: azlin_keys::Span::days(90),
        features: features(&["audit", "sso", "team"]),
        period_until: Some(day(issued_day + 30)),
        state: EntitlementState::Active,
        regions_allowed: RegionSet::new(vec![RegionId::new(1), RegionId::new(3)]).expect("regions"),
        issued_at: day(issued_day),
        version: 7,
    }
}

/// Anchors of a payments-key rotation at day D = 100: the old key A (seed 41) until D, the new key B
/// (seed 42) from D.
fn rotated() -> AnchorSet {
    let a = signer(41);
    let b = signer(42);
    AnchorSet {
        payments: vec![
            KeyWindow {
                public: a.public(),
                not_before: at(0),
                not_after: Some(at(100 * DAY)),
                revoked_from: None,
            },
            KeyWindow {
                public: b.public(),
                not_before: at(100 * DAY),
                not_after: None,
                revoked_from: None,
            },
        ],
        operator: Vec::new(),
        identity: Vec::new(),
        from: from_map(3),
    }
}

fn after(day_number: u64) -> LeaderTime {
    at(day_number * DAY + 10)
}

#[test]
fn s9e_09_an_entitlement_round_trips_and_verifies() {
    let a = signer(41);
    let signed = sign_entitlement(&a, claims(90), &mut ent()).expect("signs");
    let verified = verify_entitlement(&signed, &rotated(), after(90))
        .expect("verifies")
        .for_account(ACCOUNT)
        .expect("for this account");
    let c = claims(90);
    assert_eq!(verified.whom(), c.whom);
    assert_eq!(verified.kind(), c.kind);
    assert_eq!(verified.seats(), c.seats);
    assert_eq!(verified.quota(), c.quota);
    assert_eq!(verified.retention(), c.retention);
    assert_eq!(verified.features(), &c.features);
    assert_eq!(verified.period_until(), c.period_until);
    assert_eq!(verified.state(), c.state);
    assert_eq!(verified.regions_allowed(), &c.regions_allowed);
    assert_eq!(verified.issued_at(), c.issued_at);
    assert_eq!(verified.version(), 7);
    assert_eq!(verified.key(), &a.public().id());
    // The bytes the registry stores round trip, and read back verify.
    let bytes = signed.encode().expect("encodes");
    let again = SignedEntitlement::decode(&bytes).expect("decodes");
    assert_eq!(again, signed);
    assert_eq!(again.encode().expect("again"), bytes);
    assert!(verify_entitlement(&again, &rotated(), after(90)).is_ok());
}

#[test]
fn s9e_09_the_old_key_signs_for_the_days_before_its_window_ends() {
    let a = signer(41);
    // Signed by A on day 99 (the last day of its window): verifies well AFTER the rotation: the key is
    // tested at the day of issue, not at the moment of verification.
    let signed = sign_entitlement(&a, claims(99), &mut ent()).expect("signs");
    for now_day in [99, 100, 101, 130, 400] {
        assert!(
            verify_entitlement(&signed, &rotated(), after(now_day)).is_ok(),
            "verified on day {now_day}"
        );
    }
    // Signed by A with `issued_at` on day 100 or later: the window of A is over.
    for issued_day in [100, 101, 150] {
        let late = sign_entitlement(&a, claims(issued_day), &mut ent()).expect("signs");
        assert_eq!(
            verify_entitlement(&late, &rotated(), after(issued_day)).err(),
            Some(EntitlementError::KeyWindow),
            "A on day {issued_day}"
        );
    }
}

#[test]
fn s9e_09_the_new_key_signs_from_its_day_on_and_not_before() {
    let b = signer(42);
    let on_day = sign_entitlement(&b, claims(100), &mut ent()).expect("signs");
    assert!(verify_entitlement(&on_day, &rotated(), after(100)).is_ok());
    let before = sign_entitlement(&b, claims(99), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&before, &rotated(), after(99)).err(),
        Some(EntitlementError::KeyWindow),
        "B has no window on day 99"
    );
    // A staged key cannot sign into its future window: dated day 100, offered on day 99.
    assert_eq!(
        verify_entitlement(&on_day, &rotated(), after(99)).err(),
        Some(EntitlementError::NotYetIssued)
    );
    // The skew: 30 s before the day begins is fine, 31 s is not.
    let day_100 = 100 * DAY;
    assert!(verify_entitlement(&on_day, &rotated(), at(day_100 - ISSUE_SKEW.as_secs())).is_ok());
    assert_eq!(
        verify_entitlement(&on_day, &rotated(), at(day_100 - ISSUE_SKEW.as_secs() - 1)).err(),
        Some(EntitlementError::NotYetIssued)
    );
}

/// The new key comes at two in the afternoon. A customer who pays at three gets a paper with the date of this
/// day, and it counts at once and not only after midnight. A paper of the day before does not.
#[test]
fn a_new_payments_key_signs_papers_on_the_day_on_which_it_came() {
    let b = signer(42);
    let mut anchors = rotated();
    anchors.payments[1].not_before = at(100 * DAY + 14 * 3_600);
    let that_day = sign_entitlement(&b, claims(100), &mut ent()).expect("signs");
    assert!(verify_entitlement(&that_day, &anchors, after(100)).is_ok());
    let the_day_before = sign_entitlement(&b, claims(99), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&the_day_before, &anchors, after(100)).err(),
        Some(EntitlementError::KeyWindow)
    );
}

#[test]
fn s9e_09_an_unknown_key_and_a_revoked_key_are_refused() {
    let unknown = signer(99);
    let signed = sign_entitlement(&unknown, claims(50), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&signed, &rotated(), after(50)).err(),
        Some(EntitlementError::UnknownKey)
    );
    // A key whose window closed before the issue day (revoked): KeyWindow.
    let c = signer(43);
    let mut anchors = rotated();
    anchors.payments.push(KeyWindow {
        public: c.public(),
        not_before: at(0),
        not_after: Some(at(40 * DAY)),
        revoked_from: None,
    });
    let late = sign_entitlement(&c, claims(41), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&late, &anchors, after(41)).err(),
        Some(EntitlementError::KeyWindow)
    );
    let early = sign_entitlement(&c, claims(39), &mut ent()).expect("signs");
    assert!(verify_entitlement(&early, &anchors, after(41)).is_ok());
    // An empty anchor set refuses everything.
    assert_eq!(
        verify_entitlement(&early, &AnchorSet::empty(), after(41)).err(),
        Some(EntitlementError::UnknownKey)
    );
    // An identity key is no payments key.
    let mut identity_only = AnchorSet::empty();
    identity_only.identity.push((
        GROUP,
        KeyWindow {
            public: signer(41).public(),
            not_before: at(0),
            not_after: None,
            revoked_from: None,
        },
    ));
    assert_eq!(
        verify_entitlement(&early, &identity_only, after(41)).err(),
        Some(EntitlementError::UnknownKey)
    );
}

#[test]
fn s9e_09_a_signature_by_another_key_than_the_one_named_is_refused() {
    let a = signer(41);
    let b = signer(42);
    let signed = sign_entitlement(&a, claims(99), &mut ent()).expect("signs");
    // The same claims and signature, claiming to be B's: B has a window then? On day 99 it does not.
    let as_b =
        SignedEntitlement::from_parts(claims(99), b.public().id(), signed.signature().clone())
            .expect("built");
    assert_eq!(
        verify_entitlement(&as_b, &rotated(), after(99)).err(),
        Some(EntitlementError::KeyWindow)
    );
    // On day 100 B has a window, and A's signature is not B's.
    let a_on_100 = sign_entitlement(&a, claims(100), &mut ent()).expect("signs");
    let as_b =
        SignedEntitlement::from_parts(claims(100), b.public().id(), a_on_100.signature().clone())
            .expect("built");
    assert_eq!(
        verify_entitlement(&as_b, &rotated(), after(100)).err(),
        Some(EntitlementError::BadSignature)
    );
}

macro_rules! entitlement_table {
    ($table:ident, $exhaustive:ident { $( $field:ident => |$c:ident| $body:expr ),+ $(,)? }) => {
        fn $table() -> Vec<(&'static str, fn(&mut EntitlementClaims))> {
            vec![ $( (stringify!($field), (|$c: &mut EntitlementClaims| { $body; }) as fn(&mut EntitlementClaims)) ),+ ]
        }
        /// Adding a field to `EntitlementClaims` without adding it to the table does not compile.
        #[allow(dead_code)]
        fn $exhaustive(v: EntitlementClaims) {
            let EntitlementClaims { $( $field: _ ),+ } = v;
        }
    };
}

entitlement_table!(entitlement_mutations, entitlement_fields_are_all_listed {
    whom => |c| c.whom = EntitlementFor::who_shows(&Secret::from_bytes([0x5E; 32])),
    kind => |c| c.kind = AccountKind::Business,
    seats => |c| c.seats += 1,
    quota => |c| c.quota = ByteCount::gib(501),
    retention => |c| c.retention = azlin_keys::Span::days(91),
    features => |c| c.features = features(&["audit", "sso", "team", "escrow"]),
    period_until => |c| c.period_until = if c.period_until.is_some() { None } else { Some(day(200)) },
    state => |c| c.state = EntitlementState::Lapsed,
    regions_allowed => |c| c.regions_allowed = RegionSet::new(vec![RegionId::new(1)]).expect("regions"),
    issued_at => |c| c.issued_at = day(91),
    version => |c| c.version += 1,
});

#[test]
fn s9e_02_any_changed_entitlement_field_breaks_the_signature() {
    let a = signer(41);
    let signed = sign_entitlement(&a, claims(90), &mut ent()).expect("signs");
    let mutations = entitlement_mutations();
    assert_eq!(mutations.len(), 11, "the eleven fields of 5.11 and D-9");
    verify_entitlement(&signed, &rotated(), after(95)).expect("the control verifies");
    for (field, mutate) in mutations {
        let mut changed = claims(90);
        mutate(&mut changed);
        assert_ne!(changed, claims(90), "{field}: the mutation changes nothing");
        let forged =
            SignedEntitlement::from_parts(changed, a.public().id(), signed.signature().clone())
                .expect("the changed claims encode");
        assert_eq!(
            verify_entitlement(&forged, &rotated(), after(95)).err(),
            Some(EntitlementError::BadSignature),
            "{field} changed"
        );
    }
}

#[test]
fn s9e_08_an_entitlements_signature_is_for_its_domain_only() {
    use azlin_creds::ALL_DOMAINS;
    let a = signer(41);
    let signed = sign_entitlement(&a, claims(90), &mut ent()).expect("signs");
    let payload = claims(90).canonical_bytes().expect("bytes");
    assert_eq!(payload, signed.payload());
    for domain in ALL_DOMAINS {
        let ok = holds(domain, &payload, &a.public(), signed.signature());
        assert_eq!(ok, *domain == ENTITLEMENT_V3, "under {domain:?}");
    }
    assert_eq!(<EntitlementClaims as Canonical>::DOMAIN, ENTITLEMENT_V3);
    // The signature of a credential's or an assertion's domain over the same bytes is not an entitlement's.
    for other in [
        azlin_creds::CREDENTIAL_V3,
        azlin_creds::MEMBER_ASSERT_V2,
        azlin_creds::CREDENTIAL_CERT_V1,
    ] {
        let sig = a.over(&other, &payload);
        let forged =
            SignedEntitlement::from_parts(claims(90), a.public().id(), sig).expect("built");
        assert_eq!(
            verify_entitlement(&forged, &rotated(), after(95)).err(),
            Some(EntitlementError::BadSignature),
            "signed under {other:?}"
        );
    }
}

#[test]
fn s9e_09_the_retention_is_a_whole_number_of_days_and_the_signer_is_checked() {
    let a = signer(41);
    let mut c = claims(90);
    c.retention = azlin_keys::Span::secs(DAY + 1);
    assert_eq!(
        sign_entitlement(&a, c, &mut ent()).err(),
        Some(EntitlementError::Malformed),
        "a retention of a day and a second"
    );
    // A holder that refuses.
    struct Refusing(TestKey);
    impl Signer for Refusing {
        fn public(&self) -> SignerPublic {
            self.0.public()
        }
        fn sign(&self, _: &SignOrder, _: &mut dyn Entropy) -> Result<SignatureSet, SignError> {
            Err(SignError::Unavailable)
        }
    }
    assert_eq!(
        sign_entitlement(&Refusing(signer(41)), claims(90), &mut ent()).err(),
        Some(EntitlementError::Sign(SignError::Unavailable))
    );
    // A holder whose signature is of something else.
    struct Garbage(TestKey);
    impl Signer for Garbage {
        fn public(&self) -> SignerPublic {
            self.0.public()
        }
        fn sign(&self, order: &SignOrder, _: &mut dyn Entropy) -> Result<SignatureSet, SignError> {
            Ok(self.0.over(order.domain(), b"not what was asked"))
        }
    }
    assert_eq!(
        sign_entitlement(&Garbage(signer(41)), claims(90), &mut ent()).err(),
        Some(EntitlementError::SignerFault)
    );
}

/// The first field of an entitlement of the fixture's account.
fn for_the_account() -> Value {
    Value::Array(vec![
        Value::Uint(1),
        Value::Bytes(ACCOUNT.as_bytes().to_vec()),
    ])
}

/// The payload map of an entitlement's claims, key by key as the crate writes it.
fn payload_of(c: &EntitlementClaims) -> IntMapBuilder {
    let mut b = IntMapBuilder::new()
        .put(1, for_the_account())
        .put(2, Value::Text(c.kind.as_str().to_string()))
        .put(3, Value::Uint(u64::from(c.seats)))
        .put(4, Value::Uint(c.quota.get()))
        .put(5, Value::Uint(c.retention.as_secs() / DAY))
        .put(8, Value::Text(c.state.as_str().to_string()))
        .put(10, Value::Uint(c.issued_at.start().as_secs()))
        .put(11, Value::Uint(c.version));
    if let Some(until) = c.period_until {
        b = b.put(7, Value::Uint(until.start().as_secs()));
    }
    b
}

/// The bytes of an entitlement around arbitrary payload bytes, signed by `key` and naming it.
fn signed_bytes(key: &TestKey, payload: &[u8]) -> Vec<u8> {
    let sig = key.over(&ENTITLEMENT_V3, payload);
    let id = Value::Bytes(key.public().id().as_bytes().to_vec());
    wrapped(payload, id, sig.as_bytes())
}

/// The bytes of a signed entitlement around arbitrary features and regions values, signed by key A.
fn craft(
    features: Value,
    regions: Value,
    extra: impl Fn(IntMapBuilder) -> IntMapBuilder,
) -> Vec<u8> {
    let a = signer(41);
    let c = claims(90);
    let payload = extra(payload_of(&c).put(6, features).put(9, regions))
        .build()
        .expect("a payload");
    let payload_bytes = encode(&payload, &BIG).expect("the payload");
    signed_bytes(&a, &payload_bytes)
}

fn text(t: &str) -> Value {
    Value::Text(t.to_string())
}

#[test]
fn s9e_18_hostile_entitlements_are_refused_never_repaired() {
    let words = |ws: &[&str]| Value::Array(ws.iter().map(|w| text(w)).collect());
    let regions = |rs: &[u64]| Value::Array(rs.iter().map(|r| Value::Uint(*r)).collect());
    let none = |b: IntMapBuilder| b;
    // The control: sorted features and regions decode.
    let ok = craft(words(&["audit", "team"]), regions(&[1, 3]), none);
    assert!(SignedEntitlement::decode(&ok).is_ok());
    // Unsorted, duplicated, not machine words, too many.
    assert_eq!(
        SignedEntitlement::decode(&craft(words(&["team", "audit"]), regions(&[1]), none)).err(),
        Some(WireError::NotCanonical)
    );
    assert_eq!(
        SignedEntitlement::decode(&craft(words(&["audit", "audit"]), regions(&[1]), none)).err(),
        Some(WireError::NotCanonical)
    );
    assert_eq!(
        SignedEntitlement::decode(&craft(words(&["Audit"]), regions(&[1]), none)).err(),
        Some(WireError::Malformed),
        "a feature is a lower-case machine word"
    );
    let many: Vec<String> = (0..33).map(|i| format!("feature_{i:02}")).collect();
    let many_words = Value::Array(many.iter().map(|w| text(w)).collect());
    assert_eq!(
        SignedEntitlement::decode(&craft(many_words, regions(&[1]), none)).err(),
        Some(WireError::TooMany)
    );
    assert_eq!(
        SignedEntitlement::decode(&craft(words(&["audit"]), regions(&[3, 1]), none)).err(),
        Some(WireError::NotCanonical)
    );
    assert_eq!(
        SignedEntitlement::decode(&craft(words(&["audit"]), regions(&[1, 1]), none)).err(),
        Some(WireError::NotCanonical)
    );
    assert_eq!(
        SignedEntitlement::decode(&craft(words(&["audit"]), regions(&[70_000]), none)).err(),
        Some(WireError::OutOfRange(9))
    );
    // A feature that is not text, a region that is not a number.
    assert_eq!(
        SignedEntitlement::decode(&craft(
            Value::Array(vec![Value::Uint(1)]),
            regions(&[1]),
            none
        ))
        .err(),
        Some(WireError::Malformed)
    );
    // A period that is not a day start is refused, not rounded.
    let not_a_day = |b: IntMapBuilder| b.put(7, Value::Uint(90 * DAY + 5));
    let c = claims(90);
    let mut without_period = c.clone();
    without_period.period_until = None;
    let a = signer(41);
    let payload = not_a_day(
        payload_of(&without_period)
            .put(6, words(&["audit"]))
            .put(9, regions(&[1])),
    )
    .build()
    .expect("a payload");
    let payload_bytes = encode(&payload, &BIG).expect("the payload");
    let bytes = signed_bytes(&a, &payload_bytes);
    assert_eq!(
        SignedEntitlement::decode(&bytes).err(),
        Some(WireError::OutOfRange(7))
    );
    // An unknown state word and an unknown kind word.
    for (key, word) in [(8u64, "past_due"), (2, "enterprise")] {
        let mut payload = IntMapBuilder::new()
            .put(1, for_the_account())
            .put(3, Value::Uint(1))
            .put(4, Value::Uint(1))
            .put(5, Value::Uint(1))
            .put(6, words(&["audit"]))
            .put(9, regions(&[1]))
            .put(10, Value::Uint(90 * DAY))
            .put(11, Value::Uint(1));
        payload = if key == 8 {
            payload.put(2, text("team")).put(8, text(word))
        } else {
            payload.put(2, text(word)).put(8, text("active"))
        };
        let payload_bytes = encode(&payload.build().expect("a payload"), &BIG).expect("bytes");
        let bytes = signed_bytes(&a, &payload_bytes);
        assert_eq!(
            SignedEntitlement::decode(&bytes).err(),
            Some(WireError::UnknownWord),
            "{word}"
        );
    }
}

/// A newer payments service writes one more field, for example "not for resellers". A metadata group that does
/// not know the field does not take the paper.
#[test]
fn s9e_18_an_entitlement_with_a_field_that_nobody_knows_is_refused() {
    let words = || Value::Array(vec![text("audit")]);
    let regions = || Value::Array(vec![Value::Uint(1)]);
    assert!(SignedEntitlement::decode(&craft(words(), regions(), |b| b)).is_ok());
    let newer = craft(words(), regions(), |b| {
        b.put(60, text("a field of a newer payments service"))
    });
    assert_eq!(
        SignedEntitlement::decode(&newer).err(),
        Some(WireError::UnknownField(60))
    );
}

#[test]
fn s9e_09_a_retention_the_decoder_would_refuse_is_refused_by_the_signer() {
    let a = signer(41);
    let mut c = claims(90);
    // One day more than the largest whole number of days that fits the wire's u32.
    c.retention = azlin_keys::Span::secs((u64::from(u32::MAX) + 1) * DAY);
    assert_eq!(
        sign_entitlement(&a, c, &mut ent()).err(),
        Some(EntitlementError::Malformed)
    );
    let mut c = claims(90);
    c.retention = azlin_keys::Span::days(u32::MAX);
    let signed = sign_entitlement(&a, c, &mut ent()).expect("the largest retention signs");
    assert!(SignedEntitlement::decode(&signed.encode().expect("encodes")).is_ok());
}

/// The anchors of `rotated()` where the old key A is also REVOKED from `from_day` (its window was
/// RETIRED at day 100, as before): decision D-W1S9E3, drift row X-DELTA-W1S9E-5.
fn revoked_a(from_day: u64) -> AnchorSet {
    let mut anchors = rotated();
    anchors.payments[0].revoked_from = Some(at(from_day * DAY));
    anchors
}

#[test]
fn s9e3_a_revoked_key_signs_nothing_dated_at_or_after_its_revocation() {
    let a = signer(41);
    let anchors = revoked_a(50);
    // Dated before the revocation: the entitlement keeps its value, also long after (the retirement
    // rule as built: the day of issue decides, not the moment of the check).
    for issued_day in [0, 1, 49] {
        let signed = sign_entitlement(&a, claims(issued_day), &mut ent()).expect("signs");
        for now_day in [issued_day, 99, 100, 400] {
            assert!(
                verify_entitlement(&signed, &anchors, after(now_day)).is_ok(),
                "dated day {issued_day}, verified on day {now_day}"
            );
        }
    }
    // Dated at or after it, inside the window: an alarm, whenever it is put.
    for issued_day in [50, 51, 99] {
        let signed = sign_entitlement(&a, claims(issued_day), &mut ent()).expect("signs");
        for now_day in [issued_day, 100, 400] {
            let verdict = verify_entitlement(&signed, &anchors, after(now_day));
            assert_eq!(
                verdict.err(),
                Some(EntitlementError::Revoked),
                "dated day {issued_day}, verified on day {now_day}"
            );
        }
    }
    // Past the window of the key it is the retirement that speaks: the window is checked first.
    let late = sign_entitlement(&a, claims(100), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&late, &anchors, after(100)).err(),
        Some(EntitlementError::KeyWindow)
    );
    // The same anchors without the revocation verify every one of them: the field is what refuses.
    for issued_day in [0, 49, 50, 51, 99] {
        let signed = sign_entitlement(&a, claims(issued_day), &mut ent()).expect("signs");
        assert!(verify_entitlement(&signed, &rotated(), after(400)).is_ok());
    }
}

#[test]
fn s9e3_one_window_that_says_revoked_is_enough_and_another_keys_revocation_is_not_this_keys() {
    let a = signer(41);
    // The key A twice in the list: its plain window and a second window that says revoked from day 60.
    let mut anchors = rotated();
    anchors.payments.push(KeyWindow {
        public: a.public(),
        not_before: at(0),
        not_after: None,
        revoked_from: Some(at(60 * DAY)),
    });
    let early = sign_entitlement(&a, claims(59), &mut ent()).expect("signs");
    assert!(verify_entitlement(&early, &anchors, after(99)).is_ok());
    let inside_both = sign_entitlement(&a, claims(70), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&inside_both, &anchors, after(99)).err(),
        Some(EntitlementError::Revoked),
        "a window that says revoked refuses, whatever the other window of the key says"
    );
    // B revoked from the start of its window refuses every entitlement of B and none of A's.
    let mut b_revoked = rotated();
    b_revoked.payments[1].revoked_from = Some(at(100 * DAY));
    let b = signer(42);
    let of_b = sign_entitlement(&b, claims(100), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&of_b, &b_revoked, after(100)).err(),
        Some(EntitlementError::Revoked)
    );
    let of_a = sign_entitlement(&a, claims(90), &mut ent()).expect("signs");
    assert!(verify_entitlement(&of_a, &b_revoked, after(100)).is_ok());
}

#[test]
fn s9e3_the_revocation_is_judged_after_the_other_checks_and_after_the_signature() {
    let a = signer(41);
    let b = signer(42);
    // both keys revoked from the start of time
    let mut anchors = rotated();
    anchors.payments[0].revoked_from = Some(at(0));
    anchors.payments[1].revoked_from = Some(at(0));
    // an unknown key, a day outside the window and a day that has not begun speak first
    let unknown = sign_entitlement(&signer(99), claims(50), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&unknown, &anchors, after(50)).err(),
        Some(EntitlementError::UnknownKey)
    );
    let outside = sign_entitlement(&a, claims(100), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&outside, &anchors, after(100)).err(),
        Some(EntitlementError::KeyWindow)
    );
    let staged = sign_entitlement(&b, claims(100), &mut ent()).expect("signs");
    assert_eq!(
        verify_entitlement(&staged, &anchors, after(99)).err(),
        Some(EntitlementError::NotYetIssued)
    );
    // A forgery that names the revoked key is a forgery (no alarm); the authentic signature is the alarm.
    let by_b = sign_entitlement(&b, claims(99), &mut ent()).expect("signs");
    let forged =
        SignedEntitlement::from_parts(claims(99), a.public().id(), by_b.signature().clone())
            .expect("built");
    let verdict = verify_entitlement(&forged, &anchors, after(99)).err();
    assert_eq!(verdict, Some(EntitlementError::BadSignature));
    assert!(!verdict.is_some_and(EntitlementError::is_alarm));
    let authentic = sign_entitlement(&a, claims(99), &mut ent()).expect("signs");
    let verdict = verify_entitlement(&authentic, &anchors, after(99)).err();
    assert_eq!(verdict, Some(EntitlementError::Revoked));
    assert!(verdict.is_some_and(EntitlementError::is_alarm));
}

/// The key was stolen at noon of day 50, and the thief signs a plan in the afternoon. The paper says "day
/// 50" and no hour, like one that the payments service signed in the morning. So the whole day is refused,
/// and the service signs again what it signed in the morning.
#[test]
fn nothing_counts_from_the_day_on_which_a_payments_key_was_stolen() {
    let a = signer(41);
    let mut anchors = rotated();
    let signed = |day: u64| sign_entitlement(&a, claims(day), &mut ent()).expect("signs");
    for second in [0, 1, DAY / 2, DAY - 1] {
        anchors.payments[0].revoked_from = Some(at(50 * DAY + second));
        for day in [50, 51] {
            assert_eq!(
                verify_entitlement(&signed(day), &anchors, after(60)).err(),
                Some(EntitlementError::Revoked),
                "day {day}, stolen in second {second} of day 50"
            );
        }
        assert!(verify_entitlement(&signed(49), &anchors, after(60)).is_ok());
    }
}

/// Somebody without an account buys one, and gets an entitlement for whoever shows a secret first. It names
/// the hash of the secret, so whoever sees the paper on its way cannot use it.
#[test]
fn an_entitlement_for_whoever_shows_a_secret_names_its_hash() {
    let secret = Secret::from_bytes([0x5E; 32]);
    let whom = EntitlementFor::who_shows(&secret);
    let mut c = claims(90);
    c.whom = whom;
    let signed = sign_entitlement(&signer(41), c, &mut ent()).expect("signs");
    let genuine = || verify_entitlement(&signed, &rotated(), after(90)).expect("verifies");
    let verified = genuine()
        .for_secret(&secret, after(90))
        .expect("the secret");
    assert_eq!(verified.whom(), whom);
    assert_eq!(verified.seats(), 25);
    let bytes = signed.encode().expect("encodes");
    let shows = |part: &[u8]| bytes.windows(part.len()).any(|window| window == part);
    let hash = azlin_seams::hash48("azlin-invitation-v1", &[[0x5E; 32].as_slice()]);
    assert!(shows(hash.as_bytes()), "the hash stands in it");
    assert!(!shows(&[0x5E; 32]), "the secret does not");
    for other in [
        EntitlementFor::who_shows(&Secret::from_bytes([0x5F; 32])),
        EntitlementFor::Account(ACCOUNT),
    ] {
        assert_ne!(other, whom);
    }
    // whoever has the paper and not the secret gets no plan, and nobody gets it by naming his account
    let guess = Secret::from_bytes([0x5F; 32]);
    assert_eq!(
        genuine().for_secret(&guess, after(90)).err(),
        Some(EntitlementError::ForSomebodyElse)
    );
    assert_eq!(
        genuine().for_account(ACCOUNT).err(),
        Some(EntitlementError::ForSomebodyElse)
    );
}

/// Carl brings Anna's entitlement, which is good, for his own account.
#[test]
fn an_entitlement_gives_a_plan_to_nobody_but_its_account() {
    let signed = sign_entitlement(&signer(41), claims(90), &mut ent()).expect("signs");
    let genuine = || verify_entitlement(&signed, &rotated(), after(90)).expect("verifies");
    assert!(genuine().for_account(ACCOUNT).is_ok());
    let carl = azlin_regbase::AccountId::from_bytes([0xCA; 16]);
    assert_eq!(
        genuine().for_account(carl).err(),
        Some(EntitlementError::ForSomebodyElse)
    );
    assert_eq!(
        genuine()
            .for_secret(&Secret::from_bytes([0x5E; 32]), after(90))
            .err(),
        Some(EntitlementError::ForSomebodyElse)
    );
}

/// Somebody finds the letter with the invitation years later. Its secret is the right one and the signature
/// is good.
#[test]
fn an_invitation_opens_nothing_after_its_last_day() {
    let secret = Secret::from_bytes([0x5E; 32]);
    let mut c = claims(90);
    c.whom = EntitlementFor::who_shows(&secret);
    let over_from = c.period_until.expect("a last day");
    let signed = sign_entitlement(&signer(41), c, &mut ent()).expect("signs");
    let opened_at = |now: LeaderTime| {
        let genuine = verify_entitlement(&signed, &rotated(), now).expect("a good signature");
        let waits = genuine.waits().expect("it is an invitation");
        assert_eq!(waits.over_from, over_from);
        assert_eq!(
            EntitlementFor::FirstWhoShows(waits.secret_hash),
            signed.claims().whom
        );
        genuine.for_secret(&secret, now).map(drop)
    };
    let last = LeaderTime::from_secs(over_from.start().as_secs() - 1);
    assert_eq!(opened_at(last), Ok(()));
    for late in [over_from.start(), after(4_000)] {
        assert_eq!(opened_at(late), Err(EntitlementError::Over));
    }
    // the paper of an account waits for nobody
    let of_anna = sign_entitlement(&signer(41), claims(90), &mut ent()).expect("signs");
    let genuine = verify_entitlement(&of_anna, &rotated(), after(90)).expect("verifies");
    assert_eq!(genuine.waits(), None);
}

/// An invitation without a last day is neither signed nor read: a letter that somebody finds after years would
/// still open an account. The same for one that names the hash of nothing.
#[test]
fn an_invitation_has_a_secret_and_a_last_day() {
    let a = signer(41);
    let mut endless = claims(90);
    endless.whom = EntitlementFor::who_shows(&Secret::from_bytes([0x5E; 32]));
    assert!(endless.canonical_bytes().is_ok(), "the control");
    let mut of_nothing = endless.clone();
    of_nothing.whom = EntitlementFor::FirstWhoShows(azlin_seams::Hash48::ZERO);
    endless.period_until = None;
    for bad in [endless, of_nothing] {
        assert_eq!(bad.canonical_bytes(), Err(CanonicalError::Invitation));
        assert_eq!(
            sign_entitlement(&a, bad, &mut ent()).err(),
            Some(EntitlementError::Malformed)
        );
    }
    // an account may have a plan without an end
    let mut without_end = claims(90);
    without_end.period_until = None;
    assert!(sign_entitlement(&a, without_end, &mut ent()).is_ok());
    // and one who has the payments key and another program than ours
    let hash = EntitlementFor::who_shows(&Secret::from_bytes([0x5E; 32]));
    let EntitlementFor::FirstWhoShows(hash) = hash else {
        panic!("a secret gives a hash");
    };
    let payload = IntMapBuilder::new()
        .put(
            1,
            Value::Array(vec![Value::Uint(2), Value::Bytes(hash.as_bytes().to_vec())]),
        )
        .put(2, text("team"))
        .put(3, Value::Uint(1))
        .put(4, Value::Uint(1))
        .put(5, Value::Uint(1))
        .put(6, Value::Array(vec![text("team")]))
        .put(8, text("active"))
        .put(9, Value::Array(vec![Value::Uint(1)]))
        .put(10, Value::Uint(90 * DAY))
        .put(11, Value::Uint(1))
        .build()
        .expect("a payload");
    let payload = encode(&payload, &BIG).expect("the payload");
    assert_eq!(
        SignedEntitlement::decode(&signed_bytes(&a, &payload)).err(),
        Some(WireError::Shape(ShapeError::Missing(7)))
    );
}

/// The first field says for whom, in one of two ways. The bare account id of the form before is not one of
/// them, and such a paper is not read: nobody says that its signature is wrong.
#[test]
fn an_entitlement_says_for_whom_in_one_of_two_ways() {
    let a = signer(41);
    let list = |parts: Vec<Value>| Value::Array(parts);
    let account = || Value::Bytes(vec![0x11; 16]);
    let hash = |byte: u8| Value::Bytes(vec![byte; 48]);
    let made = |whom: Value| {
        let c = claims(90);
        let payload = IntMapBuilder::new()
            .put(1, whom)
            .put(2, text(c.kind.as_str()))
            .put(3, Value::Uint(1))
            .put(4, Value::Uint(1))
            .put(5, Value::Uint(1))
            .put(6, Value::Array(vec![text("team")]))
            .put(7, Value::Uint(120 * DAY))
            .put(8, text("active"))
            .put(9, Value::Array(vec![Value::Uint(1)]))
            .put(10, Value::Uint(90 * DAY))
            .put(11, Value::Uint(1))
            .build()
            .expect("a payload");
        let payload = encode(&payload, &BIG).expect("the payload");
        SignedEntitlement::decode(&signed_bytes(&a, &payload)).map(|e| e.claims().whom)
    };
    assert_eq!(
        made(list(vec![Value::Uint(1), account()])),
        Ok(EntitlementFor::Account(ACCOUNT))
    );
    assert_eq!(
        made(list(vec![Value::Uint(2), hash(0xC3)])),
        Ok(EntitlementFor::FirstWhoShows(
            azlin_seams::Hash48::from_bytes([0xC3; 48])
        ))
    );
    for (what, whom) in [
        ("the bare account of the form before", account()),
        ("a third way", list(vec![Value::Uint(3), account()])),
        (
            "a hash where the account belongs",
            list(vec![Value::Uint(1), hash(0xC3)]),
        ),
        (
            "an account where the hash belongs",
            list(vec![Value::Uint(2), account()]),
        ),
        ("the hash of nothing", list(vec![Value::Uint(2), hash(0)])),
        ("a way without its value", list(vec![Value::Uint(2)])),
        ("both", list(vec![Value::Uint(1), account(), hash(0xC3)])),
        ("an empty list", list(vec![])),
    ] {
        assert_eq!(made(whom), Err(WireError::Malformed), "{what}");
    }
}
