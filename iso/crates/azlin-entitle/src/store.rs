//! The state the payments service keeps per account, the store behind it, and the in-memory store
//! (planning/architecture.md 4.1 "a payment: ... `accounts` (claim, period) -> an entitlement signed with the payments
//! key", 1.4 rule 4 "every limit stated up front"; build unit S13, lane W1-S13a).
//!
//! The brief's `AccountState { tier, period_until, version, seen, last_issued }` has three more fields here, each
//! with the row of the drift register that explains it (X-DELTA-W1S13A-10 to -12):
//!
//! - `rev`: the CAS key of the STORE. Writes that change what the account remembers without issuing an entitlement
//!   (the `seen` ring, a reversal that waits for its grant, the hand-over mark) would be lost to a concurrent writer if
//!   the CAS key moved only with entitlement versions; `rev` moves with every write, `version` only with an entitlement.
//! - `handed_over`: the highest version whose draft was handed to the outbox. `version > handed_over` means a draft is
//!   OWED: the event was applied here, but a crash may have come before the draft was queued (N17). The daily pass and
//!   a repeated event issue it again; the outbox collapses repeats.
//! - `pending`: reversals that arrived before the grant they undo (N5), bounded.
//!
//! The store is the seam of the integration (S13-INT-3: SQL over the `accounts` database, S4's schema); [`MemStore`]
//! is the reference and the tests' double, and [`conformance`] is the suite the SQL store must pass (N22).

use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound;

use azlin_proto::units::Days;
use azlin_regbase::EntitlementState;

use crate::draft::state_at;
use crate::ids::{AccountId, Day, EventId, TierId};

/// How many recent once-only ids an account remembers. An event happens once per period or less, so 64 covers years;
/// the integration's own once-only tables (the spent-token set, `webhook_events`, the redeemed vouchers) are the FIRST
/// line of defence and this ring the second: an id that left the ring and arrives again is accepted, which extends the
/// period twice (drift row X-DELTA-W1S13A-20; N3 says so).
///
/// Caller: [`SeenIds::insert`] in this crate.
pub const MAX_SEEN: usize = 64;

/// How many reversals an account holds while their grants are still to come. The 17th is refused with
/// [`LedgerError::PendingFull`](crate::LedgerError::PendingFull); nothing is evicted (a dropped reversal is a free
/// period).
///
/// Caller: [`PendingReversals::hold`] in this crate.
pub const MAX_PENDING: usize = 16;

/// The most accounts a page of [`AccountStore::accounts_due`] holds: the daily pass's page size (N9: "pages of 1,000").
///
/// Caller: [`daily_pass`](crate::daily_pass) and [`MemStore`] in this crate.
pub const MAX_PAGE: usize = 1_000;

/// Why a store call did not do what it was asked. A failed read is `Unavailable`, never an absent row.
///
/// Seam: returned by the [`AccountStore`] and [`OutboxStore`](crate::OutboxStore) implementations; first caller is
/// S13-INT-3's SQL stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// The row changed since it was read (the CAS key moved), or it exists and the caller expected it not to.
    #[error("the row changed since it was read")]
    Conflict,
    /// The store could not be reached or answered with an error: nothing is known about the row.
    #[error("the store could not be reached or failed")]
    Unavailable,
    /// A stored row does not read back as a valid value, or a value offered for storage breaks its invariants.
    #[error("a row is not a valid value")]
    Corrupt,
    /// A page limit of 0 or over [`MAX_PAGE`].
    #[error("a page holds 1 to 1000 accounts")]
    BadLimit,
}

