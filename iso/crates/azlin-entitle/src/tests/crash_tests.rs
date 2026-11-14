//! N17: a crash at every point resumes. The service handles an event in steps: the ledger applies it (a write), the draft
//! is signed and queued (a write) and marked handed over (a write), the outbox submits it (the registry receives it)
//! and removes it when the registry has answered (a write). A crash is injected BEFORE and AFTER each of these durable
//! operations (after: the effect is there and the caller never learns); the service restarts from its stores (the same
//! account store, queue and registry), runs its recovery, and the registry must hold what the ledger says, with no event
//! applied twice. Exhaustive over every operation of seven event kinds, then a seeded sweep of double crashes.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use super::*;
use crate::sim::{draft_of, FastSigner, Registry};
use crate::{
    daily_pass, hand_over, settle_fast_forwards, AccountStore, Canon, DuePage, Jitter, Ledger,
    MemOutbox, Outbox, OutboxConfig, OutboxStore, PageToken, ProvisionalCanon, Queued, ServiceTime,
    SignedEntitlement, Sink, SinkAnswer, SinkError, StoreError,
};

/// The cut: operation number `at` of the run (counted from the moment the fuse is armed) fails, before or after it takes
/// effect.
struct Fuse {
    count: Cell<u64>,
    at: Cell<Option<(u64, bool)>>,
    fired: Cell<bool>,
}

impl Fuse {
    fn new() -> Rc<Fuse> {
        Rc::new(Fuse {
            count: Cell::new(0),
            at: Cell::new(None),
            fired: Cell::new(false),
        })
    }

    fn arm(&self, at: u64, after: bool) {
        self.count.set(0);
        self.fired.set(false);
        self.at.set(Some((at, after)));
    }

    fn disarm(&self) {
        self.at.set(None);
        self.fired.set(false);
    }

    /// An operation is about to take effect: its number, and the crash if the cut is before it. A process that has
    /// crashed does nothing more: once the fuse has fired, every later operation fails too.
    fn enter(&self) -> (u64, Result<(), StoreError>) {
        let k = self.count.get();
        self.count.set(k + 1);
        if self.fired.get() || self.at.get() == Some((k, false)) {
            self.fired.set(true);
            return (k, Err(StoreError::Unavailable));
        }
        (k, Ok(()))
    }

    /// The operation took effect: the crash if the cut is after it.
    fn leave(&self, k: u64) -> Result<(), StoreError> {
        if self.at.get() == Some((k, true)) {
            self.fired.set(true);
            return Err(StoreError::Unavailable);
        }
        Ok(())
    }
}

/// The durable state: what survives a crash.
struct World {
    book: PlanTable,
    accounts: Rc<RefCell<MemStore>>,
    queue: Rc<RefCell<MemOutbox>>,
    registry: Rc<RefCell<Registry>>,
    fuse: Rc<Fuse>,
}

impl World {
    fn new() -> World {
        World {
            book: book(),
            accounts: Rc::new(RefCell::new(MemStore::new())),
            queue: Rc::new(RefCell::new(MemOutbox::new())),
            registry: Rc::new(RefCell::new(Registry::fast())),
            fuse: Fuse::new(),
        }
    }
}

struct Accounts(Rc<RefCell<MemStore>>, Rc<Fuse>);

impl AccountStore for Accounts {
    fn get(&self, a: &AccountId) -> Result<Option<crate::AccountState>, StoreError> {
        self.0.borrow().get(a)
    }
    fn put_cas(
        &mut self,
        a: &AccountId,
        expect: u64,
        new: crate::AccountState,
    ) -> Result<(), StoreError> {
        let (k, before) = self.1.enter();
        before?;
        let result = self.0.borrow_mut().put_cas(a, expect, new);
        self.1.leave(k)?;
        result
    }
    fn accounts_due(&self, day: Day, page: PageToken, limit: usize) -> Result<DuePage, StoreError> {
        self.0.borrow().accounts_due(day, page, limit)
    }
}

struct Queue(Rc<RefCell<MemOutbox>>, Rc<Fuse>);

