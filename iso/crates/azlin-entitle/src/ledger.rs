//! The ledger: per account the paid period, the plan and the next version number; events in, entitlement drafts out
//! (planning/architecture.md 4.1 "a payment", "a refund or a chargeback", "a period ends unpaid, a downgrade", 5.11
//! "Entitlement v2", 2.17 "What a restore re-anchors"; PRICES 12.8 "Ordering and duplicates"; build unit S13, lane
//! W1-S13a).
//!
//! The ledger is PURE: no clock (`today` is a parameter), no randomness, no I/O but through [`AccountStore`] and the
//! price table's [`PlanBook`]. Its rules, each with the test that holds it:
//!
//! - ONCE-ONLY (N3): an event with a [`Source`] applies once; the same id again is a repeat that changes nothing. The
//!   `seen` ring is bounded ([`MAX_SEEN`]); an id that left it is accepted again (the integration's once-only tables
//!   are the first line of defence).
//! - THE PERIOD (N2, N6): a grant extends from the later of today and the old end (paying early never loses days,
//!   paying late starts today); a reduction shortens it, never below today and never raising an ended one.
//! - THE VERSION (N4): every draft's version is exactly the previous one plus 1, whatever `today` does.
//! - REVERSAL BEFORE GRANT (N5): a reduction whose grant has not arrived is held (bounded) and the grant nets against
//!   it.
//! - NO DRAFT WITHOUT A CHANGE: an event that changes nothing the registry reads returns `draft: None`.
//! - THE DRAFT IS OWED UNTIL HANDED OVER (N17): the version is allocated by the store's compare-and-set; signing and
//!   queueing follow and may be cut short by a crash. [`Ledger::handed_over`] marks the version queued; until then a
//!   repeat of the event, [`daily_pass`](crate::daily_pass) and [`Ledger::fast_forward`] return the owed draft again,
//!   byte for byte the same (its `issued_at` is the stored issue day, never today).
//! - THE REGISTRY WINS (N15): [`Ledger::fast_forward`] moves the version past what the registry holds.
//!
//! A plan the book does not know is [`LedgerError::UnknownTier`], never a default plan (N7).

use azlin_proto::units::Days;

use crate::draft::{state_at, EntitlementDraft};
use crate::ids::{AccountId, Day, EventId, TierId};
use crate::plan::PlanBook;
use crate::store::{AccountState, AccountStore, StateError, StoreError};

/// How often one call reads and tries to write again when the store's compare-and-set loses a race. After the last
/// try the call is [`LedgerError::Conflict`]; the event is once-only, so the caller may simply apply it again.
///
/// Caller: [`Ledger::apply`], [`Ledger::fast_forward`], [`Ledger::handed_over`] in this crate.
pub const CAS_TRIES: usize = 4;

/// What an event came from, for the once-only rule and for what the operator may ask about: a token, a voucher, a
/// cash code, a store purchase, a refund, a chargeback, an operator's action. No payer (D37).
///
/// Seam: first caller is S13-INT-3 (`blind::redeem` says `Token`, `redeem_voucher` `Voucher`, the webhooks `Refund` and
/// `Chargeback`, AzCtl `Operator`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    /// A blind period token, spent once on the account side.
    Token,
    /// A voucher code.
    Voucher,
    /// A cash code (cash by post).
    Cash,
    /// A store purchase (StoreKit, Play Billing), verified by the payments service.
    Store,
    /// A refund.
    Refund,
    /// A chargeback or a SEPA return.
    Chargeback,
    /// The operator, through AzCtl: a grant or a reduction made by hand.
    Operator,
}

/// Caller: the ledger in this crate.
impl SourceKind {
    /// Whether the kind may grant days or change a tier: everything but a refund and a chargeback.
    #[must_use]
    pub const fn is_grant(self) -> bool {
        !matches!(self, SourceKind::Refund | SourceKind::Chargeback)
    }

    /// Whether the kind may reduce a period: a refund, a chargeback or the operator.
    #[must_use]
    pub const fn is_reversal(self) -> bool {
        matches!(
            self,
            SourceKind::Refund | SourceKind::Chargeback | SourceKind::Operator
        )
    }