/// Why a state, a seen ring or a list of held reversals is not valid.
///
/// Seam: the error of the constructors below and of [`AccountState::check`]; first caller is S13-INT-3's SQL store,
/// which rebuilds a state from a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StateError {
    /// More than [`MAX_SEEN`] seen ids.
    #[error("more than 64 seen ids")]
    SeenTooMany,
    /// An id twice in the seen ring.
    #[error("an id twice in the seen ring")]
    SeenRepeat,
    /// More than [`MAX_PENDING`] held reversals.
    #[error("more than 16 held reversals")]
    PendingTooMany,
    /// A chain twice among the held reversals.
    #[error("a chain twice among the held reversals")]
    PendingRepeat,
    /// A version above 0 has a tier and an issue day; version 0 has neither.
    #[error("the version, the tier and the issue day do not go together")]
    Shape,
    /// `handed_over` is above `version`.
    #[error("handed_over is above the version")]
    HandedOverAhead,
}

/// A bounded ring of the most recent once-only ids an account applied, oldest first. See [`MAX_SEEN`].
///
/// Seam: first caller is the ledger in this crate; S13-INT-3's SQL store persists it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeenIds(VecDeque<EventId>);

/// Caller: the ledger in this crate.
impl SeenIds {
    /// An empty ring.
    #[must_use]
    pub fn new() -> SeenIds {
        SeenIds::default()
    }

    /// The ring of `ids` (oldest first), as a store reads it back.
    ///
    /// # Errors
    ///
    /// [`StateError::SeenTooMany`] for more than [`MAX_SEEN`] ids, [`StateError::SeenRepeat`] for a repeated id.
    pub fn from_ids(ids: impl IntoIterator<Item = EventId>) -> Result<SeenIds, StateError> {
        let mut ring = SeenIds::new();
        for id in ids {
            if ring.0.len() >= MAX_SEEN {
                return Err(StateError::SeenTooMany);
            }
            if ring.0.contains(&id) {
                return Err(StateError::SeenRepeat);
            }
            ring.0.push_back(id);
        }
        Ok(ring)
    }

    /// Whether `id` is in the ring.
    #[must_use]
    pub fn contains(&self, id: &EventId) -> bool {
        self.0.contains(id)
    }

    /// Adds `id`, dropping the oldest at [`MAX_SEEN`]; false when it was in the ring already.
    pub fn insert(&mut self, id: EventId) -> bool {
        if self.0.contains(&id) {
            return false;
        }
        if self.0.len() >= MAX_SEEN {
            self.0.pop_front();
        }
        self.0.push_back(id);
        true
    }

    /// How many ids the ring holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the ring is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The ids, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &EventId> {
        self.0.iter()
    }
}

/// Reversals (refunds, chargebacks) that arrived before the grant they undo, keyed by the grant's id (the "chain",
/// drift row X-DELTA-W1S13A-10), with the days they take back. When the grant arrives it nets against them (N5).
///
/// Seam: first caller is the ledger in this crate; S13-INT-3's SQL store persists it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingReversals(Vec<(EventId, Days)>);

/// Caller: the ledger in this crate.
impl PendingReversals {
    /// No held reversals.
    #[must_use]
    pub fn new() -> PendingReversals {
        PendingReversals::default()
    }

    /// The list as a store reads it back (insertion order).
    ///
    /// # Errors
    ///
    /// [`StateError::PendingTooMany`] for more than [`MAX_PENDING`] entries, [`StateError::PendingRepeat`] for a chain
    /// twice.
    pub fn from_entries(
        entries: impl IntoIterator<Item = (EventId, Days)>,
    ) -> Result<PendingReversals, StateError> {
        let mut list = PendingReversals::new();
        for (chain, days) in entries {
            if list.0.len() >= MAX_PENDING {
                return Err(StateError::PendingTooMany);
            }
            if list.0.iter().any(|(held, _)| *held == chain) {
                return Err(StateError::PendingRepeat);
            }
            list.0.push((chain, days));
        }
        Ok(list)
    }

