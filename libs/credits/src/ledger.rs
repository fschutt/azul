//! The ledger of one account: events in, journal rows out.
//!
//! Invariants, each with a test in `ledger_test.rs`:
//! - ONCE: an event applies once per [`Source`]; the same source again is [`Outcome::Repeat`].
//!   A refused event leaves the source free, so the same request may succeed after a top-up.
//!   The sources of the events that move money in or out (deposit, refund, storage day) are
//!   kept for good in the ledger's state, so their replay is a repeat however late it comes.
//!   The source of an open hold is kept while the hold is open. The sources of the other
//!   events are kept in a ring of the latest [`MAX_SEEN`]; a settle or release replayed after
//!   it names a closed hold and is refused.
//! - COVERED: the balance always covers the open holds (`balance >= held`).
//! - BOUNDED: a hold is at most the available balance and what is left of the account's and
//!   the project's monthly limit; a settled cost is at most its hold.
//! - OWNER: only [`Actor::Owner`] raises a limit or switches it off.
//! - STORAGE: a day of storage is charged in full against the limits; what the balance lacks
//!   becomes `owed`, and the next deposit pays it first.
//! - REVERSED: money its provider took back (a chargeback, a returned debit) leaves the balance,
//!   never the open holds; what the free balance lacks becomes `owed`.
//! - COLLECTED: what is owed is paid as soon as the free balance has it, by a row of its own.
//! - SUM: balance, held and owed are the sums of the rows ([`crate::audit`]).
//! - CLOCK: what a month spent is kept by month, so a clock that jumps and comes back neither
//!   forgets it nor counts it twice; the days of unpaid storage are counted one at a time.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use azlin_contract::Currency;

use crate::{
    amount::Micros,
    day::{Day, Month},
    refusal::{Bound, Refusal},
    rule::StorageRule,
};

/// The monthly limit of a new account and of a new project: 5.00, switched on.
pub const DEFAULT_LIMIT: Micros = Micros(5_000_000);
/// The largest monthly limit: one million units.
pub const MAX_LIMIT: Micros = Micros(1_000_000_000_000);
/// The hold factor, in thousandths, for a job the cost model has runs of.
pub const HOLD_FACTOR_KNOWN: u32 = 1500;
/// The hold factor for a job the cost model has no runs of.
pub const HOLD_FACTOR_UNKNOWN: u32 = 2000;
/// The sources of limit changes, holds, settles and releases the ledger remembers in its ring.
/// Deposits, refunds and storage days are kept for good, outside of the ring.
pub const MAX_SEEN: usize = 4096;
/// The most projects of one account.
pub const MAX_PROJECTS: usize = 1000;
/// The most members with a limit of their own in one account.
pub const MAX_MEMBERS: usize = 1000;
/// The most open holds of one account.
pub const MAX_HOLDS: usize = 1000;
/// The longest project or namespace name.
pub const MAX_NAME: usize = 128;
/// The months a limit's spending is kept for.
const MONTHS_KEPT: usize = 6;

/// The id that makes an event apply once (a checkout id, a job's receipt id, a request id).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Source(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HoldId(pub u64);

/// A monthly spend limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub monthly: Micros,
    pub on: bool,
}

impl Default for Limit {
    fn default() -> Limit {
        Limit { monthly: DEFAULT_LIMIT, on: true }
    }
}

/// Which limit an event names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Account,
    Project(String),
    /// One member of the network, by its device id.
    Member(String),
}

/// Who asks for a limit change. The server maps a request signed by a device of role `owner`
/// in the signed device list, after user presence, to `Owner`; every app grant is `Grant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    Owner,
    Grant,
}

