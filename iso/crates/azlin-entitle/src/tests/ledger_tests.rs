//! N2 to N7, N20: the ledger's rules for a payment, a repeat, a clock that goes back, a reversal that comes first, a
//! refund, a tier change and an invite. Every test enters through `Ledger::apply`.

use super::*;
use crate::sim::payload_of;
use crate::{
    AccountStore, Applied, Effect, EntitlementDraft, LedgerError, StoreError, MAX_PENDING, MAX_SEEN,
};

fn apply(l: &mut Ledger<'_, MemStore, PlanTable>, today: u32, event: Event) -> Applied {
    l.apply(day(today), event).unwrap()
}

fn bytes_of(draft: &EntitlementDraft) -> Vec<u8> {
    payload_of(draft)
}

#[test]
fn n2_a_granted_period_extends_period_until_by_the_days_paid() {
    let book = book();
    let mut l = ledger(&book);

    // from no period: today + days
    let first = apply(&mut l, 1000, grant(1, "P1", 30, 1));
    assert_eq!(first.effect, Effect::Applied);
    let d = first.draft.unwrap();
    assert_eq!(d.period_until, Some(day(1030)));
    assert_eq!(
        (d.version, d.issued_at, d.state),
        (1, day(1000), EntitlementState::Active)
    );

    // from an unexpired period: the old end + days (paying early never loses days)
    let d = apply(&mut l, 1010, grant(1, "P1", 30, 2)).draft.unwrap();
    assert_eq!((d.period_until, d.version), (Some(day(1060)), 2));

    // on the very last day: the old end is today, so today + days
    let d = apply(&mut l, 1060, grant(1, "P1", 10, 3)).draft.unwrap();
    assert_eq!((d.period_until, d.version), (Some(day(1070)), 3));

    // from a lapsed period: today + days (paying late starts today; the registry's grace rules are not ours)
    let d = apply(&mut l, 1200, grant(1, "P1", 30, 4)).draft.unwrap();
    assert_eq!(
        (d.period_until, d.version, d.state),
        (Some(day(1230)), 4, EntitlementState::Active)
    );

    // accounts are independent
    let other = apply(&mut l, 1200, grant(2, "P1", 7, 5)).draft.unwrap();
    assert_eq!((other.period_until, other.version), (Some(day(1207)), 1));
}

#[test]
fn n2_the_period_is_kept_in_the_store_and_the_plan_comes_from_the_book() {
    let book = book();
    let mut l = ledger(&book);
    let d = apply(&mut l, 1000, grant(1, "T5", 30, 1)).draft.unwrap();
    let st = state(&l, 1);
    assert_eq!(st.tier, Some(tier("T5")));
    assert_eq!(
        (st.period_until, st.version, st.last_issued),
        (Some(day(1030)), 1, Some(day(1000)))
    );
    assert_eq!((d.kind, d.seats), (AccountKind::Team, 25));
    assert_eq!(d.quota, ByteSize::gb(5_000));
    assert_eq!(d.retention, Days::new(90));
    assert!(d.features.contains("sso") && d.features.contains("audit"));
}

/// Days of tier `t` from a token, with what the days that are left are worth in it.
fn bought(a: u8, t: &str, days: u32, id: u64, rest: Rest) -> Event {
    Event::PeriodGranted {
        account: acct(a),
        tier: tier(t),
        days: Days::new(days),
        rest,
        source: Source {
            id: eid(id),
            kind: SourceKind::Token,
        },
    }
}

#[test]
fn a_month_of_a_bigger_plan_does_not_make_the_days_of_the_small_one_bigger() {
    let book = book();
    let mut l = ledger(&book);
    apply(&mut l, 1000, bought(1, "P1", 360, 1, Rest::DayForDay));

    // 360 days of the small plan are left: a month of the big one alone would make them 390 big days
    assert_eq!(
        l.apply(day(1000), bought(1, "T5", 30, 2, Rest::DayForDay)),
        Err(LedgerError::RestNotWeighed)
    );
    let st = state(&l, 1);
    assert_eq!(
        (st.tier, st.period_until, st.version),
        (Some(tier("P1")), Some(day(1360)), 1)
    );

    // they are worth 12 big days
    let d = apply(
        &mut l,
        1000,
        bought(1, "T5", 30, 2, Rest::Worth(Days::new(12))),
    )
    .draft
    .unwrap();
    assert_eq!((d.period_until, d.version), (Some(day(1042)), 2));

    // the same plan again: the days that are left stay, whatever somebody says that they are worth
    let d = apply(
        &mut l,
        1000,
        bought(1, "T5", 30, 3, Rest::Worth(Days::new(0))),
    )
    .draft
    .unwrap();
    assert_eq!(d.period_until, Some(day(1072)));

    // no day is left: there is nothing to weigh
    let d = apply(&mut l, 1100, bought(1, "P1", 30, 4, Rest::DayForDay))
        .draft
        .unwrap();
    assert_eq!(d.period_until, Some(day(1130)));
}

