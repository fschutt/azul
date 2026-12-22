//! N12 to N15, N18, N19: the outbox keeps the latest version per account, backs off with bounds and jitter, sends the
//! same bytes after a lost answer, follows the registry when it is ahead, submits again after a restore and is bounded.
//! Every test enters through `Outbox` (and `settle_fast_forwards` for N15).

use azlin_keycert::{KeyId, Signature};
use azlin_proto::units::Secs;

use super::*;
use crate::sim::{FastSigner, Held, Registry};
use crate::{
    backoff, hand_over, settle_fast_forwards, AccountStore, Canon, Enqueued, Jitter, MemOutbox,
    Next, Outbox, OutboxConfig, OutboxError, OutboxStore, ProvisionalCanon, Queued, RefusalCode,
    SignedEntitlement, Sink, SinkAnswer, SinkError, StoreError, MAX_DUE_BATCH, MAX_JITTER_PERCENT,
};

/// An entitlement with bytes that depend on the account and the version, so two versions differ.
fn signed(a: u8, version: u64, issued: u32) -> SignedEntitlement {
    SignedEntitlement {
        account: acct(a),
        version,
        issued_at: day(issued),
        bytes: vec![a, version as u8, (version >> 8) as u8],
        key: KeyId::from_bytes([1; 8]),
        sig: Signature::from_bytes([version as u8; 64]),
    }
}

fn outbox(config: OutboxConfig) -> Outbox<MemOutbox> {
    Outbox::new(MemOutbox::new(), config).unwrap()
}

/// A jitter that always says the same.
struct Fixed(u8);

impl Jitter for Fixed {
    fn percent(&mut self) -> u8 {
        self.0
    }
}

#[test]
fn n12_the_outbox_keeps_only_the_latest_version_per_account() {
    let mut ob = outbox(OutboxConfig::default());
    assert_eq!(
        ob.enqueue(secs(10), signed(1, 3, 5)).unwrap(),
        Enqueued::Queued
    );
    assert_eq!(
        ob.enqueue(secs(10), signed(1, 5, 6)).unwrap(),
        Enqueued::Replaced
    );
    // an older version arriving after a newer one: dropped, counted, not an error
    assert_eq!(
        ob.enqueue(secs(10), signed(1, 4, 7)).unwrap(),
        Enqueued::OlderDropped
    );
    assert_eq!(ob.older_dropped(), 1);
    assert_eq!(
        ob.due(secs(10), 10).unwrap(),
        vec![signed(1, 5, 6)],
        "versions 3, 5, 4 enqueued: only 5 is due"
    );
    assert_eq!(ob.len().unwrap(), 1);

    // accounts are independent
    ob.enqueue(secs(10), signed(2, 1, 5)).unwrap();
    assert_eq!(ob.len().unwrap(), 2);

    // the same entitlement twice is one item, its retries going on; the same version with other bytes is an alarm and
    // the queued entitlement is kept
    assert_eq!(
        ob.enqueue(secs(99), signed(1, 5, 6)).unwrap(),
        Enqueued::AlreadyQueued
    );
    let mut other = signed(1, 5, 6);
    other.bytes.push(0xEE);
    assert_eq!(
        ob.enqueue(secs(99), other),
        Err(OutboxError::SameVersionOtherBytes)
    );
    assert_eq!(
        ob.due(secs(10), 10)
            .unwrap()
            .into_iter()
            .find(|e| e.account == acct(1)),
        Some(signed(1, 5, 6))
    );
}

#[test]
fn n12_a_replacement_starts_its_retries_over() {
    let mut ob = outbox(OutboxConfig::default());
    ob.enqueue(secs(0), signed(1, 1, 5)).unwrap();
    let mut jitter = Fixed(0);
    for n in 0..3 {
        ob.report(
            secs(n),
            &acct(1),
            1,
            Err(SinkError::Unavailable),
            &mut jitter,
        )
        .unwrap();
    }
    assert!(ob.due(secs(1), 10).unwrap().is_empty(), "backing off");
    ob.enqueue(secs(2), signed(1, 2, 5)).unwrap();
    assert_eq!(
        ob.due(secs(2), 10).unwrap(),
        vec![signed(1, 2, 5)],
        "the new version is due at once"
    );
}