/// An open hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    pub id: HoldId,
    /// The source of the hold event: a replay of it is a repeat while the hold is open.
    pub source: Source,
    pub job: String,
    pub project: String,
    /// The member whose limit it counts against; none for an owner device.
    pub member: Option<String>,
    pub cap: Micros,
    pub day: Day,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A redeemed credit token: `amount` in the account's currency.
    Deposit { source: Source, amount: Micros },
    /// Reserve before a cloud job starts: `estimate` times `factor` thousandths, at least `min`.
    Hold {
        source: Source,
        job: String,
        project: String,
        member: Option<String>,
        estimate: Micros,
        factor: u32,
        min: Micros,
    },
    /// The node's signed receipt: charge `cost` (at most the cap), release the rest.
    Settle { source: Source, hold: HoldId, cost: Micros },
    /// A hold whose lease ended without a receipt: released in full.
    Release { source: Source, hold: HoldId },
    /// What a project stored on the day `of`.
    StorageDay { source: Source, of: Day, project: String, cost: Micros },
    /// Set the limit of the account or of a project.
    SetLimit { source: Source, scope: Scope, limit: Limit, by: Actor },
    /// Pay back available credit (on request, to the original method).
    Refund { source: Source, amount: Micros },
    /// A refund its provider refused: the amount is in the balance again.
    Returned { source: Source, amount: Micros },
    /// Money its provider took back: a chargeback, a returned debit, a refund made there.
    Reversal { source: Source, amount: Micros },
    /// Set the automatic top-up.
    SetAuto { source: Source, auto: AutoRule, by: Actor },
    /// An automatic charge starts: it counts in the month before the provider is asked.
    AutoStart { source: Source },
    /// The automatic charge `charge` ended. One that failed switches the automatic top-up off.
    AutoEnd { source: Source, charge: Source, end: ChargeEnd },
}

/// How an automatic charge ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeEnd {
    Paid,
    Failed,
    /// The provider was never asked: the owner switched the automatic top-up off before.
    Dropped,
}

/// The automatic top-up: off by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AutoRule {
    pub on: bool,
    /// Tops up once less than this is available.
    pub below: Micros,
    pub amount: Micros,
    /// The most it charges in a calendar month (UTC).
    pub month_max: Micros,
}

/// An automatic charge that has not ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoCharge {
    pub source: Source,
    pub amount: Micros,
    pub month: Month,
}

/// Why the automatic top-up switched itself off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoStop {
    /// Its last charge failed.
    Failed,
    /// Money went back, by a refund or a chargeback: whoever takes money back is not charged for
    /// the gap it leaves.
    MoneyBack,
}

/// The automatic top-up and what it did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Auto {
    pub rule: AutoRule,
    pub pending: Option<AutoCharge>,
    /// What switched it off, when that was not its owner; setting it again clears this.
    pub stopped: Option<AutoStop>,
    pub(crate) charged: ByMonth,
}

impl Event {
    /// Whether the event moves money in or out of the balance: its source is kept for good.
    #[must_use]
    pub fn kept_for_good(&self) -> bool {
        matches!(
            self,
            Event::Deposit { .. }
                | Event::Refund { .. }
                | Event::Returned { .. }
                | Event::Reversal { .. }
                | Event::StorageDay { .. }
                | Event::AutoStart { .. }
                | Event::AutoEnd { .. }
        )
    }

    #[must_use]
    pub fn source(&self) -> &Source {
        match self {
            Event::Deposit { source, .. }
            | Event::Hold { source, .. }
            | Event::Settle { source, .. }
            | Event::Release { source, .. }
            | Event::StorageDay { source, .. }
            | Event::SetLimit { source, .. }
            | Event::Refund { source, .. }
            | Event::Returned { source, .. }
            | Event::Reversal { source, .. }
            | Event::SetAuto { source, .. }
            | Event::AutoStart { source }
            | Event::AutoEnd { source, .. } => source,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKind {
    /// `amount` came in; `owed_paid` of it paid earlier storage.
    Deposit { owed_paid: Micros },
    /// `amount` is the cap.
    Hold { hold: HoldId, job: String, project: String },
    /// `amount` is the cost; `released` went back.
    Settle { hold: HoldId, job: String, project: String, released: Micros },
    /// `amount` went back.
    Release { hold: HoldId, job: String },
    /// `amount` is the cost of the day `of`; `owed` of it the balance lacked.
    StorageDay { of: Day, project: String, owed: Micros },
    /// `amount` is the new monthly limit.
    Limit { scope: Scope, on: bool },
    /// `amount` went out.
    Refund,
    /// `amount` came back.
    Returned,
    /// `amount` was taken back; `owed` of it the free balance lacked.
    Reversal { owed: Micros },
    /// `amount` is one automatic top-up.
    AutoSet { on: bool },
    /// `amount` is asked of the provider; the balance moves with the deposit.
    AutoStart,
    AutoEnd { end: ChargeEnd },
    /// `amount` of what was owed is paid from the balance.
    Collected,
}

/// One journal row. The journal is append-only; the balance is the sum of its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub seq: u64,
    pub day: Day,
    pub source: Source,
    pub kind: RowKind,
    pub amount: Micros,
    pub balance: Micros,
    pub held: Micros,
    pub owed: Micros,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Applied(Vec<Row>),
    /// The source applied before: the state is unchanged.
    Repeat,
    Refused(Refusal),
}

/// What metered storage may do now. Reads go on until it is archived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageMode {
    Writable,
    ReadOnly,
    Archived,
}

/// What the storage of the days that are not charged yet comes to, today with the bytes counted so
/// far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StorageDue {
    /// All projects of the account.
    pub account: Micros,
    pub project: Micros,
}