    /// Whether days of this kind are a gift: when an order is ended, nobody gets money for them.
    #[must_use]
    pub const fn is_gift(self) -> bool {
        matches!(self, SourceKind::Voucher | SourceKind::Operator)
    }
}

/// An event's once-only key and kind: "the same id twice is one effect".
///
/// Seam: first caller is S13-INT-3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    /// The once-only key: a hash, never a payer.
    pub id: EventId,
    /// What it came from.
    pub kind: SourceKind,
}

/// What becomes of the days that an account has left when it gets new ones.
///
/// Example: an account has 360 days of 100 GB left and gets one month of 5 TB. If each day stayed a day, it would have 5 TB
/// for 390 days at the price of 100 GB. So its 360 days count as what they are worth in the plan of 5 TB, for example 12.
///
/// Caller: `azlin_token::paid`, which knows the prices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rest {
    /// Each day that is left stays a day. When the plan changes, only the operator may say so: [`LedgerError::RestNotWeighed`].
    DayForDay,
    /// The days that are left are worth this many days in the new plan. Without a change of the plan they stay as they are.
    Worth(Days),
    /// No day is left, so the period begins now, in the middle of a day. The rest of today comes on top of the days that were bought, and
    /// it counts as a gift: whoever buys a month and gives it back on the same day has used one day of it, and not none.
    BeginsToday,
}

/// What happens to an account's plan or period (4.1's flows).
///
/// Seam: first caller is S13-INT-3 (the payment modules, the webhooks, AzCtl's `account invite`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Days were paid for: a blind period token redeemed on the account side, a voucher, a cash code, a store purchase.
    /// The account takes the plan `tier` the days were bought in.
    PeriodGranted {
        /// The account.
        account: AccountId,
        /// The plan the days were bought in.
        tier: TierId,
        /// How many days, 1 to [`Days::MAX`].
        days: Days,
        /// What becomes of the days that the account has left.
        rest: Rest,
        /// The once-only key and kind (not a reversal).
        source: Source,
    },
    /// Days were taken back: a refund or a chargeback ("the period shortened"). `of` is the id of the GRANT it undoes
    /// (its [`Source::id`]): it tells a reversal of a payment the ledger knows from one that arrived first (N5; drift
    /// row X-DELTA-W1S13A-10).
    PeriodReduced {
        /// The account.
        account: AccountId,
        /// How many days are taken back, 1 to [`Days::MAX`].
        days: Days,
        /// The reversal's own once-only key and kind (a reversal or the operator).
        source: Source,
        /// The id of the grant this undoes.
        of: EventId,
    },
    /// The operator ended an order and its money goes back, so days that were paid for go back too. Unlike a reduction it names no
    /// payment: nobody can see which order the tokens of an account came from (D37). It takes nothing that was a gift
    /// ([`AccountState::paid_left`]).
    TakenBack {
        /// The account.
        account: AccountId,
        /// How many days, 1 to [`Days::MAX`].
        days: Days,
        /// The once-only key and the kind (a reversal or the operator). The key may not show the order.
        source: Source,
    },
    /// An upgrade or a downgrade: the plan changes, the period does not (N7).
    TierChanged {
        /// The account.
        account: AccountId,
        /// The new plan.
        tier: TierId,
        /// The once-only key and kind (not a reversal).
        source: Source,
    },
    /// An `invite` cluster's account (AzCtl signs with the payments key from the Keychain): the plan and the end of
    /// its period. Applying the same invite twice changes nothing the second time.
    Invited {
        /// The account.
        account: AccountId,
        /// The plan.
        tier: TierId,
        /// The day the period ends; none: no end. Replaces the period.
        until: Option<Day>,
    },
}

/// Caller: the ledger in this crate.
impl Event {
    /// The account the event is about.
    #[must_use]
    pub fn account(&self) -> &AccountId {
        match self {
            Event::PeriodGranted { account, .. }
            | Event::PeriodReduced { account, .. }
            | Event::TakenBack { account, .. }
            | Event::TierChanged { account, .. }
            | Event::Invited { account, .. } => account,
        }
    }
}