impl OutboxStore for Queue {
    fn get(&self, a: &AccountId) -> Result<Option<Queued>, StoreError> {
        self.0.borrow().get(a)
    }
    fn put(&mut self, q: Queued) -> Result<(), StoreError> {
        let (k, before) = self.1.enter();
        before?;
        let result = self.0.borrow_mut().put(q);
        self.1.leave(k)?;
        result
    }
    fn remove(&mut self, a: &AccountId, v: u64) -> Result<bool, StoreError> {
        let (k, before) = self.1.enter();
        before?;
        let result = self.0.borrow_mut().remove(a, v);
        self.1.leave(k)?;
        result
    }
    fn due(&self, now: ServiceTime, limit: usize) -> Result<Vec<Queued>, StoreError> {
        self.0.borrow().due(now, limit)
    }
    fn len(&self) -> Result<usize, StoreError> {
        self.0.borrow().len()
    }
}

/// The network to the registry: a submission is an operation too (it can be cut before it arrives, or after it was
/// applied with the answer never read).
struct Wire(Rc<RefCell<Registry>>, Rc<Fuse>);

impl Sink for Wire {
    fn put(&mut self, e: &SignedEntitlement) -> Result<SinkAnswer, SinkError> {
        let (k, before) = self.1.enter();
        before.map_err(|_| SinkError::Lost)?;
        let answer = self.0.borrow_mut().put(e);
        self.1.leave(k).map_err(|_| SinkError::Lost)?;
        Ok(answer)
    }
}

struct Calm;

impl Jitter for Calm {
    fn percent(&mut self) -> u8 {
        0
    }
}

/// What the service does when something happens.
#[derive(Clone)]
enum Action {
    Event(Event),
    Pass,
}

/// The service handles one action: the ledger, the hand-over, one round of the outbox, the fast-forwards it asks for.
/// `Err` is the crash (or a real failure: the caller checks the fuse).
fn handle(world: &World, today: u32, now: i64, action: &Action) -> Result<(), String> {
    let mut ledger = Ledger::new(
        Accounts(world.accounts.clone(), world.fuse.clone()),
        &world.book,
    );
    let mut outbox = Outbox::new(
        Queue(world.queue.clone(), world.fuse.clone()),
        OutboxConfig::default(),
    )
    .unwrap();
    let mut wire = Wire(world.registry.clone(), world.fuse.clone());
    let at = secs(now);
    let mut drafts = Vec::new();
    match action {
        Action::Event(event) => {
            let applied = ledger
                .apply(day(today), event.clone())
                .map_err(|e| format!("apply: {e}"))?;
            drafts.extend(applied.draft);
        }
        Action::Pass => {
            let mut page = PageToken::START;
            loop {
                let done =
                    daily_pass(&mut ledger, day(today), page).map_err(|e| format!("pass: {e}"))?;
                drafts.extend(done.drafts);
                match done.next {
                    Some(next) => page = next,
                    None => break,
                }
            }
        }
    }
    for draft in &drafts {
        hand_over(
            &mut ledger,
            &mut outbox,
            &ProvisionalCanon,
            &FastSigner,
            at,
            draft,
        )
        .map_err(|e| format!("hand over: {e}"))?;
    }
    let report = outbox
        .drain_once(at, 100, &mut wire, &mut Calm)
        .map_err(|e| format!("drain: {e}"))?;
    let settled = settle_fast_forwards(
        &mut ledger,
        &mut outbox,
        &ProvisionalCanon,
        &FastSigner,
        at,
        day(today),
        &report.fast_forward,
    );
    if let Some(failure) = settled.failed.first() {
        return Err(format!("fast-forward: {}", failure.why));
    }
    Ok(())
}

