//! When a family stops opening anything, how long a credential lives, and the tick's sweep of the
//! families that lapsed (planning/architecture.md section 5.3 `reg_family`, section 5.10
//! `credential_ttl_s` "12 h / 12 h / 12 h / 1 h", section 2.4 "credentials last their lifetime
//! (12 h, 1 h for business)"; the token server's `FAMILY_IDLE_SECS`, `JOIN_DEADLINE_SECS` and
//! `family_expires_at`; build unit S9, lane W1-S9b).
//!
//! Two rules end a family without anyone revoking it (the registry's times are day starts, so
//! both are read at the DAY: a deadline that is a day start is passed when TODAY is a later day,
//! and a family works through the whole of its last day; DRIFT X-DELTA-W1S9B-5):
//!
//! - the IDLE rule: a family unused for more than [`FAMILY_IDLE`] opens nothing, unless its account
//!   is paid or within the contract's grace after its period (`WRITABLE_GRACE`): so the family
//!   expires on `max(last_used + 90 d, period_until + 14 d)` ([`family_expires_at`]); the families
//!   of a locked or archived account never run out idle (their owner who comes back after years
//!   can still prove it);
//! - the JOIN deadline: a family nobody ever held (`generation == 0` and the first token never
//!   presented) opens nothing once [`JOIN_DEADLINE`] has passed since it was made, paid or not
//!   (DRIFT D-4: the token of an enrollment that never reached its device).
//!
//! The refresh enforces both at every presentation of a token ([`lapse_of`] is the one derivation);
//! [`sweep_families`] is the tick's housekeeping pass that REVOKES the families that lapsed, a
//! bounded number per pass, so that they stop counting as live.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use azlin_keys::Span;
use azlin_regbase::{AccountId, DayStart, Generation};

use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant};
use crate::family;
use crate::policy::PolicyCore;
use crate::rows::{AccountRow, AccountState, FamilyRow, RevokeReason};
use crate::store::{Change, PageLimit, RegistryRead};

/// How long a family may go unused before it opens nothing (a family unused for MORE than this is
/// expired; a paid account or its grace keeps it, [`family_expires_at`]).
pub const FAMILY_IDLE: Span = Span::days(90);

/// How long the family of an enrollment waits for its first use: after this a family nobody ever
/// held opens nothing, paid or not.
pub const JOIN_DEADLINE: Span = Span::days(7);

/// How long an account stays writable after its paid period ends: the contract's
/// `WRITABLE_GRACE_SECS` (14 days; a test compares the two numbers).
pub const WRITABLE_GRACE: Span = Span::days(14);

/// The longest a credential lives, whatever the policy says (section 5.10: 12 h).
pub const MAX_CREDENTIAL_TTL: Span = Span::hours(12);

/// The shortest a credential lives, whatever the policy says: a refresh that granted a credential
/// that ends before it is used would be no refresh.
pub const MIN_CREDENTIAL_TTL: Span = Span::minutes(1);

/// The longest a credential lives while its account is banned and within its grace (the token
/// server's `CRED_SECS`): a link presigned with it dies within the hour.
pub const BANNED_CREDENTIAL_TTL: Span = Span::hours(1);

/// How many idle families one pass of [`sweep_families`] looks at at most (the work of a pass is
/// bounded by this and by its limit, never by the size of the table).
pub const SWEEP_WINDOW: PageLimit = PageLimit::MAX;

/// The day a family stops opening anything: `max(last_used + 90 d, period_until + 14 d)` (the
/// second term only for an account that has a period). A family is expired when today is LATER than
/// this day. `None` when a date does not fit (no day start after the last one: a corrupt row, never
/// a real clock).
///
/// Implements planning/architecture.md section 5.3 (`reg_family`) and the token server's
/// `family_expires_at`; DRIFT X-DELTA-W1S9A-4 (`DayStart` arithmetic is checked) and
/// X-DELTA-W1S9B-6 (the answer is an `Option`).
///
/// Caller: `apply_refresh` (the answer's `family_expires_at`), `lapse_of`, `sweep_families`.
pub fn family_expires_at(last_used: DayStart, period_until: Option<DayStart>) -> Option<DayStart> {
    let idle = last_used.plus_days(FAMILY_IDLE)?;
    match period_until {
        None => Some(idle),
        Some(period) => Some(idle.max(period.plus_days(WRITABLE_GRACE)?)),
    }
}

/// How a family lapsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lapse {
    /// Nobody ever held it and its join deadline passed.
    NeverOpened,
    /// It was not used for longer than its idle limit, and its account is neither paid nor in its
    /// grace.
    Idle,
}