#[test]
fn n13_backoff_is_bounded_and_jittered() {
    let config = OutboxConfig::default();
    // the schedule without jitter: 5 s doubling to the 1 h cap
    let plain: Vec<u64> = (1..=14).map(|n| backoff(&config, n, 0).get()).collect();
    assert_eq!(
        plain,
        vec![5, 10, 20, 40, 80, 160, 320, 640, 1280, 2560, 3600, 3600, 3600, 3600]
    );
    // the jitter takes off up to 40 percent and never more, whatever it says
    assert_eq!(backoff(&config, 3, 40).get(), 12);
    assert_eq!(
        backoff(&config, 3, 255).get(),
        12,
        "a jitter above 40 is clamped to 40"
    );
    assert_eq!(backoff(&config, 20, 40).get(), 2160);
    assert_eq!(MAX_JITTER_PERCENT, 40);
    // a huge attempt count terminates
    assert_eq!(backoff(&config, u32::MAX, 0).get(), 3600);

    // through the outbox: attempts double with a seeded jitter, then the page
    let mut ob = outbox(config);
    ob.enqueue(secs(0), signed(1, 1, 5)).unwrap();
    let mut jitter = SeededJitterForTest(Rng(7));
    let mut now = 0i64;
    for attempt in 1..=11u32 {
        let next = ob
            .report(
                secs(now),
                &acct(1),
                1,
                Err(SinkError::Unavailable),
                &mut jitter,
            )
            .unwrap();
        let Next::RetryAt(at) = next else {
            panic!("attempt {attempt}: {next:?}")
        };
        let delay = u64::try_from(at.get() - now).unwrap();
        let cap = plain[attempt as usize - 1];
        assert!(
            delay <= cap && delay >= cap - cap * 40 / 100,
            "attempt {attempt}: {delay} s outside {cap} s less 40 percent"
        );
        assert!(
            ob.due(secs(at.get() - 1), 10).unwrap().is_empty(),
            "not due before its time"
        );
        assert_eq!(ob.due(at, 10).unwrap().len(), 1, "due at its time");
        now = at.get();
    }
    // the 12th failed try pages; the item stays queued and is tried again, with the delay at its cap
    for attempt in 12..=15u32 {
        let next = ob
            .report(
                secs(now),
                &acct(1),
                1,
                Err(SinkError::TimedOut),
                &mut jitter,
            )
            .unwrap();
        assert_eq!(next, Next::Page(acct(1)), "attempt {attempt}");
        now += 3600;
        assert_eq!(
            ob.due(secs(now), 10).unwrap().len(),
            1,
            "the item is never dropped"
        );
    }
}

/// The seeded jitter of the simulation, for a test that has no rig.
struct SeededJitterForTest(Rng);

impl Jitter for SeededJitterForTest {
    fn percent(&mut self) -> u8 {
        u8::try_from(self.0.below(41)).unwrap()
    }
}

#[test]
fn n13_a_refusal_or_an_answer_that_contradicts_itself_pages_at_once_and_the_item_stays() {
    let mut ob = outbox(OutboxConfig::default());
    ob.enqueue(secs(0), signed(1, 4, 5)).unwrap();
    let refused = SinkAnswer::Refused(RefusalCode::new("bad_entitlement").unwrap());
    assert_eq!(
        ob.report(secs(0), &acct(1), 4, Ok(refused), &mut Fixed(0))
            .unwrap(),
        Next::Page(acct(1))
    );
    // the registry says "stale" with a version LOWER than the one submitted: it contradicts itself
    let odd = SinkAnswer::Stale { current: 2 };
    assert_eq!(
        ob.report(secs(1), &acct(1), 4, Ok(odd), &mut Fixed(0))
            .unwrap(),
        Next::Page(acct(1))
    );
    assert_eq!(ob.len().unwrap(), 1, "never dropped");
}

