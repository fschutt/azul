//! The small value types of the crate: ids, days, features, regions, the plan table, the seen ring, the held reversals,
//! refusal words. Their bounds are the limits of 1.4 rule 4 ("every limit stated up front, a refusal at the limit"), and
//! N24, which waits for the contract.

use super::*;
use crate::{
    IdError, PendingReversals, PlanError, RefusalCode, RefusalCodeError, SeenIds, StateError,
    MAX_FEATURES, MAX_PENDING, MAX_PLANS, MAX_REGIONS, MAX_SEEN, MAX_TIER_ID,
};

#[test]
fn a_tier_id_is_a_short_plain_name() {
    for good in ["1TB", "500GB", "team-5tb", "p.1_x", "A"] {
        assert_eq!(TierId::new(good).unwrap().as_str(), good);
    }
    assert_eq!(TierId::new(""), Err(IdError::TierLength));
    assert_eq!(
        TierId::new(&"x".repeat(MAX_TIER_ID + 1)),
        Err(IdError::TierLength)
    );
    assert!(TierId::new(&"x".repeat(MAX_TIER_ID)).is_ok());
    for bad in ["a b", "a/b", "tier\n", "ü", "a;b", "a\u{0}"] {
        assert_eq!(TierId::new(bad), Err(IdError::TierChar), "{bad:?}");
    }
}

#[test]
fn a_day_counts_days_since_1970_and_maps_to_the_start_of_the_day() {
    assert_eq!(Day::of(UnixSecs::<AnyClock>::new(0)), Some(day(0)));
    assert_eq!(Day::of(UnixSecs::<AnyClock>::new(86_399)), Some(day(0)));
    assert_eq!(Day::of(UnixSecs::<AnyClock>::new(86_400)), Some(day(1)));
    assert_eq!(
        Day::of(UnixSecs::<AnyClock>::new(-1)),
        None,
        "before 1970 is no day"
    );
    assert_eq!(
        Day::of(UnixSecs::<AnyClock>::new(i64::MAX)),
        None,
        "past the last day that fits"
    );
    assert_eq!(day(20_000).start().get(), 20_000 * 86_400);
    assert_eq!(Day::of(day(20_000).start()), Some(day(20_000)));
    assert_eq!(day(10).plus(Days::new(5)), Some(day(15)));
    assert_eq!(day(u32::MAX).plus(Days::new(1)), None);
    assert_eq!(day(10).saturating_minus(Days::new(30)), day(0));
    assert_eq!(day(15).since(day(10)), Some(Days::new(5)));
    assert_eq!(day(10).since(day(15)), None);
}

#[test]
fn features_are_a_sorted_set_that_keeps_unknown_names() {
    let f = Features::new(["team", "audit", "x_new_thing", "audit"]).unwrap();
    assert_eq!(
        f.iter().collect::<Vec<_>>(),
        vec!["audit", "team", "x_new_thing"]
    );
    assert!(f.contains("x_new_thing") && !f.contains("sso"));
    assert_eq!(
        Features::new(["a"]).unwrap(),
        Features::new(["a", "a"]).unwrap()
    );
    // names: a lower-case letter, then lower-case letters, digits and '_'
    let long = "a".repeat(33);
    for bad in ["", "Team", "1abc", "a-b", "a b", long.as_str()] {
        assert_eq!(Features::new([bad]), Err(PlanError::FeatureName), "{bad:?}");
    }
    // bounded, and the bound counts distinct names
    let names: Vec<String> = (0..MAX_FEATURES).map(|n| format!("f{n}")).collect();
    assert_eq!(
        Features::new(names.iter().map(String::as_str))
            .unwrap()
            .len(),
        MAX_FEATURES
    );
    let one_more: Vec<String> = (0..=MAX_FEATURES).map(|n| format!("f{n}")).collect();
    assert_eq!(
        Features::new(one_more.iter().map(String::as_str)),
        Err(PlanError::TooManyFeatures)
    );
    assert_eq!(
        Features::new(names.iter().chain(names.iter()).map(String::as_str))
            .unwrap()
            .len(),
        MAX_FEATURES
    );
}

