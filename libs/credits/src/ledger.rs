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

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use azlin_contract::Currency;

use crate::{
    amount::Micros,
    day::{Day, Month},
    refusal::{Bound, Refusal},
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
/// The most open holds of one account.
pub const MAX_HOLDS: usize = 10_000;
/// The longest project or namespace name.
pub const MAX_NAME: usize = 128;
/// Days of a blocked account before the first notice, the second notice, and the deletion of
/// the metered namespaces.
pub const NOTICE_FIRST_DAYS: u32 = 30;
pub const NOTICE_SECOND_DAYS: u32 = 75;
pub const DELETE_DAYS: u32 = 90;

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
    pub cap: Micros,
    pub day: Day,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A redeemed credit token: `amount` in the account's currency.
    Deposit { source: Source, amount: Micros },
    /// Reserve before a cloud job starts: `estimate` times `factor` thousandths, at least `min`.
    Hold { source: Source, job: String, project: String, estimate: Micros, factor: u32, min: Micros },
    /// The node's signed receipt: charge `cost` (at most the cap), release the rest.
    Settle { source: Source, hold: HoldId, cost: Micros },
    /// A hold whose lease ended without a receipt: released in full.
    Release { source: Source, hold: HoldId },
    /// One day of metered storage of a namespace.
    StorageDay { source: Source, namespace: String, project: String, cost: Micros },
    /// Set the limit of the account or of a project.
    SetLimit { source: Source, scope: Scope, limit: Limit, by: Actor },
    /// Pay back available credit (on request, to the original method).
    Refund { source: Source, amount: Micros },
}