#[test]
fn n14_a_lost_ack_resubmits_the_same_bytes() {
    for equal_is_stale in [false, true] {
        let mut reg = Registry::fast();
        reg.equal_is_stale = equal_is_stale;
        let mut ob = outbox(OutboxConfig::default());
        let draft = crate::EntitlementDraft {
            account: acct(1),
            kind: Kind::Personal,
            seats: 1,
            quota: ByteSize::gb(1_000),
            retention: Days::new(30),
            features: Features::default(),
            period_until: Some(day(2000)),
            state: crate::EntState::Active,
            regions_allowed: Regions::default(),
            issued_at: day(1000),
            version: 6,
        };
        let sent = crate::sign(&draft, &ProvisionalCanon, &FastSigner).unwrap();
        ob.enqueue(secs(100), sent.clone()).unwrap();

        // first attempt: the registry applies it and the answer is lost
        let first = ob.due(secs(100), 10).unwrap().pop().unwrap();
        assert_eq!(reg.put(&first), SinkAnswer::Applied);
        let next = ob
            .report(secs(100), &acct(1), 6, Err(SinkError::Lost), &mut Fixed(0))
            .unwrap();
        assert!(matches!(next, Next::RetryAt(_)));

        // the next attempt sends byte-identical bytes (no re-signing, no version bump)
        let again = ob.due(secs(100 + 3600), 10).unwrap().pop().unwrap();
        assert_eq!(again, first);
        assert_eq!(
            (again.version, &again.bytes, again.sig),
            (6, &sent.bytes, sent.sig)
        );
        // the registry's second answer completes the item: Applied (idempotent) or Stale { current == version }
        let answer = reg.put(&again);
        assert_eq!(answer == SinkAnswer::Applied, !equal_is_stale);
        assert_eq!(
            ob.report(secs(100 + 3600), &acct(1), 6, Ok(answer), &mut Fixed(0))
                .unwrap(),
            Next::Done
        );
        assert!(ob.is_empty().unwrap());
        assert_eq!(ob.older_dropped(), 0);
    }
}

#[test]
fn n14_an_answer_about_a_version_that_was_replaced_meanwhile_changes_nothing() {
    let mut ob = outbox(OutboxConfig::default());
    ob.enqueue(secs(0), signed(1, 3, 5)).unwrap();
    ob.enqueue(secs(1), signed(1, 4, 5)).unwrap(); // replaced while version 3 was on the wire
    assert_eq!(
        ob.report(secs(2), &acct(1), 3, Ok(SinkAnswer::Applied), &mut Fixed(0))
            .unwrap(),
        Next::Done
    );
    assert_eq!(
        ob.due(secs(2), 10).unwrap(),
        vec![signed(1, 4, 5)],
        "version 4 is still queued"
    );
    assert_eq!(
        ob.report(secs(2), &acct(1), 3, Err(SinkError::Lost), &mut Fixed(0))
            .unwrap(),
        Next::Done
    );
    assert_eq!(
        ob.due(secs(2), 10).unwrap(),
        vec![signed(1, 4, 5)],
        "and not backed off by a failure of version 3"
    );
}

#[test]
fn n15_stale_fast_forwards_the_version() {
    let book = book();
    let mut l = ledger(&book);
    // the ledger has issued versions 1 to 6 for account 1 (six payments), the last one's period until 1180
    for n in 1..=6u64 {
        let d = l
            .apply(day(1000), grant(1, "P1", 30, n))
            .unwrap()
            .draft
            .unwrap();
        assert_eq!(d.version, n);
    }
    let latest = l.state(&acct(1)).unwrap().unwrap();
    assert_eq!((latest.version, latest.period_until), (6, Some(day(1180))));
    l.handed_over(&acct(1), 6).unwrap();

    // the registry is ahead: it holds version 9 (the `accounts` database was restored to version 6)
    let mut reg = Registry::fast();
    reg.plant(
        acct(1),
        Held {
            version: 9,
            bytes: vec![9, 9, 9],
        },
    );
    let mut ob = outbox(OutboxConfig::default());
    let v6 = crate::sign(
        &crate::EntitlementDraft {
            version: 6,
            ..draft_for(&latest)
        },
        &ProvisionalCanon,
        &FastSigner,
    )
    .unwrap();
    ob.enqueue(secs(0), v6).unwrap();

    struct Direct<'r>(&'r mut Registry);
    impl Sink for Direct<'_> {
        fn put(&mut self, e: &SignedEntitlement) -> Result<SinkAnswer, SinkError> {
            Ok(self.0.put(e))
        }
    }
    let report = ob
        .drain_once(secs(0), 10, &mut Direct(&mut reg), &mut Fixed(0))
        .unwrap();
    assert_eq!(
        report.fast_forward,
        vec![crate::FastForward {
            account: acct(1),
            current: 9
        }]
    );
    assert_eq!(report.done, 0);

    // the ledger issues version 10 with the CURRENT period state, and the outbox replaces version 6
    let settled = settle_fast_forwards(
        &mut l,
        &mut ob,
        &ProvisionalCanon,
        &FastSigner,
        secs(1),
        day(1001),
        &report.fast_forward,
    );
    assert_eq!(settled.handed, 1);
    assert!(settled.failed.is_empty());
    let queued = ob.due(secs(1_000_000), 10).unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!((queued[0].version, queued[0].issued_at), (10, day(1001)));
    let st = l.state(&acct(1)).unwrap().unwrap();
    assert_eq!(
        (st.version, st.period_until, st.handed_over),
        (10, Some(day(1180)), 10)
    );

    // the registry ends at 10
    let report = ob
        .drain_once(secs(1_000_000), 10, &mut Direct(&mut reg), &mut Fixed(0))
        .unwrap();
    assert_eq!((report.done, report.fast_forward.len()), (1, 0));
    assert_eq!(reg.held(&acct(1)).unwrap().version, 10);
    assert!(ob.is_empty().unwrap());
}