/// What applying an event did to the account.
///
/// Seam: first caller is S13-INT-3's event loop, which logs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// The event changed what the account remembers.
    Applied,
    /// The event was applied before: nothing changed.
    Duplicate,
    /// A reduction whose grant has not arrived: held until it does (N5).
    ReversalHeld,
}

/// The result of [`Ledger::apply`]: the draft to issue, none when the event changed nothing the registry must know.
///
/// Seam: first caller is S13-INT-3's event loop, which signs the draft and hands it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// The entitlement to issue; none when the registry has nothing to learn.
    pub draft: Option<EntitlementDraft>,
    /// What happened.
    pub effect: Effect,
}

/// Why an event, a pass or a fast-forward was not applied. A store failure is `Store`: nothing was applied (or the
/// caller reads again); it is never read as "nothing to do".
///
/// Seam: first caller is S13-INT-3's event loop, which pages on the variants that need a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LedgerError {
    /// The store failed.
    #[error("the store failed: {0}")]
    Store(#[from] StoreError),
    /// The tier is not in the plan book: never a default plan (N7).
    #[error("the tier is not in the plan book")]
    UnknownTier,
    /// The event needs an account that has no entitlement yet (a tier change, a fast-forward).
    #[error("the account has no entitlement yet")]
    UnknownAccount,
    /// The source's kind does not fit the event (a refund granting days, a token reducing them).
    #[error("the source's kind does not fit the event")]
    WrongSourceKind,
    /// Days that somebody paid for change the plan of an account that has days left, and the event does not say what
    /// those are worth in the new plan.
    #[error(
        "the plan changes while days are left, and nobody said what they are worth in the new one"
    )]
    RestNotWeighed,
    /// More days are to be taken back than the account has left of those that were paid for.
    #[error("the account does not have so many paid days left")]
    NotLeft,
    /// A reduction names its own id as the grant it undoes.
    #[error("a reduction cannot undo itself")]
    BadChain,
    /// An event of 0 days.
    #[error("an event moves at least one day")]
    NoDays,
    /// An event of more than [`Days::MAX`] days.
    #[error("an event moves at most 36525 days")]
    DaysTooLong,
    /// The period would end more than [`Days::MAX`] days from today.
    #[error("the period would end more than 36525 days from today")]
    PeriodTooLong,
    /// A day past the last one that fits.
    #[error("a day past the last one that fits")]
    DayOverflow,
    /// A version past the last one that fits.
    #[error("a version past the last one that fits")]
    VersionOverflow,
    /// The account holds its limit of reversals that wait for their grants.
    #[error("the account holds 16 reversals that wait for their grants")]
    PendingFull,
    /// The stored state breaks its own rules.
    #[error("the stored state breaks its rules")]
    Corrupt,
    /// The compare-and-set lost every try; the event may be applied again.
    #[error("the store's compare-and-set lost every try")]
    Conflict,
    /// A store returned more accounts than the page limit.
    #[error("a store returned more accounts than the page limit")]
    PageTooLarge,
    /// `handed_over` named a version the account has not issued.
    #[error("the version has not been issued")]
    VersionAhead,
}

impl From<StateError> for LedgerError {
    fn from(error: StateError) -> LedgerError {
        match error {
            StateError::PendingTooMany => LedgerError::PendingFull,
            _ => LedgerError::Corrupt,
        }
    }
}

/// What one decision says to do: write `write` (a compare-and-set against the state that was read) and return `draft`.
struct Decision {
    write: Option<AccountState>,
    draft: Option<EntitlementDraft>,
    effect: Effect,
}

fn check_days(days: Days) -> Result<(), LedgerError> {
    if days.get() == 0 {
        return Err(LedgerError::NoDays);
    }
    if days > Days::MAX {
        return Err(LedgerError::DaysTooLong);
    }
    Ok(())
}

fn check_period(end: Day, today: Day) -> Result<(), LedgerError> {
    match end.since(today) {
        Some(span) if span > Days::MAX => Err(LedgerError::PeriodTooLong),
        _ => Ok(()),
    }
}