impl Event {
    /// Whether the event moves money in or out of the balance: its source is kept for good.
    #[must_use]
    pub fn kept_for_good(&self) -> bool {
        matches!(self, Event::Deposit { .. } | Event::Refund { .. } | Event::StorageDay { .. })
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
            | Event::Refund { source, .. } => source,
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
    Settle { hold: HoldId, released: Micros },
    /// `amount` went back.
    Release { hold: HoldId },
    /// `amount` is the day's cost; `owed` of it the balance lacked.
    StorageDay { namespace: String, project: String, owed: Micros },
    /// `amount` is the new monthly limit.
    Limit { scope: Scope, on: bool },
    /// `amount` went out.
    Refund,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Applied(Vec<Row>),
    /// The source applied before: the state is unchanged.
    Repeat,
    Refused(Refusal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoticeKind {
    First,
    Second,
    Delete,
}

/// A storage notice of a blocked account. Each one goes out with an export link, valid until
/// `delete_on`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub blocked_since: Day,
    pub delete_on: Day,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Spend {
    limit: Limit,
    month: Month,
    spent: Micros,
}

impl Spend {
    fn new(today: Day) -> Spend {
        Spend { limit: Limit::default(), month: today.month(), spent: Micros::ZERO }
    }

    fn spent_in(&self, month: Month) -> Micros {
        if self.month == month {
            self.spent
        } else {
            Micros::ZERO
        }
    }

    fn add(&mut self, month: Month, amount: Micros) {
        if self.month != month {
            self.month = month;
            self.spent = Micros::ZERO;
        }
        self.spent = self.spent.checked_add(amount).unwrap_or(Micros(u64::MAX));
    }

    /// What is left of the limit this month after `held`; `u64::MAX` when the limit is off.
    fn left(&self, month: Month, held: Micros) -> Micros {
        if !self.limit.on {
            return Micros(u64::MAX);
        }
        self.limit.monthly.saturating_sub(self.spent_in(month)).saturating_sub(held)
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
    pub storage_writable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ledger {
    currency: Currency,
    balance: Micros,
    held: Micros,
    owed: Micros,
    account: Spend,
    projects: BTreeMap<String, Spend>,
    holds: BTreeMap<HoldId, Hold>,
    next_hold: u64,
    next_seq: u64,
    /// The ring of the latest sources of limit changes, holds, settles and releases.
    seen: VecDeque<Source>,
    /// The source of every applied deposit, refund and storage day, for good.
    kept: BTreeSet<Source>,
    /// The source of each open hold.
    open: BTreeMap<Source, HoldId>,
    blocked_since: Option<Day>,
}

impl Ledger {
    /// A new account in `currency`, fixed for its life (P-01), with the default limit.
    #[must_use]
    pub fn new(currency: Currency, today: Day) -> Ledger {
        Ledger {
            currency,
            balance: Micros::ZERO,
            held: Micros::ZERO,
            owed: Micros::ZERO,
            account: Spend::new(today),
            projects: BTreeMap::new(),
            holds: BTreeMap::new(),
            next_hold: 1,
            next_seq: 1,
            seen: VecDeque::new(),
            kept: BTreeSet::new(),
            open: BTreeMap::new(),
            blocked_since: Some(today),
        }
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
            Event::Hold { job, project, estimate, factor, min, .. } => {
                self.take_hold(&source, job, project, estimate, factor, min, today)
            }
            Event::Settle { hold, cost, .. } => self.settle(hold, Some(cost), today),
            Event::Release { hold, .. } => self.settle(hold, None, today),
            Event::StorageDay { namespace, project, cost, .. } => {
                self.storage_day(namespace, project, cost, today)
            }
            Event::SetLimit { scope, limit, by, .. } => self.set_limit(scope, limit, by, today),
            Event::Refund { amount, .. } => self.refund(amount),
        };
        match result {
            Err(refusal) => Outcome::Refused(refusal),
            Ok(parts) => {
                if for_good {
                    self.kept.insert(source.clone());
                } else {
                    self.seen.push_back(source.clone());
                    while self.seen.len() > MAX_SEEN {
                        self.seen.pop_front();
                    }
                }
                self.update_blocked(today);
                let rows = parts
                    .into_iter()
                    .map(|(kind, amount)| {
                        let row = Row {
                            seq: self.next_seq,
                            day: today,
                            source: source.clone(),
                            kind,
                            amount,
                            balance: self.balance,
                            held: self.held,
                        };
                        self.next_seq += 1;
                        row
                    })
                    .collect();
                Outcome::Applied(rows)
            }
        }
    }

    fn deposit(&mut self, amount: Micros) -> Result<Vec<(RowKind, Micros)>, Refusal> {
        let owed_paid = amount.min(self.owed);
        let rest = amount.saturating_sub(owed_paid);
        self.balance = self.balance.checked_add(rest).ok_or(Refusal::Overflow)?;
        self.owed = self.owed.saturating_sub(owed_paid);
        Ok(vec![(RowKind::Deposit { owed_paid }, amount)])
    }

    /// The project's spend as it stands, or a new one with the default limit; checks the name
    /// and the room for one more project, and changes nothing.
    fn project(&self, name: &str, today: Day) -> Result<Spend, Refusal> {
        check_name(name)?;
        match self.projects.get(name) {
            Some(spend) => Ok(spend.clone()),
            None if self.projects.len() >= MAX_PROJECTS => {
                Err(Refusal::Full { what: "projects", max: MAX_PROJECTS })
            }
            None => Ok(Spend::new(today)),
        }
    }

    fn held_by(&self, project: &str) -> Micros {
        Micros(self.holds.values().filter(|h| h.project == project).map(|h| h.cap.0).sum())
    }

    #[allow(clippy::too_many_arguments)]
    fn take_hold(
        &mut self,
        source: &Source,
        job: String,
        project: String,
        estimate: Micros,
        factor: u32,
        min: Micros,
        today: Day,
    ) -> Result<Vec<(RowKind, Micros)>, Refusal> {
        if self.holds.len() >= MAX_HOLDS {
            return Err(Refusal::Full { what: "open holds", max: MAX_HOLDS });
        }
        let month = today.month();
        let spend = self.project(&project, today)?;
        let factor = u128::from(factor.clamp(1000, 10_000));
        let want = u64::try_from((u128::from(estimate.0) * factor).div_ceil(1000)).unwrap_or(u64::MAX);
        let needed = Micros(min.0.max(1));
        let want = Micros(want.max(needed.0));
        let project_held = self.held_by(&project);
        let bounds = [
            (Bound::ProjectLimit, spend.left(month, project_held), &spend),
            (Bound::AccountLimit, self.account.left(month, self.held), &self.account),
        ];
        let available = self.available();
        let mut cap = want.min(available);
        for (_, left, _) in &bounds {
            cap = cap.min(*left);
        }
        if cap < needed {
            let (bound, left, used, limit) = bounds
                .iter()
                .filter(|(_, left, _)| *left < needed)
                .map(|(b, left, s)| {
                    let held = if *b == Bound::ProjectLimit { project_held } else { self.held };
                    (*b, *left, s.spent_in(month).checked_add(held).unwrap_or(Micros(u64::MAX)), s.limit.monthly)
                })
                .next()
                .unwrap_or((Bound::Balance, available, Micros::ZERO, Micros::ZERO));
            return Err(Refusal::Spend { bound, needed, left, used, limit, month, project });
        }
        let id = HoldId(self.next_hold);
        self.next_hold += 1;
        self.held = self.held.checked_add(cap).ok_or(Refusal::Overflow)?;
        self.projects.entry(project.clone()).or_insert(spend);
        self.open.insert(source.clone(), id);
        self.holds.insert(id, Hold { id, source: source.clone(), job: job.clone(), project: project.clone(), cap, day: today });
        Ok(vec![(RowKind::Hold { hold: id, job, project }, cap)])
    }

    /// Settle with a cost, or release in full with `None`.
    fn settle(&mut self, id: HoldId, cost: Option<Micros>, today: Day) -> Result<Vec<(RowKind, Micros)>, Refusal> {
        let hold = self.holds.remove(&id).ok_or(Refusal::UnknownHold { hold: id.0 })?;
        self.open.remove(&hold.source);
        self.held = self.held.saturating_sub(hold.cap);
        let Some(cost) = cost else {
            return Ok(vec![(RowKind::Release { hold: id }, hold.cap)]);
        };
        let cost = cost.min(hold.cap);
        // COVERED: the balance held the cap, so it holds the cost.
        self.balance = self.balance.saturating_sub(cost);
        let month = today.month();
        self.account.add(month, cost);
        if let Some(p) = self.projects.get_mut(&hold.project) {
            p.add(month, cost);
        }
        Ok(vec![(RowKind::Settle { hold: id, released: hold.cap.saturating_sub(cost) }, cost)])
    }

    fn storage_day(
        &mut self,
        namespace: String,
        project: String,
        cost: Micros,
        today: Day,
    ) -> Result<Vec<(RowKind, Micros)>, Refusal> {
        check_name(&namespace)?;
        let mut spend = self.project(&project, today)?;
        let month = today.month();
        let free = self.balance.saturating_sub(self.held);
        let charged = cost.min(free);
        let owed = cost.saturating_sub(charged);
        let total_owed = self.owed.checked_add(owed).ok_or(Refusal::Overflow)?;
        spend.add(month, cost);
        self.projects.insert(project.clone(), spend);
        self.account.add(month, cost);
        self.balance = self.balance.saturating_sub(charged);
        self.owed = total_owed;
        Ok(vec![(RowKind::StorageDay { namespace, project, owed }, cost)])
    }

    fn set_limit(&mut self, scope: Scope, limit: Limit, by: Actor, today: Day) -> Result<Vec<(RowKind, Micros)>, Refusal> {
        if limit.monthly > MAX_LIMIT {
            return Err(Refusal::LimitTooHigh { max: MAX_LIMIT });
        }
        let mut project = match &scope {
            Scope::Account => None,
            Scope::Project(name) => Some(self.project(name, today)?),
        };
        let current = project.as_ref().map_or(self.account.limit, |p| p.limit);
        let lowers = limit.on && (!current.on || limit.monthly <= current.monthly);
        if by == Actor::Grant && !lowers {
            return Err(Refusal::OwnerOnly { scope });
        }
        match (&scope, project.as_mut()) {
            (Scope::Project(name), Some(p)) => {
                p.limit = limit;
                self.projects.insert(name.clone(), p.clone());
            }
            _ => self.account.limit = limit,
        }
        Ok(vec![(RowKind::Limit { scope, on: limit.on }, limit.monthly)])
    }

    fn refund(&mut self, amount: Micros) -> Result<Vec<(RowKind, Micros)>, Refusal> {
        let available = self.available();
        if amount > available {
            return Err(Refusal::RefundAboveAvailable { available });
        }
        self.balance = self.balance.saturating_sub(amount);
        Ok(vec![(RowKind::Refund, amount)])
    }

    fn blocked(&self, today: Day) -> bool {
        let month = today.month();
        self.available() == Micros::ZERO || self.owed > Micros::ZERO || self.account.left(month, self.held) == Micros::ZERO
    }

    fn update_blocked(&mut self, today: Day) {
        match (self.blocked(today), self.blocked_since) {
            (true, None) => self.blocked_since = Some(today),
            (false, Some(_)) => self.blocked_since = None,
            _ => {}
        }
    }

    /// Whether metered storage of `project` takes writes today: the account has credit
    /// available, owes nothing, and both limits have room. Reads go on in every case.
    #[must_use]
    pub fn storage_writable(&self, project: &str, today: Day) -> bool {
        if self.blocked(today) {
            return false;
        }
        match self.projects.get(project) {
            Some(p) => p.left(today.month(), self.held_by(project)) > Micros::ZERO,
            None => true,
        }
    }

    /// The day the account became blocked, while it is.
    #[must_use]
    pub fn blocked_since(&self) -> Option<Day> {
        self.blocked_since
    }

    /// The notice due today for metered storage: the latest threshold crossed that is later
    /// than `sent` (the last notice already sent). The caller sends it to accounts that hold
    /// metered storage.
    #[must_use]
    pub fn storage_notice(&self, today: Day, sent: Option<NoticeKind>) -> Option<Notice> {
        let since = self.blocked_since?;
        let days = today.since(since);
        let kind = if days >= DELETE_DAYS {
            NoticeKind::Delete
        } else if days >= NOTICE_SECOND_DAYS {
            NoticeKind::Second
        } else if days >= NOTICE_FIRST_DAYS {
            NoticeKind::First
        } else {
            return None;
        };
        if sent.is_some_and(|s| s >= kind) {
            return None;
        }
        Some(Notice { kind, blocked_since: since, delete_on: since.plus(DELETE_DAYS) })
    }

    /// The account at a glance on `today`.
    #[must_use]
    pub fn status(&self, today: Day) -> Status {
        let month = today.month();
        let view = |s: &Spend, held: Micros| LimitView {
            limit: s.limit,
            used: s.spent_in(month).checked_add(held).unwrap_or(Micros(u64::MAX)),
        };
        Status {
            currency: self.currency.clone(),
            month,
            balance: self.balance,
            held: self.held,
            owed: self.owed,
            available: self.available(),
            account: view(&self.account, self.held),
            projects: self.projects.iter().map(|(n, s)| (n.clone(), view(s, self.held_by(n)))).collect(),
            storage_writable: !self.blocked(today),
        }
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