/// The draft of the stored state of an account, as the ledger would issue it.
fn draft_for(state: &crate::AccountState) -> crate::EntitlementDraft {
    let book = book();
    let tier = state.tier.clone().unwrap();
    let plan = crate::PlanBook::plan(&book, &tier).unwrap();
    crate::EntitlementDraft::of_plan(
        acct(1),
        plan,
        state.period_until,
        crate::state_at(state.period_until, state.last_issued.unwrap()),
        state.last_issued.unwrap(),
        state.version,
    )
}

#[test]
fn n15_a_fast_forward_that_was_cut_short_is_issued_again_and_not_twice() {
    let book = book();
    let mut l = ledger(&book);
    l.apply(day(1000), grant(1, "P1", 30, 1)).unwrap();
    l.handed_over(&acct(1), 1).unwrap();

    // the registry says it holds version 9: version 10 is issued and the service dies before it hands it over
    let first = l.fast_forward(&acct(1), 9, day(1001)).unwrap().unwrap();
    assert_eq!(first.version, 10);
    // the stale item asks again after the restart: the ledger returns the owed draft again, the same one
    let again = l.fast_forward(&acct(1), 9, day(1002)).unwrap().unwrap();
    assert_eq!(again, first, "same version, same issue day: the same bytes");
    assert_eq!(
        l.state(&acct(1)).unwrap().unwrap().version,
        10,
        "the version moved once"
    );
    l.handed_over(&acct(1), 10).unwrap();
    // handed over: the ledger is already past 9, nothing more to move
    assert_eq!(l.fast_forward(&acct(1), 9, day(1003)).unwrap(), None);
    // an account the ledger never heard of
    assert_eq!(
        l.fast_forward(&acct(8), 9, day(1003)),
        Err(crate::LedgerError::UnknownAccount)
    );
    // a version the ledger never issued cannot be marked
    assert_eq!(
        l.handed_over(&acct(1), 11),
        Err(crate::LedgerError::VersionAhead)
    );
}

#[test]
fn n18_resubmit_since_a_restore() {
    // 100 accounts whose latest entitlements were issued on days 1..=100
    let mut ob = outbox(OutboxConfig::default());
    let all: Vec<SignedEntitlement> = (1..=100u32)
        .map(|d| signed(d as u8, u64::from(d) + 2, d))
        .collect();

    // the snapshot is taken in the middle of day 60: an entitlement has a day, not a moment, so day 60 itself counts
    let snapshot = secs(60 * 86_400 + 3_600);
    let queued = ob
        .resubmit_since(snapshot, &mut all.clone().into_iter())
        .unwrap();
    assert_eq!(queued, 41);
    let due = ob.due(secs(1), 1_000).unwrap();
    let mut accounts: Vec<u8> = due.iter().map(|e| e.account.as_bytes()[0]).collect();
    accounts.sort_unstable();
    assert_eq!(
        accounts,
        (60..=100u8).collect::<Vec<_>>(),
        "exactly the accounts issued from day 60 on"
    );
    assert!(
        due.iter()
            .all(|e| u64::from(e.issued_at.get()) + 2 == e.version),
        "their latest entitlement"
    );

    // idempotent: a second call queues nothing new and changes nothing
    let again = ob
        .resubmit_since(snapshot, &mut all.clone().into_iter())
        .unwrap();
    assert_eq!(again, 0);
    assert_eq!(ob.due(secs(1), 1_000).unwrap(), due);

    // the LATEST version, not every version: an older one in the stream does not replace a newer one
    let mut stream = vec![signed(70, 99, 70)];
    stream.extend(all.iter().filter(|e| e.account == acct(70)).cloned());
    assert_eq!(
        ob.resubmit_since(snapshot, &mut stream.into_iter())
            .unwrap(),
        1,
        "version 99 replaces version 72"
    );
    let seventy: Vec<_> = ob
        .due(secs(1), 1_000)
        .unwrap()
        .into_iter()
        .filter(|e| e.account == acct(70))
        .collect();
    assert_eq!(seventy, vec![signed(70, 99, 70)]);

    // a snapshot before 1970 is no day
    assert_eq!(
        ob.resubmit_since(secs(-1), &mut std::iter::empty::<SignedEntitlement>()),
        Err(OutboxError::BadSnapshot)
    );
}