#[test]
fn n3_the_same_source_twice_is_one_effect() {
    let book = book();
    let mut l = ledger(&book);

    // the service follows its protocol: queued, then marked handed over
    let draft = apply(&mut l, 1000, grant(1, "P1", 30, 7)).draft.unwrap();
    l.handed_over(&acct(1), draft.version).unwrap();
    for today in [1000, 1001, 1500] {
        let again = apply(&mut l, today, grant(1, "P1", 30, 7));
        assert_eq!(again.effect, Effect::Duplicate);
        assert!(
            again.draft.is_none(),
            "a repeat of an event that was handed over issues nothing"
        );
    }
    let st = state(&l, 1);
    assert_eq!((st.version, st.period_until), (1, Some(day(1030))));

    // before the hand-over the draft is OWED: the repeat returns it again, byte for byte (its issue day is the stored
    // one, not today's), and the version does not move
    let owed = apply(&mut l, 1000, grant(2, "P1", 30, 8)).draft.unwrap();
    let again = apply(&mut l, 1700, grant(2, "P1", 30, 8));
    assert_eq!(again.effect, Effect::Duplicate);
    let again = again.draft.unwrap();
    assert_eq!(again, owed);
    assert_eq!(bytes_of(&again), bytes_of(&owed));
    assert_eq!(state(&l, 2).version, 1);
}

#[test]
fn n3_the_same_source_across_a_put_cas_conflict_retry_is_one_effect() {
    use std::cell::RefCell;
    use std::rc::Rc;

    type Hook<'b> = Box<dyn FnMut(&mut MemStore) + 'b>;

    /// A store whose first `put_cas` loses a race: another writer applies the same event just before it.
    struct RaceStore<'b> {
        inner: MemStore,
        hook: Option<Hook<'b>>,
    }
    impl AccountStore for RaceStore<'_> {
        fn get(&self, a: &AccountId) -> Result<Option<AccountState>, StoreError> {
            self.inner.get(a)
        }
        fn put_cas(
            &mut self,
            a: &AccountId,
            expect: u64,
            new: AccountState,
        ) -> Result<(), StoreError> {
            if let Some(mut hook) = self.hook.take() {
                hook(&mut self.inner);
            }
            self.inner.put_cas(a, expect, new)
        }
        fn accounts_due(
            &self,
            day: Day,
            page: crate::PageToken,
            limit: usize,
        ) -> Result<crate::DuePage, StoreError> {
            self.inner.accounts_due(day, page, limit)
        }
    }

    let book = book();
    let theirs: Rc<RefCell<Option<Applied>>> = Rc::new(RefCell::new(None));
    let sink = Rc::clone(&theirs);
    let book_ref = &book;
    let hook = move |inner: &mut MemStore| {
        let mut other = Ledger::new(inner.clone(), book_ref);
        *sink.borrow_mut() = Some(other.apply(day(1000), grant(1, "P1", 30, 9)).unwrap());
        *inner = other.into_store();
    };
    let store = RaceStore {
        inner: MemStore::new(),
        hook: Some(Box::new(hook)),
    };
    let mut l = Ledger::new(store, &book);
    let ours = l.apply(day(1000), grant(1, "P1", 30, 9)).unwrap();

    // the other writer applied it; ours found it among the seen ids and bumped nothing
    assert_eq!(ours.effect, Effect::Duplicate);
    let theirs = theirs.borrow().clone().unwrap();
    assert_eq!(theirs.effect, Effect::Applied);
    assert_eq!(
        ours.draft, theirs.draft,
        "one draft, issued twice at most, identical"
    );
    let st = l.state(&acct(1)).unwrap().unwrap();
    assert_eq!((st.version, st.period_until), (1, Some(day(1030))));
}