/// Rounds of the outbox until it is empty (the registry answers: no fuse armed).
fn drain(world: &World, today: u32, now: &mut i64) {
    for _ in 0..50 {
        if world.queue.borrow().len().unwrap() == 0 {
            return;
        }
        *now += 4_000; // past every backoff
        let mut ledger = Ledger::new(
            Accounts(world.accounts.clone(), world.fuse.clone()),
            &world.book,
        );
        let mut outbox = Outbox::new(
            Queue(world.queue.clone(), world.fuse.clone()),
            OutboxConfig::default(),
        )
        .unwrap();
        let mut wire = Wire(world.registry.clone(), world.fuse.clone());
        let report = outbox
            .drain_once(secs(*now), 100, &mut wire, &mut Calm)
            .unwrap();
        let settled = settle_fast_forwards(
            &mut ledger,
            &mut outbox,
            &ProvisionalCanon,
            &FastSigner,
            secs(*now),
            day(today),
            &report.fast_forward,
        );
        assert!(settled.failed.is_empty(), "{:?}", settled.failed);
    }
    panic!("the outbox did not drain");
}

/// The state of each account the ledger knows, in the words a comparison needs: tier, period, version, held reversals.
type Snapshot = BTreeMap<AccountId, (Option<TierId>, Option<Day>, u64, usize)>;

/// The state of each account the ledger knows.
fn snapshot(world: &World) -> Snapshot {
    world
        .accounts
        .borrow()
        .iter()
        .map(|(id, s)| {
            (
                *id,
                (s.tier.clone(), s.period_until, s.version, s.pending.len()),
            )
        })
        .collect()
}

/// Every way the registry differs from the ledger's latest entitlement of an account.
fn problems(world: &World) -> Vec<String> {
    let mut out = Vec::new();
    for (id, state) in world.accounts.borrow().iter() {
        let held = world.registry.borrow().held(id).cloned();
        match (draft_of(&world.book, id, state), held) {
            (Some(draft), Some(have)) => {
                let bytes = ProvisionalCanon.signing_bytes(&draft).unwrap();
                if have.version != state.version || have.bytes != bytes {
                    out.push(format!(
                        "{id:?}: registry version {} vs ledger {}",
                        have.version, state.version
                    ));
                }
            }
            (Some(_), None) => out.push(format!(
                "{id:?}: the registry never got version {}",
                state.version
            )),
            (None, Some(have)) => out.push(format!(
                "{id:?}: the registry holds version {} of an account with no entitlement",
                have.version
            )),
            (None, None) => {}
        }
        if state.owed() {
            out.push(format!("{id:?}: version {} is still owed", state.version));
        }
    }
    out
}

/// The seven kinds of work, each with a world that is ready for it.
#[derive(Clone, Copy, Debug)]
enum Work {
    GrantNew,
    GrantExisting,
    RefundNormal,
    RefundFirst,
    TierChange,
    Invite,
    Lapse,
}

const WORKS: [Work; 7] = [
    Work::GrantNew,
    Work::GrantExisting,
    Work::RefundNormal,
    Work::RefundFirst,
    Work::TierChange,
    Work::Invite,
    Work::Lapse,
];

/// A world with account 1 paid (a grant of 30 days on day 1000, version 1, handed over, in the registry), and the
/// action, the day and the time of the work.
fn prepare(work: Work) -> (World, Action, u32, i64) {
    let world = World::new();
    let mut now = 1_000_000;
    handle(&world, 1000, now, &Action::Event(grant(1, "P1", 30, 1))).unwrap();
    drain(&world, 1000, &mut now);
    let (action, today) = match work {
        Work::GrantNew => (Action::Event(grant(2, "P1", 30, 10)), 1000),
        Work::GrantExisting => (Action::Event(grant(1, "P2", 30, 11)), 1005),
        Work::RefundNormal => (Action::Event(reduce(1, 10, 12, 1)), 1005),
        Work::RefundFirst => (Action::Event(reduce(1, 10, 13, 14)), 1005),
        Work::TierChange => (Action::Event(change(1, "T5", 15)), 1005),
        Work::Invite => (Action::Event(invite(3, "B10", Some(2000))), 1000),
        Work::Lapse => (Action::Pass, 1100),
    };
    (world, action, today, now + 100)
}

/// A clean run of the work: what the world looks like when nothing goes wrong.
fn golden(work: Work) -> (Snapshot, u64) {
    let (world, action, today, mut now) = prepare(work);
    world.fuse.arm(u64::MAX, false); // counts the durable operations of the clean run
    handle(&world, today, now, &action).unwrap();
    let operations = world.fuse.count.get();
    world.fuse.disarm();
    drain(&world, today, &mut now);
    assert!(
        problems(&world).is_empty(),
        "{work:?}: {:?}",
        problems(&world)
    );
    (snapshot(&world), operations)
}