#[test]
fn n19_the_outbox_is_bounded() {
    let config = OutboxConfig {
        max_items: 25,
        ..OutboxConfig::default()
    };
    let mut ob = outbox(config);
    for n in 1..=25u8 {
        ob.enqueue(secs(0), signed(n, 1, 5)).unwrap();
    }
    let before = ob.due(secs(0), 1_000).unwrap();
    assert_eq!(
        ob.enqueue(secs(0), signed(26, 1, 5)),
        Err(OutboxError::Full { max_items: 25 })
    );
    assert_eq!(ob.len().unwrap(), 25, "the queue is unchanged");
    assert_eq!(ob.due(secs(0), 1_000).unwrap(), before);
    // an account that is queued already still takes a newer version at the limit
    assert_eq!(
        ob.enqueue(secs(0), signed(7, 2, 5)).unwrap(),
        Enqueued::Replaced
    );
    // room is made by completing an item
    ob.report(secs(0), &acct(1), 1, Ok(SinkAnswer::Applied), &mut Fixed(0))
        .unwrap();
    assert_eq!(
        ob.enqueue(secs(0), signed(26, 1, 5)).unwrap(),
        Enqueued::Queued
    );
}

#[test]
fn n19_the_default_bound_is_a_hundred_thousand_accounts() {
    let mut ob = outbox(OutboxConfig::default());
    let id = |n: u32| {
        let mut bytes = [0u8; 16];
        bytes[..4].copy_from_slice(&n.to_be_bytes());
        AccountId::from_bytes(bytes)
    };
    let one = |n: u32| SignedEntitlement {
        account: id(n),
        ..signed(1, 1, 5)
    };
    for n in 0..100_000u32 {
        ob.enqueue(secs(0), one(n)).unwrap();
    }
    assert_eq!(
        ob.enqueue(secs(0), one(100_000)),
        Err(OutboxError::Full { max_items: 100_000 })
    );
    assert_eq!(ob.len().unwrap(), 100_000);
}

/// A queue whose calls fail when told to: a store failure is an error and never a silent drop.
struct FailingOutbox {
    inner: MemOutbox,
    fail_get: bool,
    fail_put: bool,
    fail_remove: bool,
    fail_due: bool,
    fail_len: bool,
}

impl FailingOutbox {
    fn new() -> FailingOutbox {
        FailingOutbox {
            inner: MemOutbox::new(),
            fail_get: false,
            fail_put: false,
            fail_remove: false,
            fail_due: false,
            fail_len: false,
        }
    }
}

impl OutboxStore for FailingOutbox {
    fn get(&self, a: &AccountId) -> Result<Option<Queued>, StoreError> {
        if self.fail_get {
            Err(StoreError::Unavailable)
        } else {
            self.inner.get(a)
        }
    }
    fn put(&mut self, q: Queued) -> Result<(), StoreError> {
        if self.fail_put {
            Err(StoreError::Unavailable)
        } else {
            self.inner.put(q)
        }
    }
    fn remove(&mut self, a: &AccountId, v: u64) -> Result<bool, StoreError> {
        if self.fail_remove {
            Err(StoreError::Unavailable)
        } else {
            self.inner.remove(a, v)
        }
    }
    fn due(&self, now: crate::ServiceTime, limit: usize) -> Result<Vec<Queued>, StoreError> {
        if self.fail_due {
            Err(StoreError::Unavailable)
        } else {
            self.inner.due(now, limit)
        }
    }
    fn len(&self) -> Result<usize, StoreError> {
        if self.fail_len {
            Err(StoreError::Unavailable)
        } else {
            self.inner.len()
        }
    }
}