/// The draft of the stored version, as it was (or would have been) issued: its `issued_at` is the stored issue day, so
/// a repeat is byte-identical to the first (N14, N17).
fn redo<P: PlanBook + ?Sized>(
    plans: &P,
    account: &AccountId,
    state: &AccountState,
) -> Result<EntitlementDraft, LedgerError> {
    let tier = state.tier.as_ref().ok_or(LedgerError::Corrupt)?;
    let issued = state.last_issued.ok_or(LedgerError::Corrupt)?;
    let plan = plans.plan(tier).ok_or(LedgerError::UnknownTier)?;
    Ok(EntitlementDraft::of_plan(
        *account,
        plan,
        state.period_until,
        state_at(state.period_until, issued),
        issued,
        state.version,
    ))
}

/// Allocates the next version for `state` (already holding its new tier and period) and builds the draft issued on
/// `today`. The version is exactly the previous one plus 1: never taken from a clock (N4).
fn issue<P: PlanBook + ?Sized>(
    plans: &P,
    account: &AccountId,
    state: &mut AccountState,
    today: Day,
) -> Result<EntitlementDraft, LedgerError> {
    let tier = state.tier.as_ref().ok_or(LedgerError::Corrupt)?;
    let plan = plans.plan(tier).ok_or(LedgerError::UnknownTier)?;
    let version = state
        .version
        .checked_add(1)
        .ok_or(LedgerError::VersionOverflow)?;
    let draft = EntitlementDraft::of_plan(
        *account,
        plan,
        state.period_until,
        state_at(state.period_until, today),
        today,
        version,
    );
    state.version = version;
    state.last_issued = Some(today);
    Ok(draft)
}

/// Whether an entitlement for (`tier`, `period`) issued on `today` would say something the latest one does not: a
/// first entitlement, another plan, another period, or another state word.
fn visible_change(
    old: &AccountState,
    tier: Option<&TierId>,
    period: Option<Day>,
    today: Day,
) -> bool {
    old.version == 0
        || old.tier.as_ref() != tier
        || old.period_until != period
        || old.registry_state() != state_at(period, today)
}

/// How many of the days that are left are gifts, when `left` days count as `kept` from now on: the same part of them, rounded up.
///
/// Example: ten of 40 days came from a voucher. In a larger plan the 40 days are worth 9, and 3 of those are gifts.
fn gifts_in(gifts: Days, left: Days, kept: Days) -> Days {
    if left.get() == 0 {
        return Days::new(0);
    }
    let part = u64::from(gifts.min(left).get()) * u64::from(kept.get());
    let part = part.div_ceil(u64::from(left.get()));
    u32::try_from(part).map_or(kept, |part| Days::new(part).min(kept))
}

/// A repeat: nothing is written; the draft that is still owed goes out again.
fn repeat<P: PlanBook + ?Sized>(
    plans: &P,
    account: &AccountId,
    state: &AccountState,
) -> Result<Decision, LedgerError> {
    let draft = if state.owed() {
        Some(redo(plans, account, state)?)
    } else {
        None
    };
    Ok(Decision {
        write: None,
        draft,
        effect: Effect::Duplicate,
    })
}