    /// Holds `days` against the grant `chain`; a second reversal of one chain adds up.
    ///
    /// # Errors
    ///
    /// [`StateError::PendingTooMany`] when `chain` is new and [`MAX_PENDING`] chains are held; nothing changes.
    pub fn hold(&mut self, chain: EventId, days: Days) -> Result<(), StateError> {
        if let Some((_, held)) = self.0.iter_mut().find(|(held, _)| *held == chain) {
            *held = Days::new(held.get().saturating_add(days.get()));
            return Ok(());
        }
        if self.0.len() >= MAX_PENDING {
            return Err(StateError::PendingTooMany);
        }
        self.0.push((chain, days));
        Ok(())
    }

    /// Removes and returns what is held against `chain`.
    pub fn take(&mut self, chain: &EventId) -> Option<Days> {
        let at = self.0.iter().position(|(held, _)| held == chain)?;
        Some(self.0.remove(at).1)
    }

    /// What is held, in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &(EventId, Days)> {
        self.0.iter()
    }

    /// How many chains are held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether nothing is held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The state the service keeps per account. See the module for the three fields the brief's list lacks.
///
/// `version == 0` is an account that has no entitlement yet (a "shell": reversals may be held for it, N5); every
/// other state has a tier and the day its latest entitlement was issued. [`AccountState::check`] is that rule.
///
/// Seam: persisted by S13-INT-3 over the `accounts` database (S4's schema).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountState {
    /// The store's CAS revision: 0 before the first write, then 1, 2, ... The STORE assigns it; a value offered to
    /// [`AccountStore::put_cas`] carries whatever and the store ignores it.
    pub rev: u64,
    /// The plan's name; none for a shell.
    pub tier: Option<TierId>,
    /// The day the paid period ends; none: no end (or no period yet, for a shell).
    pub period_until: Option<Day>,
    /// The version of the latest entitlement issued (the entitlement's version, monotone, 4.1); 0: none yet.
    pub version: u64,
    /// The day that entitlement was issued (its `issued_at`); none for a shell.
    pub last_issued: Option<Day>,
    /// The highest version whose draft was handed to the outbox.
    pub handed_over: u64,
    /// The most recent once-only ids applied.
    pub seen: SeenIds,
    /// The reversals waiting for their grants.
    pub pending: PendingReversals,
    /// So many of the days that are left came from a voucher or from the operator. Nobody gets money for them. The days that were
    /// paid for run first: with 20 of those and 30 from a voucher, a refund tomorrow can take 19 back, and one in three weeks none.
    pub gifts: Days,
}

/// Caller: the ledger, the daily pass and the stores in this crate.
impl AccountState {
    /// The state of an account the ledger has not issued an entitlement for.
    #[must_use]
    pub fn new() -> AccountState {
        AccountState {
            rev: 0,
            tier: None,
            period_until: None,
            version: 0,
            last_issued: None,
            handed_over: 0,
            seen: SeenIds::new(),
            pending: PendingReversals::new(),
            gifts: Days::new(0),
        }
    }

    /// The days from `today` to the end of the period; 0 when it is over or has no end.
    #[must_use]
    pub fn left(&self, today: Day) -> Days {
        self.period_until
            .and_then(|end| end.since(today))
            .unwrap_or(Days::new(0))
    }

    /// The days that somebody paid for and that nobody has used. Today counts as used.
    ///
    /// Example: an account has storage until the 31st, and ten of its days came from a voucher. On the 1st there are 30 days left, and
    /// 19 of them can be paid back: not today and not the ten. A clock that was set back behind the newest entitlement gives no used day
    /// back.
    #[must_use]
    pub fn paid_left(&self, today: Day) -> Days {
        let today = self.last_issued.map_or(today, |day| day.max(today));
        let later = self.left(today).get().saturating_sub(1);
        Days::new(later.saturating_sub(self.gifts.get()))
    }