/// Whether `family` of `account` has lapsed by `today`, and how: the one derivation of the join
/// deadline and the idle rule, read by the refresh at every presentation of a token and by the
/// sweep. A revoked family is the caller's business (it is not asked).
///
/// Implements planning/architecture.md section 5.3 and the token server's
/// `never_held_past_deadline` and `authenticate_as` (the idle rule and `paid_or_in_grace`).
///
/// Caller: `apply_refresh`, `sweep_families`.
pub(crate) fn lapse_of(
    family: &FamilyRow,
    account: &AccountRow,
    today: DayStart,
) -> Result<Option<Lapse>, Invariant> {
    let held = family.generation != Generation::ZERO || family.current_used;
    if !held {
        let deadline = family
            .created_at
            .plus_days(JOIN_DEADLINE)
            .ok_or(Invariant::new("family_dates_overflow"))?;
        if today > deadline {
            return Ok(Some(Lapse::NeverOpened));
        }
    }
    // the families of a locked account do not run out idle: its owner who comes back can still
    // prove it and pay to get it back
    if matches!(account.state, AccountState::Locked | AccountState::Archived) {
        return Ok(None);
    }
    let expires = family_expires_at(family.last_used, account.period_until)
        .ok_or(Invariant::new("family_dates_overflow"))?;
    if today > expires {
        return Ok(Some(Lapse::Idle));
    }
    Ok(None)
}

/// How long a credential of this policy lives: the policy's `credential_ttl`, at least
/// [`MIN_CREDENTIAL_TTL`] and at most [`MAX_CREDENTIAL_TTL`].
///
/// Implements planning/architecture.md section 5.10 (`credential_ttl_s`).
///
/// Caller: `apply_refresh`.
pub(crate) fn credential_ttl(policy: &PolicyCore) -> Span {
    policy
        .credential_ttl
        .clamp(MIN_CREDENTIAL_TTL, MAX_CREDENTIAL_TTL)
}

/// What one pass of [`sweep_families`] did.
///
/// Caller: `Applied::reply` of `sweep_families`; S9i's tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SweepReport {
    /// How many families the pass looked at.
    pub examined: usize,
    /// How many families it revoked because nobody ever held them.
    pub never_opened: usize,
    /// How many families it revoked because they ran out idle.
    pub idle: usize,
    /// Whether the pass stopped before the end of what it could see: another pass may find more.
    pub more: bool,
}

impl SweepReport {
    /// How many families the pass revoked.
    pub fn revoked(&self) -> usize {
        self.never_opened + self.idle
    }
}

/// The tick's pass over the families that lapsed: it looks at the families last used before the
/// join deadline's cut-off, LEAST RECENTLY USED FIRST (ties by family id; at most
/// [`SWEEP_WINDOW`] of them), and REVOKES the first `limit` of them that lapsed: with reason
/// `NeverOpened` (nobody held them, the deadline passed) or `Idle` (unused past their idle limit,
/// their account neither paid nor in its grace). A family of a paid account, a family that has not
/// lapsed and a family that is already revoked are skipped and do not count against the limit; a
/// pass changes nothing else (no log line, no event: a lapsed family has no live credential, and
/// the log is not a refresh log, DRIFT X-DELTA-W1S9B-4).
///
/// Bounded: one list read of at most [`SWEEP_WINDOW`] ids and one read per family examined. Pure
/// and deterministic: the same registry, entry and limit give the same changes, in the order of the
/// list.
///
/// Implements planning/architecture.md section 5.3 (`reg_family`) and section 2.4 ("No entry can
/// stop the group": a pass is bounded).
///
/// Seam: S9i's `tick` (the dispatcher's periodic entry).
pub fn sweep_families(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    limit: PageLimit,
) -> Result<Applied<SweepReport>, ApplyError> {
    let today = DayStart::of(ctx.now);
    let mut report = SweepReport {
        examined: 0,
        never_opened: 0,
        idle: 0,
        more: false,
    };
    // a family is a candidate when it was last used before the join deadline's cut-off: that holds
    // every family that can have lapsed (a never-opened one has `last_used == created_at`, an idle
    // one was last used more than 90 days ago)
    let Some(cutoff) = today.minus_days(JOIN_DEADLINE) else {
        return Ok(Applied::nothing(report));
    };
    let candidates = view.families_idle_before(cutoff, SWEEP_WINDOW)?;
    report.more = candidates.len() >= SWEEP_WINDOW.get();
    let mut accounts: BTreeMap<AccountId, AccountRow> = BTreeMap::new();
    let mut changes = Vec::new();
    for id in &candidates {
        if report.revoked() >= limit.get() {
            report.more = true;
            break;
        }
        report.examined += 1;
        let family = view
            .family(id)?
            .ok_or(Invariant::new("idle_list_names_a_missing_family"))?;
        if family.revoked_at.is_some() {
            continue;
        }
        let account = match accounts.entry(family.account) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(
                view.account(&family.account)?
                    .ok_or(Invariant::new("family_without_account"))?,
            ),
        };
        let reason = match lapse_of(&family, account, today)? {
            None => continue,
            Some(Lapse::NeverOpened) => {
                report.never_opened += 1;
                RevokeReason::NeverOpened
            }
            Some(Lapse::Idle) => {
                report.idle += 1;
                RevokeReason::Idle
            }
        };
        changes.push(Change::PutFamily(family::revoke(&family, today, reason)));
    }
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: report,
    })
}