#[test]
fn n19_a_store_failure_is_an_error_and_never_a_silent_drop() {
    let down = OutboxError::Store(StoreError::Unavailable);
    let mut ob = Outbox::new(FailingOutbox::new(), OutboxConfig::default()).unwrap();

    // enqueue: the read, the count and the write each fail: an error, and nothing is queued
    ob.store_mut().fail_get = true;
    assert_eq!(ob.enqueue(secs(0), signed(1, 1, 5)), Err(down));
    ob.store_mut().fail_get = false;
    ob.store_mut().fail_len = true;
    assert_eq!(ob.enqueue(secs(0), signed(1, 1, 5)), Err(down));
    ob.store_mut().fail_len = false;
    ob.store_mut().fail_put = true;
    assert_eq!(ob.enqueue(secs(0), signed(1, 1, 5)), Err(down));
    ob.store_mut().fail_put = false;
    assert!(ob.is_empty().unwrap());
    ob.enqueue(secs(0), signed(1, 1, 5)).unwrap();

    // due: an error, never an empty list
    ob.store_mut().fail_due = true;
    assert_eq!(ob.due(secs(0), 10), Err(down));
    ob.store_mut().fail_due = false;

    // report: a failed removal after `Applied` is an error and the item stays, so the next report completes it
    ob.store_mut().fail_remove = true;
    assert_eq!(
        ob.report(secs(0), &acct(1), 1, Ok(SinkAnswer::Applied), &mut Fixed(0)),
        Err(down)
    );
    ob.store_mut().fail_remove = false;
    assert_eq!(ob.len().unwrap(), 1);
    // a failed reschedule after a lost answer is an error too
    ob.store_mut().fail_put = true;
    assert_eq!(
        ob.report(secs(0), &acct(1), 1, Err(SinkError::Lost), &mut Fixed(0)),
        Err(down)
    );
    ob.store_mut().fail_put = false;
    assert_eq!(
        ob.report(secs(0), &acct(1), 1, Ok(SinkAnswer::Applied), &mut Fixed(0))
            .unwrap(),
        Next::Done
    );
    assert!(ob.is_empty().unwrap());

    // resubmit_since and drain_once pass the failure on
    ob.store_mut().fail_get = true;
    let mut stream = vec![signed(1, 1, 90)].into_iter();
    assert_eq!(ob.resubmit_since(secs(10 * 86_400), &mut stream), Err(down));
    struct Never;
    impl Sink for Never {
        fn put(&mut self, _: &SignedEntitlement) -> Result<SinkAnswer, SinkError> {
            Err(SinkError::Unavailable)
        }
    }
    ob.store_mut().fail_get = false;
    ob.enqueue(secs(0), signed(2, 1, 5)).unwrap();
    ob.store_mut().fail_put = true;
    assert_eq!(
        ob.drain_once(secs(0), 10, &mut Never, &mut Fixed(0)),
        Err(down)
    );
}

#[test]
fn a_bad_configuration_is_refused() {
    for config in [
        OutboxConfig {
            base: Secs::new(0),
            ..OutboxConfig::default()
        },
        OutboxConfig {
            max: Secs::new(1),
            ..OutboxConfig::default()
        },
        OutboxConfig {
            max_items: 0,
            ..OutboxConfig::default()
        },
        OutboxConfig {
            max_attempts_before_page: 0,
            ..OutboxConfig::default()
        },
    ] {
        assert_eq!(
            Outbox::new(MemOutbox::new(), config).err(),
            Some(OutboxError::BadConfig)
        );
    }
}