    /// Whether the state keeps the rules of its shape.
    ///
    /// # Errors
    ///
    /// [`StateError::Shape`] when the version, the tier and the issue day do not go together,
    /// [`StateError::HandedOverAhead`] when `handed_over` is above `version`.
    pub fn check(&self) -> Result<(), StateError> {
        let issued = self.version > 0;
        if self.tier.is_some() != issued || self.last_issued.is_some() != issued {
            return Err(StateError::Shape);
        }
        if self.handed_over > self.version {
            return Err(StateError::HandedOverAhead);
        }
        Ok(())
    }

    /// The state word of the latest entitlement: the one derivation [`state_at`] at the day it was issued.
    #[must_use]
    pub fn registry_state(&self) -> EntitlementState {
        match self.last_issued {
            Some(issued) => state_at(self.period_until, issued),
            None => EntitlementState::Active,
        }
    }

    /// Whether a draft is owed: the latest version was applied and not yet handed to the outbox.
    #[must_use]
    pub fn owed(&self) -> bool {
        self.version > self.handed_over
    }

    /// Whether the period ended before `day` and the latest entitlement does not say so yet (N8: lapsed ONCE).
    #[must_use]
    pub fn lapse_due(&self, day: Day) -> bool {
        self.version > 0
            && matches!(self.period_until, Some(end) if end < day)
            && self.registry_state() == EntitlementState::Active
    }

    /// Whether the daily pass on `day` has something to issue for the account: a draft that is owed, or a lapse.
    /// This is the rule an [`AccountStore::accounts_due`] query implements (the SQL store as an indexed query).
    #[must_use]
    pub fn due_at(&self, day: Day) -> bool {
        self.version > 0 && (self.owed() || self.lapse_due(day))
    }
}

impl Default for AccountState {
    fn default() -> AccountState {
        AccountState::new()
    }
}

/// Where the next page of [`AccountStore::accounts_due`] starts: after an account id (keyset paging, so a row that
/// changes between two pages cannot make the next page skip or repeat a row; an offset would).
///
/// Seam: first caller is [`daily_pass`](crate::daily_pass) in this crate; S13-INT-3 keeps the token of the pass it
/// is in the middle of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PageToken(Option<AccountId>);

/// Caller: [`daily_pass`](crate::daily_pass) and the stores in this crate.
impl PageToken {
    /// The start of the list.
    pub const START: PageToken = PageToken(None);

    /// The page after `account`.
    #[must_use]
    pub const fn after(account: AccountId) -> PageToken {
        PageToken(Some(account))
    }

    /// The account the page starts after; none: the start.
    #[must_use]
    pub const fn position(&self) -> Option<&AccountId> {
        self.0.as_ref()
    }
}

/// One page of due accounts and where the next starts (none: this was the last).
///
/// Seam: the answer of [`AccountStore::accounts_due`]; first caller is S13-INT-3's SQL store.
pub type DuePage = (Vec<AccountId>, Option<PageToken>);

/// Where the ledger keeps its accounts: compare-and-set on a revision, and one bounded, keyset-paged query for the
/// daily pass.
///
/// The contract, which [`conformance`] checks (N22): `get` of an absent account is `Ok(None)` and a failed read is
/// `Err(Unavailable)`, never `Ok(None)`; `put_cas(a, 0, ..)` inserts only when the account is absent and
/// `put_cas(a, n, ..)` with `n > 0` replaces only the row whose `rev` is `n`, else `Err(Conflict)` with the row
/// unchanged; a successful write stores `rev = expect + 1` (1 for an insert); a state that breaks
/// [`AccountState::check`] is `Err(Corrupt)`; `accounts_due` lists the accounts for which [`AccountState::due_at`] is
/// true, in account-id order, at most `limit` of them, `next` naming the page after the last one listed and none at
/// the end, and a limit of 0 or over [`MAX_PAGE`] is `Err(BadLimit)`.
///
/// Seam: implemented over the `accounts` database by S13-INT-3 (the SQL store passes [`conformance`]); [`MemStore`] is
/// the in-memory one.
pub trait AccountStore {
    /// The state of `account`; none when there is none.
    ///
    /// # Errors
    ///
    /// [`StoreError`]: the read failed.
    fn get(&self, account: &AccountId) -> Result<Option<AccountState>, StoreError>;