/// The whole of the ledger's rules for one event, as a function of the state read: no store, no clock but `today`.
fn decide<P: PlanBook + ?Sized>(
    plans: &P,
    account: &AccountId,
    today: Day,
    old: Option<&AccountState>,
    event: &Event,
) -> Result<Decision, LedgerError> {
    match event {
        Event::PeriodGranted {
            tier,
            days,
            rest,
            source,
            ..
        } => {
            if !source.kind.is_grant() {
                return Err(LedgerError::WrongSourceKind);
            }
            check_days(*days)?;
            if let Some(state) = old {
                if state.seen.contains(&source.id) {
                    return repeat(plans, account, state);
                }
            }
            if plans.plan(tier).is_none() {
                return Err(LedgerError::UnknownTier);
            }
            let mut state = old.cloned().unwrap_or_default();
            state.seen.insert(source.id);
            let net = match state.pending.take(&source.id) {
                Some(held) => days.get().saturating_sub(held.get()),
                None => days.get(),
            };
            if net == 0 {
                // the payment was reversed before it arrived: it buys nothing and the account keeps what it had
                return Ok(Decision {
                    write: Some(state),
                    draft: None,
                    effect: Effect::Applied,
                });
            }
            let changes = state.tier.as_ref().is_some_and(|had| had != tier);
            let left = state.left(today);
            // what the days that are left count from now on, and the rest of today where the period begins
            let (kept, on_top) = match rest {
                Rest::BeginsToday if left.get() == 0 => (left, 1),
                _ if left.get() == 0 || !changes => (left, 0),
                Rest::Worth(days) => (*days, 0),
                Rest::DayForDay if source.kind == SourceKind::Operator => (left, 0),
                Rest::DayForDay | Rest::BeginsToday => return Err(LedgerError::RestNotWeighed),
            };
            let base = today.plus(kept).ok_or(LedgerError::DayOverflow)?;
            let given = Days::new(net.saturating_add(on_top));
            let end = base.plus(given).ok_or(LedgerError::DayOverflow)?;
            check_period(end, today)?;
            let gifts = gifts_in(state.gifts, left, kept);
            let new = if source.kind.is_gift() { net } else { 0 };
            let new = new.saturating_add(on_top);
            state.gifts = Days::new(gifts.get().saturating_add(new));
            state.tier = Some(tier.clone());
            state.period_until = Some(end);
            let draft = issue(plans, account, &mut state, today)?;
            Ok(Decision {
                write: Some(state),
                draft: Some(draft),
                effect: Effect::Applied,
            })
        }
        Event::PeriodReduced {
            days, source, of, ..
        } => {
            if !source.kind.is_reversal() {
                return Err(LedgerError::WrongSourceKind);
            }
            check_days(*days)?;
            if *of == source.id {
                return Err(LedgerError::BadChain);
            }
            if let Some(state) = old {
                if state.seen.contains(&source.id) {
                    return repeat(plans, account, state);
                }
            }
            let mut state = old.cloned().unwrap_or_default();
            let granted = state.seen.contains(of);
            state.seen.insert(source.id);
            if !granted {
                // the grant it undoes has not arrived: held until it does (N5)
                state.pending.hold(*of, *days)?;
                return Ok(Decision {
                    write: Some(state),
                    draft: None,
                    effect: Effect::ReversalHeld,
                });
            }
            let end = match state.period_until {
                Some(end) if end > today => {
                    let cut = end.saturating_minus(*days);
                    Some(if cut < today { today } else { cut })
                }
                other => other,
            };
            let tier = state.tier.clone();
            let draft = if state.version > 0 && visible_change(&state, tier.as_ref(), end, today) {
                state.period_until = end;
                state.gifts = state.gifts.min(state.left(today));
                Some(issue(plans, account, &mut state, today)?)
            } else {
                None
            };
            Ok(Decision {
                write: Some(state),
                draft,
                effect: Effect::Applied,
            })
        }
        Event::TakenBack { days, source, .. } => {
            if !source.kind.is_reversal() {
                return Err(LedgerError::WrongSourceKind);
            }
            check_days(*days)?;
            let mut state = match old {
                Some(state) if state.seen.contains(&source.id) => {
                    return repeat(plans, account, state)
                }
                Some(state) if state.version > 0 => state.clone(),
                Some(_) | None => return Err(LedgerError::UnknownAccount),
            };
            if *days > state.paid_left(today) {
                return Err(LedgerError::NotLeft);
            }
            state.seen.insert(source.id);
            state.period_until = state.period_until.map(|end| end.saturating_minus(*days));
            let draft = issue(plans, account, &mut state, today)?;
            Ok(Decision {
                write: Some(state),
                draft: Some(draft),
                effect: Effect::Applied,
            })
        }
        Event::TierChanged { tier, source, .. } => {
            if !source.kind.is_grant() {
                return Err(LedgerError::WrongSourceKind);
            }
            if let Some(state) = old {
                if state.seen.contains(&source.id) {
                    return repeat(plans, account, state);
                }
            }
            let known = old.filter(|state| state.version > 0);
            let Some(known) = known else {
                return Err(LedgerError::UnknownAccount);
            };
            if plans.plan(tier).is_none() {
                return Err(LedgerError::UnknownTier);
            }
            let mut state = known.clone();
            state.seen.insert(source.id);
            let draft = if visible_change(&state, Some(tier), state.period_until, today) {
                state.tier = Some(tier.clone());
                Some(issue(plans, account, &mut state, today)?)
            } else {
                None
            };
            Ok(Decision {
                write: Some(state),
                draft,
                effect: Effect::Applied,
            })
        }
        Event::Invited { tier, until, .. } => {
            if plans.plan(tier).is_none() {
                return Err(LedgerError::UnknownTier);
            }
            if let Some(end) = until {
                check_period(*end, today)?;
            }
            let mut state = old.cloned().unwrap_or_default();
            if !visible_change(&state, Some(tier), *until, today) {
                return repeat(plans, account, &state);
            }
            state.tier = Some(tier.clone());
            state.period_until = *until;
            state.gifts = state.left(today);
            let draft = issue(plans, account, &mut state, today)?;
            Ok(Decision {
                write: Some(state),
                draft: Some(draft),
                effect: Effect::Applied,
            })
        }
    }
}