/// Amounts by calendar month: a clock that jumps to another month and back finds the month's
/// amount as it left it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ByMonth(pub(crate) BTreeMap<Month, Micros>);

impl ByMonth {
    fn get(&self, month: Month) -> Micros {
        self.0.get(&month).copied().unwrap_or(Micros::ZERO)
    }

    fn add(&mut self, month: Month, amount: Micros) {
        if amount == Micros::ZERO {
            return;
        }
        let sum = self.get(month).checked_add(amount).unwrap_or(Micros(u64::MAX));
        self.0.insert(month, sum);
        while self.0.len() > MONTHS_KEPT {
            let Some(oldest) = self.0.keys().find(|m| **m != month).copied() else { return };
            self.0.remove(&oldest);
        }
    }

    fn take(&mut self, month: Month, amount: Micros) {
        if let Some(sum) = self.0.get_mut(&month) {
            *sum = sum.saturating_sub(amount);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Spend {
    pub(crate) limit: Limit,
    pub(crate) spent: ByMonth,
}

impl Spend {
    fn add(&mut self, month: Month, amount: Micros) {
        self.spent.add(month, amount);
    }

    /// What is left of the limit this month after `held`; `u64::MAX` when the limit is off.
    fn left(&self, month: Month, held: Micros) -> Micros {
        if !self.limit.on {
            return Micros(u64::MAX);
        }
        self.limit.monthly.saturating_sub(self.spent.get(month)).saturating_sub(held)
    }

    fn used(&self, month: Month, held: Micros) -> Micros {
        self.spent.get(month).checked_add(held).unwrap_or(Micros(u64::MAX))
    }
}

/// What a person sees of one limit this month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitView {
    pub limit: Limit,
    /// Spent this month plus the open holds.
    pub used: Micros,
}

/// The account at a glance: `azci credits` prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub currency: Currency,
    pub month: Month,
    pub balance: Micros,
    pub held: Micros,
    pub owed: Micros,
    pub available: Micros,
    pub account: LimitView,
    pub projects: Vec<(String, LimitView)>,
    pub members: Vec<(String, LimitView)>,
    pub storage_writable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ledger {
    pub(crate) currency: Currency,
    /// Whether credit ever came in: from then on the currency is fixed.
    pub(crate) paid: bool,
    pub(crate) balance: Micros,
    pub(crate) held: Micros,
    pub(crate) owed: Micros,
    pub(crate) account: Spend,
    pub(crate) projects: BTreeMap<String, Spend>,
    pub(crate) members: BTreeMap<String, Spend>,
    pub(crate) holds: BTreeMap<HoldId, Hold>,
    pub(crate) next_hold: u64,
    pub(crate) next_seq: u64,
    /// The ring of the latest sources of limit changes, holds, settles and releases.
    pub(crate) seen: VecDeque<Source>,
    /// The source of every applied deposit, refund and storage day, for good.
    pub(crate) kept: BTreeSet<Source>,
    /// The source of each open hold.
    pub(crate) open: BTreeMap<Source, HoldId>,
    pub(crate) auto: Auto,
    /// Whether metered storage was ever charged.
    pub(crate) stores: bool,
    /// The days storage was kept without credit, and the last day that was counted.
    pub(crate) unpaid_days: u32,
    pub(crate) unpaid_day: Option<Day>,
}

impl Ledger {
    /// A new account in `currency` with the default limit. The first deposit fixes the currency
    /// for the account's life (P-01).
    #[must_use]
    pub fn new(currency: Currency) -> Ledger {
        Ledger {
            currency,
            paid: false,
            balance: Micros::ZERO,
            held: Micros::ZERO,
            owed: Micros::ZERO,
            account: Spend::default(),
            projects: BTreeMap::new(),
            members: BTreeMap::new(),
            holds: BTreeMap::new(),
            next_hold: 1,
            next_seq: 1,
            seen: VecDeque::new(),
            kept: BTreeSet::new(),
            open: BTreeMap::new(),
            auto: Auto::default(),
            stores: false,
            unpaid_days: 0,
            unpaid_day: None,
        }
    }

    /// The currency of a deposit that is about to apply: the first one fixes the account's.
    ///
    /// # Errors
    /// [`Refusal::Currency`]: the account is in another one.
    pub fn take_currency(&mut self, currency: &Currency) -> Result<(), Refusal> {
        if self.paid && *currency != self.currency {
            return Err(Refusal::Currency { account: self.currency.clone(), asked: currency.clone() });
        }
        self.currency = currency.clone();
        Ok(())
    }

    /// Whether credit ever came in.
    #[must_use]
    pub fn paid(&self) -> bool {
        self.paid
    }

    #[must_use]
    pub fn auto(&self) -> &Auto {
        &self.auto
    }

    /// Marks `source` as applied before: a caller that keeps the journal in a database asks it
    /// for the one source of the event at hand.
    pub fn note_applied(&mut self, source: Source) {
        self.kept.insert(source);
    }

    #[must_use]
    pub fn currency(&self) -> &Currency {
        &self.currency
    }

    #[must_use]
    pub fn balance(&self) -> Micros {
        self.balance
    }

    #[must_use]
    pub fn held(&self) -> Micros {
        self.held
    }

    #[must_use]
    pub fn owed(&self) -> Micros {
        self.owed
    }

    /// The balance minus the open holds minus what storage owes.
    #[must_use]
    pub fn available(&self) -> Micros {
        self.balance.saturating_sub(self.held).saturating_sub(self.owed)
    }

    #[must_use]
    pub fn hold(&self, id: HoldId) -> Option<&Hold> {
        self.holds.get(&id)
    }

    pub fn holds(&self) -> impl Iterator<Item = &Hold> {
        self.holds.values()
    }

    /// Whether `source` applied before: a kept source, an open hold's, or one in the ring.
    #[must_use]
    pub fn is_repeat(&self, source: &Source) -> bool {
        self.kept.contains(source) || self.open.contains_key(source) || self.seen.contains(source)
    }

    /// Apply one event on `today`.
    pub fn apply(&mut self, event: Event, today: Day) -> Outcome {
        if self.is_repeat(event.source()) {
            return Outcome::Repeat;
        }
        let source = event.source().clone();
        let for_good = event.kept_for_good();
        let result = match event {
            Event::Deposit { amount, .. } => self.deposit(amount),
            Event::Hold { job, project, member, estimate, factor, min, .. } => {
                self.take_hold(&source, job, project, member, estimate, factor, min, today)
            }
            Event::Settle { hold, cost, .. } => self.settle(hold, Some(cost), today),
            Event::Release { hold, .. } => self.settle(hold, None, today),
            Event::StorageDay { of, project, cost, .. } => self.storage_day(of, project, cost, today),
            Event::SetLimit { scope, limit, by, .. } => self.set_limit(scope, limit, by),
            Event::Refund { amount, .. } => self.refund(amount),
            Event::Returned { amount, .. } => self.returned(amount),
            Event::Reversal { amount, .. } => self.reversal(amount),
            Event::SetAuto { auto, by, .. } => self.set_auto(auto, by),
            Event::AutoStart { .. } => self.auto_start(&source, today),
            Event::AutoEnd { charge, end, .. } => self.auto_end(&charge, end),
        };
        match result {
            Err(refusal) => Outcome::Refused(refusal),
            Ok((kind, amount)) => {
                if for_good {
                    self.kept.insert(source.clone());
                } else {
                    self.seen.push_back(source.clone());
                    while self.seen.len() > MAX_SEEN {
                        self.seen.pop_front();
                    }
                }
                let mut rows = vec![self.row(source.clone(), kind, amount, today)];
                let due = self.owed.min(self.balance.saturating_sub(self.held));
                if due > Micros::ZERO {
                    self.balance = self.balance.saturating_sub(due);
                    self.owed = self.owed.saturating_sub(due);
                    rows.push(self.row(Source(format!("{}+owed", source.0)), RowKind::Collected, due, today));
                }
                if !self.unpaid() {
                    self.unpaid_days = 0;
                    self.unpaid_day = None;
                }
                Outcome::Applied(rows)
            }
        }
    }

    fn row(&mut self, source: Source, kind: RowKind, amount: Micros, day: Day) -> Row {
        let row = Row { seq: self.next_seq, day, source, kind, amount, balance: self.balance, held: self.held, owed: self.owed };
        self.next_seq += 1;
        row
    }

    fn deposit(&mut self, amount: Micros) -> Result<(RowKind, Micros), Refusal> {
        let owed_paid = amount.min(self.owed);
        let rest = amount.saturating_sub(owed_paid);
        self.balance = self.balance.checked_add(rest).ok_or(Refusal::Overflow)?;
        self.owed = self.owed.saturating_sub(owed_paid);
        self.paid = true;
        Ok((RowKind::Deposit { owed_paid }, amount))
    }

    /// The project's spend as it stands, or a new one with the default limit; checks the name
    /// and the room for one more project, and changes nothing.
    fn project(&self, name: &str) -> Result<Spend, Refusal> {
        spend_of(&self.projects, name, "projects", MAX_PROJECTS)
    }

    fn member(&self, id: &str) -> Result<Spend, Refusal> {
        spend_of(&self.members, id, "members", MAX_MEMBERS)
    }

    fn held_where(&self, of: impl Fn(&Hold) -> bool) -> Micros {
        Micros(self.holds.values().filter(|h| of(h)).map(|h| h.cap.0).fold(0, u64::saturating_add))
    }

    fn held_by(&self, project: &str) -> Micros {
        self.held_where(|h| h.project == project)
    }

    fn held_by_member(&self, member: &str) -> Micros {
        self.held_where(|h| h.member.as_deref() == Some(member))
    }

    #[allow(clippy::too_many_arguments)]
    fn take_hold(
        &mut self,
        source: &Source,
        job: String,
        project: String,
        member: Option<String>,
        estimate: Micros,
        factor: u32,
        min: Micros,
        today: Day,
    ) -> Result<(RowKind, Micros), Refusal> {
        if self.holds.len() >= MAX_HOLDS {
            return Err(Refusal::Full { what: "open holds", max: MAX_HOLDS });
        }
        check_name(&job)?;
        let month = today.month();
        let spend = self.project(&project)?;
        let own = member.as_deref().map(|m| self.member(m)).transpose()?;
        let factor = u128::from(factor.clamp(1000, 10_000));
        let want = u64::try_from((u128::from(estimate.0) * factor).div_ceil(1000)).unwrap_or(u64::MAX);
        let needed = Micros(min.0.max(1));
        let want = Micros(want.max(needed.0));
        let mut bounds = vec![(Bound::ProjectLimit, &spend, self.held_by(&project))];
        if let (Some(id), Some(own)) = (&member, &own) {
            bounds.push((Bound::MemberLimit, own, self.held_by_member(id)));
        }
        bounds.push((Bound::AccountLimit, &self.account, self.held));
        let available = self.available();
        let mut cap = want.min(available);
        for (_, s, held) in &bounds {
            cap = cap.min(s.left(month, *held));
        }
        if cap < needed {
            let (bound, left, used, limit) = bounds
                .iter()
                .map(|(b, s, held)| (*b, s.left(month, *held), s.used(month, *held), s.limit.monthly))
                .find(|(_, left, ..)| *left < needed)
                .unwrap_or((Bound::Balance, available, Micros::ZERO, Micros::ZERO));
            return Err(Refusal::Spend { bound, needed, left, used, limit, month, project, member });
        }
        let held = self.held.checked_add(cap).ok_or(Refusal::Overflow)?;
        let id = HoldId(self.next_hold);
        self.next_hold += 1;
        self.held = held;
        self.projects.entry(project.clone()).or_insert(spend);
        if let (Some(id), Some(own)) = (&member, own) {
            self.members.entry(id.clone()).or_insert(own);
        }
        self.open.insert(source.clone(), id);
        let hold = Hold { id, source: source.clone(), job: job.clone(), project: project.clone(), member, cap, day: today };
        self.holds.insert(id, hold);
        Ok((RowKind::Hold { hold: id, job, project }, cap))
    }

    /// Settle with a cost, or release in full with `None`.
    fn settle(&mut self, id: HoldId, cost: Option<Micros>, today: Day) -> Result<(RowKind, Micros), Refusal> {
        let hold = self.holds.remove(&id).ok_or(Refusal::UnknownHold { hold: id.0 })?;
        self.open.remove(&hold.source);
        self.held = self.held.saturating_sub(hold.cap);
        let Some(cost) = cost else {
            return Ok((RowKind::Release { hold: id, job: hold.job }, hold.cap));
        };
        let cost = cost.min(hold.cap);
        // COVERED: the balance held the cap, so it holds the cost.
        self.balance = self.balance.saturating_sub(cost);
        let month = today.month();
        self.account.add(month, cost);
        if let Some(p) = self.projects.get_mut(&hold.project) {
            p.add(month, cost);
        }
        if let Some(m) = hold.member.as_ref().and_then(|m| self.members.get_mut(m)) {
            m.add(month, cost);
        }
        let released = hold.cap.saturating_sub(cost);
        Ok((RowKind::Settle { hold: id, job: hold.job, project: hold.project, released }, cost))
    }

    fn storage_day(
        &mut self,
        of: Day,
        project: String,
        cost: Micros,
        today: Day,
    ) -> Result<(RowKind, Micros), Refusal> {
        // the bytes were stored: a day is charged to the account also when its list of projects is
        // full (`storage` lets such a project write nothing)
        let known = match self.project(&project) {
            Ok(spend) => Some(spend),
            Err(Refusal::Full { .. }) => None,
            Err(r) => return Err(r),
        };
        let month = today.month();
        let free = self.balance.saturating_sub(self.held);
        let charged = cost.min(free);
        let owed = cost.saturating_sub(charged);
        let total_owed = self.owed.checked_add(owed).ok_or(Refusal::Overflow)?;
        if let Some(mut spend) = known {
            spend.add(month, cost);
            self.projects.insert(project.clone(), spend);
        }
        self.account.add(month, cost);
        self.balance = self.balance.saturating_sub(charged);
        self.owed = total_owed;
        self.stores = true;
        Ok((RowKind::StorageDay { of, project, owed }, cost))
    }

    fn set_limit(&mut self, scope: Scope, limit: Limit, by: Actor) -> Result<(RowKind, Micros), Refusal> {
        if limit.monthly > MAX_LIMIT {
            return Err(Refusal::LimitTooHigh { max: MAX_LIMIT });
        }
        let mut spend = match &scope {
            Scope::Account => self.account.clone(),
            Scope::Project(name) => self.project(name)?,
            Scope::Member(id) => self.member(id)?,
        };
        let lowers = limit.on && (!spend.limit.on || limit.monthly <= spend.limit.monthly);
        if by == Actor::Grant && !lowers {
            return Err(Refusal::OwnerOnly { scope });
        }
        spend.limit = limit;
        match &scope {
            Scope::Account => self.account = spend,
            Scope::Project(name) => {
                self.projects.insert(name.clone(), spend);
            }
            Scope::Member(id) => {
                self.members.insert(id.clone(), spend);
            }
        }
        Ok((RowKind::Limit { scope, on: limit.on }, limit.monthly))
    }

    fn refund(&mut self, amount: Micros) -> Result<(RowKind, Micros), Refusal> {
        let available = self.available();
        if amount > available {
            return Err(Refusal::RefundAboveAvailable { available });
        }
        self.balance = self.balance.saturating_sub(amount);
        self.stop_auto(AutoStop::MoneyBack);
        Ok((RowKind::Refund, amount))
    }

    fn returned(&mut self, amount: Micros) -> Result<(RowKind, Micros), Refusal> {
        self.balance = self.balance.checked_add(amount).ok_or(Refusal::Overflow)?;
        Ok((RowKind::Returned, amount))
    }

    fn reversal(&mut self, amount: Micros) -> Result<(RowKind, Micros), Refusal> {
        let taken = amount.min(self.balance.saturating_sub(self.held));
        let owed = amount.saturating_sub(taken);
        self.owed = self.owed.checked_add(owed).ok_or(Refusal::Overflow)?;
        self.balance = self.balance.saturating_sub(taken);
        self.stop_auto(AutoStop::MoneyBack);
        Ok((RowKind::Reversal { owed }, amount))
    }

    /// Switches the automatic top-up off and keeps why; one that was off stays as it was.
    fn stop_auto(&mut self, why: AutoStop) {
        if self.auto.rule.on {
            self.auto.rule.on = false;
            self.auto.stopped = Some(why);
        }
    }

    fn set_auto(&mut self, auto: AutoRule, by: Actor) -> Result<(RowKind, Micros), Refusal> {
        if auto.on && by != Actor::Owner {
            return Err(Refusal::AutoOwnerOnly);
        }
        if auto.on && (auto.amount == Micros::ZERO || auto.below == Micros::ZERO || auto.month_max < auto.amount) {
            return Err(Refusal::AutoAmounts);
        }
        // switched off, it keeps the amounts it had: they show what was set
        self.auto.rule = if auto.on { auto } else { AutoRule { on: false, ..self.auto.rule } };
        self.auto.stopped = None;
        Ok((RowKind::AutoSet { on: auto.on }, self.auto.rule.amount))
    }

    /// The amount of the automatic top-up that is due now, if one is.
    #[must_use]
    pub fn auto_due(&self, today: Day) -> Option<Micros> {
        let r = self.auto.rule;
        let charged = self.auto.charged.get(today.month()).checked_add(r.amount)?;
        let due = r.on && self.auto.pending.is_none() && self.available() < r.below && charged <= r.month_max;
        due.then_some(r.amount)
    }

    /// What the automatic top-up charged in the month of `today`, a charge under way included.
    #[must_use]
    pub fn auto_charged(&self, today: Day) -> Micros {
        self.auto.charged.get(today.month())
    }

    fn auto_start(&mut self, source: &Source, today: Day) -> Result<(RowKind, Micros), Refusal> {
        let amount = self.auto_due(today).ok_or(Refusal::AutoNotDue)?;
        let month = today.month();
        self.auto.charged.add(month, amount);
        self.auto.pending = Some(AutoCharge { source: source.clone(), amount, month });
        Ok((RowKind::AutoStart, amount))
    }

    fn auto_end(&mut self, charge: &Source, end: ChargeEnd) -> Result<(RowKind, Micros), Refusal> {
        let ended = self.auto.pending.take_if(|p| p.source == *charge).ok_or(Refusal::AutoNotDue)?;
        if end != ChargeEnd::Paid {
            self.auto.charged.take(ended.month, ended.amount);
        }
        if end == ChargeEnd::Failed {
            self.stop_auto(AutoStop::Failed);
        }
        Ok((RowKind::AutoEnd { end }, ended.amount))
    }

    /// The first day the automatic top-up may be due: `today`, or the first of the next month once
    /// this one's maximum leaves no room for a charge.
    #[must_use]
    pub fn auto_from(&self, today: Day) -> Day {
        let r = self.auto.rule;
        let month = today.month();
        let room = self.auto.charged.get(month).checked_add(r.amount).is_some_and(|c| c <= r.month_max);
        if room || self.auto.pending.is_some() {
            today
        } else {
            today.plus(month.days().saturating_sub(today.date().2) + 1)
        }
    }

    /// Whether the account has nothing available or owes for storage it used.
    #[must_use]
    pub fn unpaid(&self) -> bool {
        self.available() == Micros::ZERO || self.owed > Micros::ZERO
    }

    /// Whether metered storage was ever charged.
    #[must_use]
    pub fn stores(&self) -> bool {
        self.stores
    }

    /// The last day that was counted as one of storage without credit.
    #[must_use]
    pub fn unpaid_day(&self) -> Option<Day> {
        self.unpaid_day
    }

    /// The days storage was kept without credit so far.
    #[must_use]
    pub fn unpaid_days(&self) -> u32 {
        self.unpaid_days
    }

    /// Counts `today` as one day of storage without credit; whether it changed anything. A day
    /// counts once and only after the last one counted, so a clock that jumps ahead adds one
    /// day, never the days between. A last one more than a day ahead is of a clock that was
    /// wrong, and holds nothing up.
    pub fn count_unpaid_day(&mut self, today: Day) -> bool {
        let counted = |d: Day| today <= d && d <= today.plus(1);
        if !self.stores || !self.unpaid() || self.unpaid_day.is_some_and(counted) {
            return false;
        }
        self.unpaid_days = self.unpaid_days.saturating_add(1);
        self.unpaid_day = Some(today);
        true
    }

    /// What metered storage of `project` may do on `today`. Writes need credit and room in both
    /// limits for `due`, what the days that are not charged yet will cost; a used-up limit alone
    /// never archives anything, since the storage is paid for. A project the account has no room
    /// for writes nothing.
    #[must_use]
    pub fn storage(&self, project: &str, today: Day, rule: &StorageRule, due: StorageDue) -> StorageMode {
        if self.unpaid() {
            return if self.unpaid_days >= rule.archive_after() { StorageMode::Archived } else { StorageMode::ReadOnly };
        }
        let month = today.month();
        let own = self.project(project).map_or(Micros::ZERO, |p| p.left(month, self.held_by(project)));
        let fits = |left: Micros, due: Micros| left > due || (left == due && due > Micros::ZERO);
        let room = fits(self.available(), due.account) && fits(self.account.left(month, self.held), due.account) && fits(own, due.project);
        if room {
            StorageMode::Writable
        } else {
            StorageMode::ReadOnly
        }
    }

    /// The account at a glance on `today`.
    #[must_use]
    pub fn status(&self, today: Day) -> Status {
        let month = today.month();
        let view = |s: &Spend, held: Micros| LimitView { limit: s.limit, used: s.used(month, held) };
        Status {
            currency: self.currency.clone(),
            month,
            balance: self.balance,
            held: self.held,
            owed: self.owed,
            available: self.available(),
            account: view(&self.account, self.held),
            projects: self.projects.iter().map(|(n, s)| (n.clone(), view(s, self.held_by(n)))).collect(),
            members: self.members.iter().map(|(n, s)| (n.clone(), view(s, self.held_by_member(n)))).collect(),
            storage_writable: !self.unpaid() && self.account.left(month, self.held) > Micros::ZERO,
        }
    }
}

/// The spend of `name` as it stands, or a new one with the default limit; checks the name and the
/// room for one more.
fn spend_of(of: &BTreeMap<String, Spend>, name: &str, what: &'static str, max: usize) -> Result<Spend, Refusal> {
    check_name(name)?;
    match of.get(name) {
        Some(spend) => Ok(spend.clone()),
        None if of.len() >= max => Err(Refusal::Full { what, max }),
        None => Ok(Spend::default()),
    }
}

fn check_name(name: &str) -> Result<(), Refusal> {
    let ok = !name.is_empty() && name.len() <= MAX_NAME && name.bytes().all(|b| b.is_ascii_graphic());
    if ok {
        Ok(())
    } else {
        Err(Refusal::BadName { name: name.chars().take(MAX_NAME).collect() })
    }
}

#[cfg(test)]
#[path = "ledger_test.rs"]
mod tests;

#[cfg(test)]
#[path = "ledger_prop_test.rs"]
mod prop_tests;