    /// Replaces the account's state with `new` if its revision is still `expect_rev` (0: the account must not exist).
    ///
    /// # Errors
    ///
    /// [`StoreError::Conflict`] when the revision moved, [`StoreError::Corrupt`] for an invalid state, any other
    /// [`StoreError`] when the write failed (the row is then unchanged or the caller may not know: it reads again).
    fn put_cas(
        &mut self,
        account: &AccountId,
        expect_rev: u64,
        new: AccountState,
    ) -> Result<(), StoreError>;

    /// One page of the accounts due on `day`, after `page`, at most `limit`.
    ///
    /// # Errors
    ///
    /// [`StoreError::BadLimit`] for a limit of 0 or over [`MAX_PAGE`], any other [`StoreError`] when the read failed.
    fn accounts_due(&self, day: Day, page: PageToken, limit: usize) -> Result<DuePage, StoreError>;
}

/// The in-memory [`AccountStore`]: the reference of the contract and the tests' double.
///
/// Seam: first caller is the tests of this crate and S13-INT-3's development stack; production keeps the accounts in
/// the `accounts` database.
#[derive(Debug, Clone, Default)]
pub struct MemStore {
    rows: BTreeMap<AccountId, AccountState>,
}

/// Seam: first caller is the tests of this crate and S13-INT-3's development stack.
impl MemStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> MemStore {
        MemStore::default()
    }

    /// How many accounts the store holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether the store is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Every account and its state, in account-id order.
    pub fn iter(&self) -> impl Iterator<Item = (&AccountId, &AccountState)> {
        self.rows.iter()
    }
}

impl AccountStore for MemStore {
    fn get(&self, account: &AccountId) -> Result<Option<AccountState>, StoreError> {
        Ok(self.rows.get(account).cloned())
    }

    fn put_cas(
        &mut self,
        account: &AccountId,
        expect_rev: u64,
        mut new: AccountState,
    ) -> Result<(), StoreError> {
        new.check().map_err(|_| StoreError::Corrupt)?;
        let next_rev = match self.rows.get(account) {
            None if expect_rev == 0 => 1,
            Some(have) if expect_rev != 0 && have.rev == expect_rev => {
                expect_rev.checked_add(1).ok_or(StoreError::Corrupt)?
            }
            _ => return Err(StoreError::Conflict),
        };
        new.rev = next_rev;
        self.rows.insert(*account, new);
        Ok(())
    }

    fn accounts_due(&self, day: Day, page: PageToken, limit: usize) -> Result<DuePage, StoreError> {
        if limit == 0 || limit > MAX_PAGE {
            return Err(StoreError::BadLimit);
        }
        let start = match page.position() {
            Some(after) => Bound::Excluded(*after),
            None => Bound::Unbounded,
        };
        let mut listed: Vec<AccountId> = Vec::new();
        let mut more = false;
        for (id, state) in self.rows.range((start, Bound::Unbounded)) {
            if !state.due_at(day) {
                continue;
            }
            if listed.len() == limit {
                more = true;
                break;
            }
            listed.push(*id);
        }
        let next = match (more, listed.last()) {
            (true, Some(last)) => Some(PageToken::after(*last)),
            _ => None,
        };
        Ok((listed, next))
    }
}

/// What a store did that its contract forbids ([`conformance`]).
///
/// Seam: the error of [`conformance`]; first caller is S13-INT-3's SQL store tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the store breaks its contract: {rule}")]
pub struct Violation {
    /// The rule of the contract, as a sentence.
    pub rule: &'static str,
}

fn broke(rule: &'static str) -> Violation {
    Violation { rule }
}