/// The ledger: the accounts' state in a store, the plans in a book.
///
/// Seam: first caller is S13-INT-3's payment loop (events in), the daily tick and the restore hook.
pub struct Ledger<'p, S: AccountStore, P: PlanBook + ?Sized> {
    store: S,
    plans: &'p P,
}

impl<S: AccountStore, P: PlanBook + ?Sized> std::fmt::Debug for Ledger<'_, S, P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ledger").finish_non_exhaustive()
    }
}

/// Seam: first caller of `apply`, `fast_forward` and `handed_over` is S13-INT-3's payment loop, restore hook and
/// service loop (the last two through [`hand_over`](crate::hand_over) and
/// [`settle_fast_forwards`](crate::settle_fast_forwards) in this crate); `new`, `store`, `store_mut` and `into_store`
/// are the integration's way to build the ledger over its SQL store and to read the store back; `state` is read by
/// AzCtl's account pages and by the daily tick's logs.
impl<'p, S: AccountStore, P: PlanBook + ?Sized> Ledger<'p, S, P> {
    /// A ledger over `store` and `plans`.
    pub fn new(store: S, plans: &'p P) -> Ledger<'p, S, P> {
        Ledger { store, plans }
    }

    /// The store.
    pub fn store(&self) -> &S {
        &self.store
    }

    /// The store, to change: the tests' way to move a restored database under the ledger.
    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
    }

    /// The store, given back.
    pub fn into_store(self) -> S {
        self.store
    }

    /// The state of `account`, checked: none when the ledger has none.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Store`] when the read failed, [`LedgerError::Corrupt`] for a state that breaks its rules.
    pub fn state(&self, account: &AccountId) -> Result<Option<AccountState>, LedgerError> {
        match self.store.get(account)? {
            Some(state) => {
                state.check()?;
                Ok(Some(state))
            }
            None => Ok(None),
        }
    }

    /// Applies one event: once-only by `Source.id`; returns the draft to issue (none when the event changed nothing the
    /// registry must know, and for a repeat whose draft is not owed).
    ///
    /// # Errors
    ///
    /// [`LedgerError`]: a store failure (nothing was applied), an unknown tier or account, an event that breaks the
    /// rules of its shape, or [`LedgerError::Conflict`] when the store's compare-and-set lost every try (apply it
    /// again: the event is once-only).
    pub fn apply(&mut self, today: Day, event: Event) -> Result<Applied, LedgerError> {
        let account = *event.account();
        for _ in 0..CAS_TRIES {
            let old = self.state(&account)?;
            let decision = decide(self.plans, &account, today, old.as_ref(), &event)?;
            let Some(new) = decision.write else {
                return Ok(Applied {
                    draft: decision.draft,
                    effect: decision.effect,
                });
            };
            let expect = match &old {
                Some(state) => state.rev,
                None => 0,
            };
            match self.store.put_cas(&account, expect, new) {
                Ok(()) => {
                    return Ok(Applied {
                        draft: decision.draft,
                        effect: decision.effect,
                    })
                }
                Err(StoreError::Conflict) => {}
                Err(error) => return Err(LedgerError::Store(error)),
            }
        }
        Err(LedgerError::Conflict)
    }