#[test]
fn hand_over_signs_queues_and_marks_in_that_order() {
    let book = book();
    let mut l = ledger(&book);
    let mut ob = outbox(OutboxConfig::default());
    let draft = l
        .apply(day(1000), grant(1, "P1", 30, 1))
        .unwrap()
        .draft
        .unwrap();
    let handed = hand_over(
        &mut l,
        &mut ob,
        &ProvisionalCanon,
        &FastSigner,
        secs(5),
        &draft,
    )
    .unwrap();
    assert_eq!((handed.enqueued, handed.marked), (Enqueued::Queued, Ok(())));
    let queued = ob.due(secs(5), 10).unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(
        queued[0].bytes,
        ProvisionalCanon.signing_bytes(&draft).unwrap()
    );
    assert_eq!(l.state(&acct(1)).unwrap().unwrap().handed_over, 1);

    // a draft that cannot be signed is queued nowhere and marked nowhere
    let zero = crate::EntitlementDraft {
        version: 0,
        ..draft.clone()
    };
    assert!(hand_over(
        &mut l,
        &mut ob,
        &ProvisionalCanon,
        &FastSigner,
        secs(5),
        &zero
    )
    .is_err());
    assert_eq!(ob.len().unwrap(), 1);

    // a failed queue leaves the draft owed: the ledger does not mark what was not queued
    let d2 = l
        .apply(day(1001), grant(1, "P1", 30, 2))
        .unwrap()
        .draft
        .unwrap();
    let mut broken = Outbox::new(FailingOutbox::new(), OutboxConfig::default()).unwrap();
    broken.store_mut().fail_put = true;
    assert!(hand_over(
        &mut l,
        &mut broken,
        &ProvisionalCanon,
        &FastSigner,
        secs(5),
        &d2
    )
    .is_err());
    let st = l.state(&acct(1)).unwrap().unwrap();
    assert_eq!(
        (st.version, st.handed_over),
        (2, 1),
        "version 2 is still owed"
    );
    // and the pass finds it
    let page = crate::daily_pass(&mut l, day(1002), crate::PageToken::START).unwrap();
    assert_eq!(page.drafts, vec![d2]);
    // nothing in this test touched a store it should not have: the account store is a plain MemStore
    let _ = l.store().get(&acct(1)).unwrap();
}

#[test]
fn n19_a_stream_that_never_ends_is_an_error_and_a_batch_is_clamped() {
    // a stream of entitlements issued before the snapshot queues nothing and never ends
    let mut ob = outbox(OutboxConfig::default());
    let mut endless = std::iter::repeat(signed(1, 1, 1));
    assert_eq!(
        ob.resubmit_since(secs(10 * 86_400), &mut endless),
        Err(OutboxError::ScanTooLong)
    );
    assert!(ob.is_empty().unwrap());

    // `due` hands out at most MAX_DUE_BATCH, however many are asked for
    let mut ob = outbox(OutboxConfig::default());
    for n in 0..(MAX_DUE_BATCH as u32 + 200) {
        let mut bytes = [0u8; 16];
        bytes[..4].copy_from_slice(&n.to_be_bytes());
        let one = SignedEntitlement {
            account: AccountId::from_bytes(bytes),
            ..signed(1, 1, 5)
        };
        ob.enqueue(secs(0), one).unwrap();
    }
    assert_eq!(ob.due(secs(0), usize::MAX).unwrap().len(), MAX_DUE_BATCH);
    assert!(ob.due(secs(0), 0).unwrap().is_empty());
}

#[test]
fn the_default_limits_are_the_briefs() {
    let config = OutboxConfig::default();
    assert_eq!(
        (
            config.base,
            config.max,
            config.max_items,
            config.max_attempts_before_page
        ),
        (Secs::new(5), Secs::new(3600), 100_000, 12)
    );
}