#[test]
fn regions_are_a_sorted_bounded_set() {
    let r = Regions::new([3, 1, 2, 1]).unwrap();
    assert_eq!(r.iter().map(|x| x.0).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(
        Regions::new(0..MAX_REGIONS as u16).unwrap().len(),
        MAX_REGIONS
    );
    assert_eq!(
        Regions::new(0..=MAX_REGIONS as u16),
        Err(PlanError::TooManyRegions)
    );
    assert!(Regions::default().is_empty());
}

#[test]
fn the_plan_table_is_bounded_and_a_tier_has_one_plan() {
    let mut table = PlanTable::new();
    let facts = plan(Kind::Personal, 1, 1, 1, &[], &[]);
    table.insert(tier("P1"), facts.clone()).unwrap();
    assert_eq!(
        table.insert(tier("P1"), facts.clone()),
        Err(PlanError::DuplicateTier)
    );
    for n in 1..MAX_PLANS {
        table.insert(tier(&format!("T{n}")), facts.clone()).unwrap();
    }
    assert_eq!(table.len(), MAX_PLANS);
    assert_eq!(
        table.insert(tier("ONEMORE"), facts),
        Err(PlanError::TooManyPlans)
    );
    assert!(
        crate::PlanBook::plan(&table, &tier("NOPE")).is_none(),
        "an unknown tier has no plan, not a default one"
    );
    for kind in Kind::ALL {
        assert_eq!(Kind::parse(kind.as_str()), Some(kind));
    }
    assert_eq!(Kind::parse("Personal"), None);
}

#[test]
fn the_seen_ring_forgets_the_oldest_and_never_holds_a_repeat() {
    let mut ring = SeenIds::new();
    assert!(ring.insert(eid(1)));
    assert!(!ring.insert(eid(1)), "a repeat is not inserted");
    for n in 2..=MAX_SEEN as u64 {
        ring.insert(eid(n));
    }
    assert_eq!(ring.len(), MAX_SEEN);
    assert!(ring.contains(&eid(1)));
    ring.insert(eid(1_000));
    assert_eq!(ring.len(), MAX_SEEN);
    assert!(!ring.contains(&eid(1)), "the oldest id left the ring");
    assert!(ring.contains(&eid(2)) && ring.contains(&eid(1_000)));
    // as a store reads it back
    let ids: Vec<EventId> = ring.iter().copied().collect();
    assert_eq!(SeenIds::from_ids(ids.clone()).unwrap(), ring);
    assert_eq!(
        SeenIds::from_ids(ids.iter().chain(std::iter::once(&eid(7_777))).copied()),
        Err(StateError::SeenTooMany)
    );
    assert_eq!(
        SeenIds::from_ids([eid(1), eid(1)]),
        Err(StateError::SeenRepeat)
    );
}

#[test]
fn held_reversals_add_up_per_chain_and_are_bounded() {
    let mut held = PendingReversals::new();
    held.hold(eid(1), Days::new(10)).unwrap();
    held.hold(eid(1), Days::new(5)).unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held.take(&eid(1)), Some(Days::new(15)));
    assert_eq!(held.take(&eid(1)), None);
    for n in 0..MAX_PENDING as u64 {
        held.hold(eid(100 + n), Days::new(1)).unwrap();
    }
    assert_eq!(
        held.hold(eid(999), Days::new(1)),
        Err(StateError::PendingTooMany)
    );
    assert_eq!(held.len(), MAX_PENDING);
    held.hold(eid(100), Days::new(1)).unwrap();
    assert_eq!(
        PendingReversals::from_entries([(eid(1), Days::new(1)), (eid(1), Days::new(2))]),
        Err(StateError::PendingRepeat)
    );
}

#[test]
fn an_account_state_keeps_the_rules_of_its_shape() {
    let mut state = AccountState::new();
    assert_eq!(state.check(), Ok(()));
    assert!(!state.due_at(day(1_000_000)), "a shell is never due");
    state.version = 1;
    assert_eq!(
        state.check(),
        Err(StateError::Shape),
        "a version needs a tier and an issue day"
    );
    state.tier = Some(tier("P1"));
    state.last_issued = Some(day(5));
    state.handed_over = 2;
    assert_eq!(state.check(), Err(StateError::HandedOverAhead));
    state.handed_over = 1;
    assert_eq!(state.check(), Ok(()));
    state.tier = None;
    assert_eq!(state.check(), Err(StateError::Shape));
}

#[test]
fn a_refusal_word_is_a_short_snake_case_word() {
    assert_eq!(
        RefusalCode::new("bad_entitlement").unwrap().as_str(),
        "bad_entitlement"
    );
    let long = "a".repeat(49);
    for bad in [
        "",
        "Bad",
        "bad entitlement",
        "bad-entitlement",
        long.as_str(),
    ] {
        assert_eq!(RefusalCode::new(bad), Err(RefusalCodeError), "{bad:?}");
    }
}

#[test]
#[ignore = "waits for S5: azlin_proto::contract4 has no EntitlementV2 and azlin-creds no sign_entitlement yet (N24)"]
fn n24_golden_against_the_contract() {
    // Once lane S5 publishes `contract4::access::EntitlementV2` and lane S9e `sign_entitlement`: replace
    // `ProvisionalCanon` by the contract's canonical encoding, build the golden entitlement of the fixture
    // `entitlement_v2.valid.cbor` as an `EntitlementDraft`, sign it with the seed of the fixture and compare the signed
    // bytes with the pinned ones. Until then this test is ignored and the report says so.
    unimplemented!("pending S5 (EntitlementV2) and S9e (sign_entitlement)");
}

#[test]
fn a_source_kind_grants_or_reverses() {
    for kind in [
        SourceKind::Token,
        SourceKind::Voucher,
        SourceKind::Cash,
        SourceKind::Store,
    ] {
        assert!(kind.is_grant() && !kind.is_reversal(), "{kind:?}");
    }
    for kind in [SourceKind::Refund, SourceKind::Chargeback] {
        assert!(!kind.is_grant() && kind.is_reversal(), "{kind:?}");
    }
    let operator = SourceKind::Operator;
    assert!(
        operator.is_grant() && operator.is_reversal(),
        "the operator may do either by hand"
    );
}