#[test]
fn n3_the_seen_ring_is_bounded_and_an_id_that_left_it_is_accepted_again() {
    let book = book();
    let mut l = ledger(&book);
    // 70 grants of one day each on one account: 70 distinct ids through a ring of 64
    for n in 0..70u64 {
        let d = apply(&mut l, 1000, grant(1, "P1", 1, 100 + n))
            .draft
            .unwrap();
        l.handed_over(&acct(1), d.version).unwrap();
    }
    let st = state(&l, 1);
    assert_eq!(
        st.seen.len(),
        MAX_SEEN,
        "the ring never holds more than its bound"
    );
    assert_eq!(st.period_until, Some(day(1070)));
    // a recent id is still a repeat
    let recent = apply(&mut l, 1000, grant(1, "P1", 1, 169));
    assert_eq!((recent.effect, recent.draft), (Effect::Duplicate, None));
    // the first id left the ring: accepted again (documented: the integration's once-only tables are the first line)
    let old = apply(&mut l, 1000, grant(1, "P1", 1, 100));
    assert_eq!(old.effect, Effect::Applied);
    assert_eq!(old.draft.unwrap().period_until, Some(day(1071)));
}

#[test]
fn n4_the_version_is_monotone_even_when_the_clock_goes_back() {
    let book = book();
    let mut l = ledger(&book);
    // today jumps around: forward, far back, forward, to the epoch
    let todays = [1000u32, 1001, 400, 5000, 12, 5000, 0, 3000];
    let mut versions = Vec::new();
    for (n, today) in todays.iter().enumerate() {
        let id = 200 + n as u64;
        let event = if n % 3 == 2 {
            change(1, if n % 2 == 0 { "P2" } else { "F2" }, id)
        } else {
            grant(1, "P1", 5, id)
        };
        let applied = apply(&mut l, *today, event);
        if let Some(d) = applied.draft {
            versions.push(d.version);
            assert_eq!(
                d.issued_at,
                day(*today),
                "issued_at is the day the caller says, whatever it was before"
            );
        }
    }
    let want: Vec<u64> = (1..=versions.len() as u64).collect();
    assert_eq!(
        versions, want,
        "every draft's version is exactly the previous one + 1"
    );
    assert_eq!(
        versions.len(),
        todays.len(),
        "each of these events changes something"
    );
}

#[test]
fn n5_a_reversal_before_the_paid_event_blocks_the_period() {
    let book = book();
    let mut l = ledger(&book);
    // an account with a period from an earlier payment
    apply(&mut l, 1000, grant(1, "P1", 30, 1));

    // a refund of payment 50 arrives before payment 50 does: held, nothing changes for the registry
    let held = apply(&mut l, 1005, reduce(1, 30, 60, 50));
    assert_eq!((held.effect, held.draft), (Effect::ReversalHeld, None));
    let st = state(&l, 1);
    assert_eq!(
        (st.version, st.period_until, st.pending.len()),
        (1, Some(day(1030)), 1)
    );

    // payment 50 arrives: it nets to zero extension, no new entitlement
    let late = apply(&mut l, 1006, grant(1, "P1", 30, 50));
    assert_eq!((late.effect, late.draft), (Effect::Applied, None));
    let st = state(&l, 1);
    assert_eq!(
        (st.version, st.period_until, st.pending.len()),
        (1, Some(day(1030)), 0)
    );

    // a partial reversal first: the rest of the payment still counts
    apply(&mut l, 1007, reduce(1, 10, 61, 51));
    let d = apply(&mut l, 1008, grant(1, "P1", 30, 51)).draft.unwrap();
    assert_eq!(
        (d.period_until, d.version),
        (Some(day(1050)), 2),
        "30 paid - 10 reversed = 20 days"
    );

    // the same payment again is a repeat: the reversal is not applied a second time
    assert_eq!(
        apply(&mut l, 1009, grant(1, "P1", 30, 51)).effect,
        Effect::Duplicate
    );
}