/// The recovery after a crash: the source redelivers the event (when it does), the daily pass runs the next day, the
/// outbox drains.
fn recover(world: &World, action: &Action, today: u32, mut now: i64, redeliver: bool) {
    world.fuse.disarm();
    now += 10_000;
    if redeliver {
        handle(world, today, now, action).unwrap();
    }
    handle(world, today + 1, now, &Action::Pass).unwrap();
    drain(world, today + 1, &mut now);
}

#[test]
fn n17_a_crash_at_every_point_resumes() {
    let mut cuts = 0usize;
    for work in WORKS {
        let (want, operations) = golden(work);
        assert!(
            operations >= 1,
            "{work:?}: a run with no durable operation has nothing to cut"
        );
        for at in 0..operations {
            for after in [false, true] {
                for redeliver in [true, false] {
                    let (world, action, today, now) = prepare(work);
                    world.fuse.arm(at, after);
                    let crashed = handle(&world, today, now, &action);
                    assert!(
                        world.fuse.fired.get(),
                        "{work:?} cut {at} after={after}: the cut did not fire: {crashed:?}"
                    );
                    assert!(
                        crashed.is_err(),
                        "{work:?} cut {at} after={after}: a crash must end the run"
                    );
                    cuts += 1;
                    recover(&world, &action, today, now, redeliver);
                    let found = problems(&world);
                    assert!(
                        found.is_empty(),
                        "{work:?} cut {at} after={after} redeliver={redeliver}: {found:?}"
                    );
                    if redeliver {
                        // no event applied twice, none lost: the ledger ends exactly where a clean run ends
                        let got = snapshot(&world);
                        assert_eq!(got.len(), want.len(), "{work:?} cut {at} after={after}");
                        for (id, (tier, period, version, pending)) in &want {
                            let (g_tier, g_period, g_version, g_pending) = &got[id];
                            assert_eq!(
                                (g_tier, g_period, g_pending),
                                (tier, period, pending),
                                "{work:?} cut {at} after={after}: {id:?}"
                            );
                            assert_eq!(g_version, version, "{work:?} cut {at} after={after}: {id:?}: the version moves once per event");
                        }
                    }
                }
            }
        }
    }
    // 7 kinds of work, each cut before and after each of its durable operations, with and without the source's retry
    assert!(cuts >= 7 * 2 * 2 * 3, "{cuts} cuts");
}

#[test]
fn n17_two_crashes_in_a_row_resume_too() {
    let mut rng = Rng(17);
    let mut runs = 0usize;
    for _ in 0..400 {
        let work = WORKS[usize::try_from(rng.below(7)).unwrap()];
        let (want, operations) = golden(work);
        let (world, action, today, now) = prepare(work);
        world.fuse.arm(rng.below(operations), rng.chance(50));
        let first = handle(&world, today, now, &action);
        assert!(first.is_err() && world.fuse.fired.get(), "{work:?}");

        // the restart crashes too, somewhere in its first operations
        world.fuse.arm(rng.below(operations + 2), rng.chance(50));
        let _ = handle(&world, today, now + 5_000, &action);
        world.fuse.disarm();
        // a third attempt (the daily pass) may crash again
        world.fuse.arm(rng.below(operations + 2), rng.chance(50));
        let _ = handle(&world, today + 1, now + 6_000, &Action::Pass);

        recover(&world, &action, today, now + 7_000, true);
        let found = problems(&world);
        assert!(found.is_empty(), "{work:?}: {found:?}");
        let got = snapshot(&world);
        for (id, (tier, period, _, pending)) in &want {
            let (g_tier, g_period, _, g_pending) = &got[id];
            assert_eq!(
                (g_tier, g_period, g_pending),
                (tier, period, pending),
                "{work:?}: {id:?}"
            );
        }
        runs += 1;
    }
    assert_eq!(runs, 400);
}