    /// The registry answered `Stale { current }` to a submission: moves the version past `current` and returns the
    /// draft of the CURRENT period state to issue (N15; 2.17: a restored `accounts` database must not lose to a newer
    /// registry). When the ledger is already past `current`, there is nothing to move: the draft that is still owed, if
    /// any, goes out again.
    ///
    /// # Errors
    ///
    /// [`LedgerError::UnknownAccount`] for an account without an entitlement, [`LedgerError::UnknownTier`] when the
    /// book lost the account's plan, [`LedgerError::VersionOverflow`], [`LedgerError::Store`],
    /// [`LedgerError::Conflict`].
    pub fn fast_forward(
        &mut self,
        account: &AccountId,
        current: u64,
        today: Day,
    ) -> Result<Option<EntitlementDraft>, LedgerError> {
        for _ in 0..CAS_TRIES {
            let old = match self.state(account)? {
                Some(state) if state.version > 0 => state,
                _ => return Err(LedgerError::UnknownAccount),
            };
            if current < old.version {
                return if old.owed() {
                    Ok(Some(redo(self.plans, account, &old)?))
                } else {
                    Ok(None)
                };
            }
            let version = current.checked_add(1).ok_or(LedgerError::VersionOverflow)?;
            let mut new = old.clone();
            new.version = version;
            let tier = new.tier.as_ref().ok_or(LedgerError::Corrupt)?;
            let plan = self.plans.plan(tier).ok_or(LedgerError::UnknownTier)?;
            let draft = EntitlementDraft::of_plan(
                *account,
                plan,
                new.period_until,
                state_at(new.period_until, today),
                today,
                version,
            );
            new.last_issued = Some(today);
            match self.store.put_cas(account, old.rev, new) {
                Ok(()) => return Ok(Some(draft)),
                Err(StoreError::Conflict) => {}
                Err(error) => return Err(LedgerError::Store(error)),
            }
        }
        Err(LedgerError::Conflict)
    }

    /// Marks `version` handed to the outbox: the draft of that version is no longer owed. Idempotent; a lower version
    /// than the one marked is a no-op. A failure leaves the draft owed: the daily pass issues it again and the outbox
    /// collapses the repeat, so a caller may log it and go on.
    ///
    /// # Errors
    ///
    /// [`LedgerError::UnknownAccount`], [`LedgerError::VersionAhead`] for a version the account has not issued,
    /// [`LedgerError::Store`], [`LedgerError::Conflict`].
    pub fn handed_over(&mut self, account: &AccountId, version: u64) -> Result<(), LedgerError> {
        for _ in 0..CAS_TRIES {
            let Some(old) = self.state(account)? else {
                return Err(LedgerError::UnknownAccount);
            };
            if version > old.version {
                return Err(LedgerError::VersionAhead);
            }
            if version <= old.handed_over {
                return Ok(());
            }
            let mut new = old.clone();
            new.handed_over = version;
            match self.store.put_cas(account, old.rev, new) {
                Ok(()) => return Ok(()),
                Err(StoreError::Conflict) => {}
                Err(error) => return Err(LedgerError::Store(error)),
            }
        }
        Err(LedgerError::Conflict)
    }

    /// What the daily pass issues for one account that [`AccountStore::accounts_due`] listed: a lapse (the period
    /// ended unpaid and the latest entitlement does not say so: ONE new version with `state: Lapsed`, N8), else the
    /// draft that is still owed; none when the account is not due any more.
    pub(crate) fn settle_due(
        &mut self,
        account: &AccountId,
        today: Day,
    ) -> Result<Option<EntitlementDraft>, LedgerError> {
        for _ in 0..CAS_TRIES {
            let Some(old) = self.state(account)? else {
                return Ok(None);
            };
            if old.lapse_due(today) {
                let mut new = old.clone();
                let draft = issue(self.plans, account, &mut new, today)?;
                match self.store.put_cas(account, old.rev, new) {
                    Ok(()) => return Ok(Some(draft)),
                    Err(StoreError::Conflict) => {}
                    Err(error) => return Err(LedgerError::Store(error)),
                }
            } else if old.owed() {
                return Ok(Some(redo(self.plans, account, &old)?));
            } else {
                return Ok(None);
            }
        }
        Err(LedgerError::Conflict)
    }
}