#[test]
fn n5_a_reversal_that_comes_first_for_a_brand_new_account_blocks_its_first_payment() {
    let book = book();
    let mut l = ledger(&book);
    let held = apply(&mut l, 1000, reduce(3, 30, 70, 71));
    assert_eq!((held.effect, held.draft), (Effect::ReversalHeld, None));
    // the account exists only as a shell: no entitlement, no tier, version 0
    let st = state(&l, 3);
    assert_eq!(
        (st.version, st.tier.clone(), st.last_issued),
        (0, None, None)
    );

    // the payment it undoes: nets to zero, still no entitlement (never a period with no end)
    let late = apply(&mut l, 1001, grant(3, "P1", 30, 71));
    assert_eq!((late.effect, late.draft), (Effect::Applied, None));
    let st = state(&l, 3);
    assert_eq!(
        (st.version, st.tier.clone(), st.pending.len()),
        (0, None, 0)
    );

    // the next payment is a normal first payment
    let d = apply(&mut l, 1002, grant(3, "P1", 30, 72)).draft.unwrap();
    assert_eq!((d.version, d.period_until), (1, Some(day(1032))));
}

#[test]
fn n5_held_reversals_are_bounded_and_nothing_is_evicted() {
    let book = book();
    let mut l = ledger(&book);
    apply(&mut l, 1000, grant(1, "P1", 30, 1));
    for n in 0..MAX_PENDING as u64 {
        apply(&mut l, 1001, reduce(1, 1, 300 + n, 400 + n));
    }
    let before = state(&l, 1);
    assert_eq!(before.pending.len(), MAX_PENDING);
    let refused = l.apply(day(1002), reduce(1, 1, 999, 998));
    assert_eq!(refused, Err(LedgerError::PendingFull));
    assert_eq!(
        state(&l, 1),
        before,
        "a refused reversal changes nothing: not even its id is remembered"
    );
    // a second reversal of a chain that is already held adds up and needs no room
    let more = apply(&mut l, 1003, reduce(1, 4, 997, 400));
    assert_eq!(more.effect, Effect::ReversalHeld);
}

#[test]
fn n6_a_refund_shortens_the_period_and_issues_a_new_version() {
    let book = book();
    let mut l = ledger(&book);
    apply(&mut l, 1000, grant(1, "P1", 30, 1));
    apply(&mut l, 1010, grant(1, "P1", 30, 2)); // period until 1060, version 2

    let d = apply(&mut l, 1010, reduce(1, 20, 10, 2)).draft.unwrap();
    assert_eq!(
        (d.period_until, d.version, d.issued_at),
        (Some(day(1040)), 3, day(1010))
    );
    assert_eq!(d.state, EntitlementState::Active);

    // never below today: a shortened period ends now, not in the past
    let d = apply(&mut l, 1020, reduce(1, 100, 11, 1)).draft.unwrap();
    assert_eq!((d.period_until, d.version), (Some(day(1020)), 4));
    assert_eq!(
        d.state,
        EntitlementState::Active,
        "a period that ends today is still today's"
    );

    // a lapsed period is not raised to today: there is nothing left to shorten. The event finds the account lapsed
    // while the latest entitlement still says Active, so the registry hears the state word (and only that)
    let word = apply(&mut l, 1100, reduce(1, 5, 12, 1)).draft.unwrap();
    assert_eq!(
        (word.period_until, word.state, word.version),
        (Some(day(1020)), EntitlementState::Lapsed, 5)
    );
    assert_eq!(state(&l, 1).period_until, Some(day(1020)));
    // now the registry knows: a second refund changes nothing it reads
    let none = apply(&mut l, 1101, reduce(1, 5, 13, 1));
    assert_eq!((none.effect, none.draft), (Effect::Applied, None));

    // a refund repeated is one effect
    assert_eq!(
        apply(&mut l, 1100, reduce(1, 5, 12, 1)).effect,
        Effect::Duplicate
    );
}

#[test]
fn n7_a_tier_change_changes_the_plan_fields_not_the_period() {
    let book = book();
    let mut l = ledger(&book);
    apply(&mut l, 1000, grant(1, "P1", 30, 1));
    let before = state(&l, 1);

    let d = apply(&mut l, 1010, change(1, "B10", 20)).draft.unwrap();
    assert_eq!(
        d.period_until, before.period_until,
        "the period does not change"
    );
    assert_eq!(
        (d.kind, d.seats, d.quota, d.retention),
        (
            AccountKind::Business,
            100,
            ByteSize::gb(10_000),
            Days::new(365)
        )
    );
    assert!(d.features.contains("escrow") && d.features.contains("residency_choice"));
    assert_eq!(d.regions_allowed.len(), 4);
    assert_eq!((d.version, d.issued_at), (2, day(1010)));
    assert_eq!(state(&l, 1).tier, Some(tier("B10")));

    // a downgrade is a tier change too
    let d = apply(&mut l, 1011, change(1, "P2", 21)).draft.unwrap();
    assert_eq!(
        (d.kind, d.quota, d.version),
        (AccountKind::Personal, ByteSize::gb(2_000), 3)
    );

    // the same tier again changes nothing the registry reads: no draft, but the id is remembered
    let same = apply(&mut l, 1012, change(1, "P2", 22));
    assert_eq!((same.effect, same.draft), (Effect::Applied, None));
    assert_eq!(
        apply(&mut l, 1012, change(1, "P2", 22)).effect,
        Effect::Duplicate
    );
}