/// Whether two states are equal but for the revision the store assigned.
fn same_but_rev(a: &AccountState, b: &AccountState) -> bool {
    AccountState {
        rev: 0,
        ..a.clone()
    } == AccountState {
        rev: 0,
        ..b.clone()
    }
}

fn conformance_state(
    tier: &TierId,
    version: u64,
    handed_over: u64,
    end: Option<u32>,
    issued: u32,
) -> AccountState {
    let mut state = AccountState::new();
    state.version = version;
    state.handed_over = handed_over;
    state.period_until = end.map(Day::new);
    if version > 0 {
        state.tier = Some(tier.clone());
        state.last_issued = Some(Day::new(issued));
    }
    state
}

/// The suite a store must pass (N22): compare-and-set, the shape check, the due rule and the paging while rows change.
/// `fresh` makes a new empty store each time it is called; a failure is the rule that was broken.
///
/// A failed READ cannot be provoked from here (a store cannot be told to fail): the integration's test wraps its
/// store in a failing double and checks that [`daily_pass`](crate::daily_pass) returns the error (N9 does this for
/// [`MemStore`]).
///
/// Seam: first caller is S13-INT-3's tests of the SQL `AccountStore`; [`MemStore`] passes it in this crate's tests.
///
/// # Errors
///
/// [`Violation`] naming the first rule the store broke.
pub fn conformance<S: AccountStore>(fresh: &mut dyn FnMut() -> S) -> Result<(), Violation> {
    let Ok(conf_tier) = TierId::new("CONF") else {
        return Err(broke("the suite's own tier id is valid"));
    };
    let state_of = |version: u64, handed_over: u64, end: Option<u32>, issued: u32| {
        conformance_state(&conf_tier, version, handed_over, end, issued)
    };
    let a = AccountId::from_bytes([1; 16]);
    let first = state_of(1, 0, Some(10), 5);

    // an absent account reads as none
    let mut store = fresh();
    if store.get(&a) != Ok(None) {
        return Err(broke("an absent account reads as Ok(None)"));
    }
    // inserting needs expect 0
    if store.put_cas(&a, 1, first.clone()) != Err(StoreError::Conflict) {
        return Err(broke(
            "put_cas with a revision of an absent account is a Conflict",
        ));
    }
    if store.put_cas(&a, 0, first.clone()) != Ok(()) {
        return Err(broke("put_cas(0) inserts an absent account"));
    }
    match store.get(&a) {
        Ok(Some(have)) if have.rev == 1 && same_but_rev(&have, &first) => {}
        _ => return Err(broke("an insert reads back as written with rev 1")),
    }
    if store.put_cas(&a, 0, first.clone()) != Err(StoreError::Conflict) {
        return Err(broke("put_cas(0) of an existing account is a Conflict"));
    }
    // replacing needs the current revision, and a conflict changes nothing
    let second = state_of(2, 2, Some(40), 6);
    if store.put_cas(&a, 1, second.clone()) != Ok(()) {
        return Err(broke("put_cas(rev) replaces the row of that revision"));
    }
    if store.put_cas(&a, 1, first.clone()) != Err(StoreError::Conflict) {
        return Err(broke("put_cas with a stale revision is a Conflict"));
    }
    match store.get(&a) {
        Ok(Some(have)) if have.rev == 2 && same_but_rev(&have, &second) => {}
        _ => {
            return Err(broke(
                "a Conflict leaves the row as it was, at rev + 1 of the last write",
            ))
        }
    }
    // a state that breaks the shape is refused
    let b = AccountId::from_bytes([2; 16]);
    let mut shapeless = state_of(3, 0, None, 1);
    shapeless.tier = None;
    if store.put_cas(&b, 0, shapeless) != Err(StoreError::Corrupt) {
        return Err(broke("a state with a version and no tier is Corrupt"));
    }
    if store.get(&b) != Ok(None) {
        return Err(broke("a refused write stores nothing"));
    }

    // the due rule: owed, lapse due, already lapsed, paid, shell
    let day = Day::new(100);
    let rows: [(u8, AccountState); 5] = [
        (10, state_of(3, 2, Some(500), 90)), // owed
        (11, state_of(2, 2, Some(50), 40)),  // ended before the day, last said Active
        (12, state_of(2, 2, Some(50), 60)),  // ended, last already said Lapsed
        (13, state_of(2, 2, Some(500), 40)), // paid, handed over
        (14, AccountState::new()),           // a shell: no entitlement yet
    ];
    let mut store = fresh();
    for (n, state) in &rows {
        if store.put_cas(&AccountId::from_bytes([*n; 16]), 0, state.clone()) != Ok(()) {
            return Err(broke("put_cas(0) inserts an absent account"));
        }
    }
    let want = vec![
        AccountId::from_bytes([10; 16]),
        AccountId::from_bytes([11; 16]),
    ];
    match store.accounts_due(day, PageToken::START, 100) {
        Ok((listed, None)) if listed == want => {}
        _ => {
            return Err(broke(
                "accounts_due lists exactly the accounts AccountState::due_at says, in id order",
            ))
        }
    }
    for bad in [0, MAX_PAGE + 1] {
        if store.accounts_due(day, PageToken::START, bad) != Err(StoreError::BadLimit) {
            return Err(broke("a limit of 0 or over MAX_PAGE is BadLimit"));
        }
    }

    // paging stays stable while rows change between the pages
    let mut store = fresh();
    for n in 20u8..27 {
        let owed = state_of(1, 0, Some(500), 90);
        if store.put_cas(&AccountId::from_bytes([n; 16]), 0, owed) != Ok(()) {
            return Err(broke("put_cas(0) inserts an absent account"));
        }
    }
    let mut seen: Vec<AccountId> = Vec::new();
    let (page, next) = store
        .accounts_due(day, PageToken::START, 3)
        .map_err(|_| broke("accounts_due answers"))?;
    seen.extend(page);
    // two visited rows stop being due (the rows before the cursor shrink by two, so an OFFSET would skip two rows); a
    // row behind the cursor and one ahead of it appear
    for n in [20u8, 21] {
        let visited = AccountId::from_bytes([n; 16]);
        let Ok(Some(have)) = store.get(&visited) else {
            return Err(broke("a stored row reads back"));
        };
        let mut handed = have.clone();
        handed.handed_over = handed.version;
        if store.put_cas(&visited, have.rev, handed) != Ok(()) {
            return Err(broke("put_cas(rev) replaces the row of that revision"));
        }
    }
    for n in [5u8, 40] {
        let owed = state_of(1, 0, Some(500), 90);
        if store.put_cas(&AccountId::from_bytes([n; 16]), 0, owed) != Ok(()) {
            return Err(broke("put_cas(0) inserts an absent account"));
        }
    }
    let mut token = next;
    let mut pages = 1;
    while let Some(after) = token {
        pages += 1;
        if pages > 10 {
            return Err(broke("paging ends"));
        }
        let (page, next) = store
            .accounts_due(day, after, 3)
            .map_err(|_| broke("accounts_due answers"))?;
        if page.len() > 3 {
            return Err(broke("a page holds at most the limit"));
        }
        seen.extend(page);
        token = next;
    }
    let mut once = seen.clone();
    once.sort();
    once.dedup();
    if once.len() != seen.len() {
        return Err(broke("no account is listed twice across the pages"));
    }
    let unvisited_later: Vec<AccountId> = (23u8..27)
        .chain(std::iter::once(40))
        .map(|n| AccountId::from_bytes([n; 16]))
        .collect();
    if !unvisited_later.iter().all(|id| seen.contains(id)) {
        return Err(broke(
            "a row that stays due and lies ahead of the cursor is listed",
        ));
    }
    if seen.contains(&AccountId::from_bytes([5; 16])) {
        return Err(broke("a row behind the cursor is not listed again"));
    }
    Ok(())
}