#[test]
fn settling_a_fast_forward_the_ledger_is_already_past_hands_nothing_over() {
    let book = book();
    let mut l = ledger(&book);
    let mut ob = outbox(OutboxConfig::default());
    let d = l
        .apply(day(1000), grant(1, "P1", 30, 1))
        .unwrap()
        .draft
        .unwrap();
    l.handed_over(&acct(1), d.version).unwrap();
    let past = [crate::FastForward {
        account: acct(1),
        current: 0,
    }];
    let settled = settle_fast_forwards(
        &mut l,
        &mut ob,
        &ProvisionalCanon,
        &FastSigner,
        secs(1),
        day(1001),
        &past,
    );
    assert_eq!(
        settled,
        crate::Settled::default(),
        "nothing to move and nothing owed"
    );
    assert!(ob.is_empty().unwrap());
    // an account the ledger has no entitlement for cannot be fast-forwarded
    let unknown = [crate::FastForward {
        account: acct(8),
        current: 3,
    }];
    let refused = settle_fast_forwards(
        &mut l,
        &mut ob,
        &ProvisionalCanon,
        &FastSigner,
        secs(1),
        day(1001),
        &unknown,
    );
    assert_eq!(
        refused,
        crate::Settled {
            handed: 0,
            failed: vec![crate::SettleFailure {
                account: acct(8),
                why: crate::SettleError::Ledger(crate::LedgerError::UnknownAccount),
            }],
        }
    );
    // one request that cannot be settled holds up no other: the unknown account first, then a good one
    let a_registry_ahead = [
        crate::FastForward {
            account: acct(8),
            current: 3,
        },
        crate::FastForward {
            account: acct(1),
            current: 9,
        },
    ];
    let both = settle_fast_forwards(
        &mut l,
        &mut ob,
        &ProvisionalCanon,
        &FastSigner,
        secs(1),
        day(1001),
        &a_registry_ahead,
    );
    assert_eq!(
        (both.handed, both.failed.len()),
        (1, 1),
        "the second request was settled after the first failed"
    );
    assert_eq!(l.state(&acct(1)).unwrap().unwrap().version, 10);
}

#[test]
fn n15_a_registry_that_holds_this_version_with_other_bytes_fast_forwards() {
    // the word is S9d's, and the one refusal that is not a page
    assert!(RefusalCode::new(crate::ENTITLEMENT_CONFLICT)
        .unwrap()
        .is_entitlement_conflict());
    assert!(!RefusalCode::new("bad_entitlement")
        .unwrap()
        .is_entitlement_conflict());
    let mut ob = outbox(OutboxConfig::default());
    ob.enqueue(secs(0), signed(1, 6, 5)).unwrap();
    let conflict = SinkAnswer::Refused(RefusalCode::new("entitlement_conflict").unwrap());
    let next = ob
        .report(secs(0), &acct(1), 6, Ok(conflict), &mut Fixed(0))
        .unwrap();
    assert_eq!(next, Next::FastForward(6));
    assert_eq!(
        ob.len().unwrap(),
        1,
        "the item stays until the new version replaces it"
    );

    // end to end: the `accounts` database was restored and issued version 6 again, with other content than the
    // registry's version 6
    let book = book();
    let mut l = ledger(&book);
    for n in 1..=6u64 {
        l.apply(day(1000), grant(1, "P1", 30, n)).unwrap();
    }
    l.handed_over(&acct(1), 6).unwrap();
    let latest = l.state(&acct(1)).unwrap().unwrap();
    let mut reg = Registry::fast();
    reg.plant(
        acct(1),
        Held {
            version: 6,
            bytes: vec![0xEE],
        },
    );
    let mut ob = outbox(OutboxConfig::default());
    let v6 = crate::sign(&draft_for(&latest), &ProvisionalCanon, &FastSigner).unwrap();
    ob.enqueue(secs(0), v6).unwrap();

    struct Direct<'r>(&'r mut Registry);
    impl Sink for Direct<'_> {
        fn put(&mut self, e: &SignedEntitlement) -> Result<SinkAnswer, SinkError> {
            Ok(self.0.put(e))
        }
    }
    let report = ob
        .drain_once(secs(0), 10, &mut Direct(&mut reg), &mut Fixed(0))
        .unwrap();
    assert_eq!(
        report.fast_forward,
        vec![crate::FastForward {
            account: acct(1),
            current: 6
        }]
    );
    assert!(report.pages.is_empty(), "a conflict is not a page");
    let settled = settle_fast_forwards(
        &mut l,
        &mut ob,
        &ProvisionalCanon,
        &FastSigner,
        secs(1),
        day(1001),
        &report.fast_forward,
    );
    assert_eq!(settled.handed, 1);
    assert!(settled.failed.is_empty());
    let report = ob
        .drain_once(secs(1_000_000), 10, &mut Direct(&mut reg), &mut Fixed(0))
        .unwrap();
    assert_eq!(report.done, 1);
    assert_eq!(
        reg.held(&acct(1)).unwrap().version,
        7,
        "the registry ends at the next version"
    );
    assert_eq!(l.state(&acct(1)).unwrap().unwrap().version, 7);
}