#[test]
fn n7_an_unknown_tier_is_an_error_never_a_default_plan() {
    let book = book();
    let mut l = ledger(&book);
    apply(&mut l, 1000, grant(1, "P1", 30, 1));
    let before = state(&l, 1);

    assert_eq!(
        l.apply(day(1010), change(1, "NOPE", 30)),
        Err(LedgerError::UnknownTier)
    );
    assert_eq!(
        l.apply(day(1010), grant(1, "NOPE", 30, 31)),
        Err(LedgerError::UnknownTier)
    );
    assert_eq!(
        l.apply(day(1010), invite(1, "NOPE", None)),
        Err(LedgerError::UnknownTier)
    );
    assert_eq!(
        l.apply(day(1010), grant(9, "NOPE", 30, 32)),
        Err(LedgerError::UnknownTier)
    );
    assert_eq!(state(&l, 1), before, "a refused event changes nothing");
    assert_eq!(l.state(&acct(9)).unwrap(), None, "and creates nothing");

    // a tier change needs an entitlement to change
    assert_eq!(
        l.apply(day(1010), change(8, "P1", 33)),
        Err(LedgerError::UnknownAccount)
    );
}

#[test]
fn n20_invite_entitlements() {
    let book = book();
    let mut l = ledger(&book);

    let d = apply(&mut l, 1000, invite(1, "B10", Some(2000)))
        .draft
        .unwrap();
    assert_eq!(
        (d.kind, d.period_until, d.version, d.state),
        (
            AccountKind::Business,
            Some(day(2000)),
            1,
            EntitlementState::Active
        )
    );
    assert_eq!(d.seats, 100);

    // no end
    let d = apply(&mut l, 1000, invite(2, "F2", None)).draft.unwrap();
    assert_eq!((d.period_until, d.state), (None, EntitlementState::Active));

    // the same invite twice: the second changes nothing
    let again = apply(&mut l, 1001, invite(1, "B10", Some(2000)));
    assert_eq!(
        (again.effect, again.draft.is_some()),
        (Effect::Duplicate, true),
        "owed until handed over: the same draft"
    );
    l.handed_over(&acct(1), 1).unwrap();
    let again = apply(&mut l, 1002, invite(1, "B10", Some(2000)));
    assert_eq!((again.effect, again.draft), (Effect::Duplicate, None));

    // a changed invite replaces the plan and the period
    let d = apply(&mut l, 1003, invite(1, "T5", Some(2500)))
        .draft
        .unwrap();
    assert_eq!(
        (d.kind, d.period_until, d.version),
        (AccountKind::Team, Some(day(2500)), 2)
    );

    // an invite whose end is already past is a lapsed account
    let d = apply(&mut l, 3000, invite(3, "P1", Some(2999)))
        .draft
        .unwrap();
    assert_eq!(d.state, EntitlementState::Lapsed);
}

#[test]
fn events_that_break_the_rules_of_their_shape_are_refused_and_change_nothing() {
    let book = book();
    let mut l = ledger(&book);
    apply(&mut l, 1000, grant(1, "P1", 30, 1));
    let before = state(&l, 1);

    // zero days and too many days
    assert_eq!(
        l.apply(day(1001), grant(1, "P1", 0, 40)),
        Err(LedgerError::NoDays)
    );
    assert_eq!(
        l.apply(day(1001), grant(1, "P1", 36_526, 41)),
        Err(LedgerError::DaysTooLong)
    );
    assert_eq!(
        l.apply(day(1001), reduce(1, 0, 42, 43)),
        Err(LedgerError::NoDays)
    );
    // a period that would end more than 100 years from today
    assert_eq!(
        l.apply(day(1001), grant(1, "P1", 36_525, 44)),
        Err(LedgerError::PeriodTooLong)
    );
    // a refund cannot grant and a token cannot reduce
    let refund_grant = Event::PeriodGranted {
        account: acct(1),
        tier: tier("P1"),
        days: Days::new(30),
        rest: Rest::DayForDay,
        source: Source {
            id: eid(45),
            kind: SourceKind::Refund,
        },
    };
    assert_eq!(
        l.apply(day(1001), refund_grant),
        Err(LedgerError::WrongSourceKind)
    );
    let token_reduce = Event::PeriodReduced {
        account: acct(1),
        days: Days::new(5),
        source: Source {
            id: eid(46),
            kind: SourceKind::Token,
        },
        of: eid(1),
    };
    assert_eq!(
        l.apply(day(1001), token_reduce),
        Err(LedgerError::WrongSourceKind)
    );
    // a reduction cannot undo itself
    assert_eq!(
        l.apply(day(1001), reduce(1, 5, 47, 47)),
        Err(LedgerError::BadChain)
    );
    assert_eq!(state(&l, 1), before);
}

#[test]
fn a_store_failure_is_an_error_and_never_an_applied_event() {
    struct Down;
    impl AccountStore for Down {
        fn get(&self, _: &AccountId) -> Result<Option<AccountState>, StoreError> {
            Err(StoreError::Unavailable)
        }
        fn put_cas(&mut self, _: &AccountId, _: u64, _: AccountState) -> Result<(), StoreError> {
            Err(StoreError::Unavailable)
        }
        fn accounts_due(
            &self,
            _: Day,
            _: crate::PageToken,
            _: usize,
        ) -> Result<crate::DuePage, StoreError> {
            Err(StoreError::Unavailable)
        }
    }
    let book = book();
    let mut l = Ledger::new(Down, &book);
    assert_eq!(
        l.apply(day(1000), grant(1, "P1", 30, 1)),
        Err(LedgerError::Store(StoreError::Unavailable))
    );
    assert_eq!(
        l.handed_over(&acct(1), 1),
        Err(LedgerError::Store(StoreError::Unavailable))
    );
    assert_eq!(
        l.fast_forward(&acct(1), 5, day(1000)),
        Err(LedgerError::Store(StoreError::Unavailable))
    );
}

#[test]
fn a_stored_state_that_breaks_its_rules_is_corrupt_and_nothing_is_applied() {
    struct Shapeless;
    impl AccountStore for Shapeless {
        fn get(&self, _: &AccountId) -> Result<Option<AccountState>, StoreError> {
            let mut state = AccountState::new();
            state.version = 4; // a version with no tier and no issue day
            Ok(Some(state))
        }
        fn put_cas(&mut self, _: &AccountId, _: u64, _: AccountState) -> Result<(), StoreError> {
            Err(StoreError::Unavailable)
        }
        fn accounts_due(
            &self,
            _: Day,
            _: crate::PageToken,
            _: usize,
        ) -> Result<crate::DuePage, StoreError> {
            Ok((Vec::new(), None))
        }
    }
    let book = book();
    let mut l = Ledger::new(Shapeless, &book);
    assert_eq!(
        l.apply(day(1), grant(1, "P1", 30, 1)),
        Err(LedgerError::Corrupt)
    );
    assert_eq!(l.state(&acct(1)), Err(LedgerError::Corrupt));
    assert_eq!(l.handed_over(&acct(1), 1), Err(LedgerError::Corrupt));
    assert_eq!(
        l.fast_forward(&acct(1), 9, day(1)),
        Err(LedgerError::Corrupt)
    );
}

#[test]
fn handed_over_is_idempotent_and_never_goes_back() {
    let book = book();
    let mut l = ledger(&book);
    apply(&mut l, 1000, grant(1, "P1", 30, 1));
    apply(&mut l, 1001, grant(1, "P1", 30, 2)); // versions 1 and 2
    l.handed_over(&acct(1), 2).unwrap();
    assert_eq!(state(&l, 1).handed_over, 2);
    l.handed_over(&acct(1), 2).unwrap();
    l.handed_over(&acct(1), 1).unwrap();
    l.handed_over(&acct(1), 0).unwrap();
    assert_eq!(
        state(&l, 1).handed_over,
        2,
        "a lower version leaves the mark where it is"
    );
    assert_eq!(l.handed_over(&acct(7), 1), Err(LedgerError::UnknownAccount));
}
