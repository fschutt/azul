//! The ban (planning/architecture.md section 4.1 "operator rows that take access away are signed
//! too", section 5.3 `ban_until`; COMMANDS2 section 12 `ban`, `unban`; build unit S9, lane W1-S9d).
//!
//! A ban is a column and a rule, not a state of its own: `ban_until` is the day the grace ends. Until
//! that day the account's stored state is unchanged (the account reads and never writes, which the
//! checks of S9g derive from `ban_until`; its links stop at once); from that day on it is `Locked`
//! with the operator's hold, which the tick (`sweep_accounts`) writes down. No purge is scheduled
//! (COMMANDS2: "it locks"): a ban never deletes.
//!
//! DRIFT D-6 of the brief (the plan's `ban_until` row says "refresh refuses until then", COMMANDS2
//! says "it reads until the grace ends, then it locks"): the COMMANDS2 reading is built, as the old
//! ban v1 had it.
//!
//! The rows this module edits are the account's ONLY (`ban_until`, and the operator hold when a
//! finished ban is lifted); the state, the holds and the next step are brought up to date by
//! `lifecycle::settle`, which the caller (`operator::apply_operator`) runs on the result.

use azlin_contract::ReadOnlyWhy;
use azlin_keys::Span;
use azlin_regbase::{DayStart, LeaderTime};

use super::delete;
use super::refusal::AccountRefusal;
use crate::rows::{AccountRow, AccountState};

/// The longest grace of a ban: 30 days (the old `MAX_GRACE_HOURS` of 720; the signed row of the
/// operator names the day the grace ends, and a day farther ahead than this is refused).
///
/// Implements planning/architecture.md section 4.1 (an operator row is a signed, bounded act) and
/// COMMANDS2 section 12 (`ban --grace <d>`).
///
/// Caller: `ban::banned` (so `apply_operator`); azctl bounds `--grace` by the same number.
pub const MAX_BAN_GRACE: Span = Span::days(30);

/// Whether a ban's grace is over at `now`: the ban has an end and the leader's stamp has reached
/// it. The end itself counts as over (`now >= until`), as the old ban v1 had it.
///
/// Implements planning/architecture.md section 5.3 (`ban_until`) and COMMANDS2 section 12.
///
/// Caller: `lifecycle::derive_state`, `lifecycle::step_lines`, `delete`, `check::access`.
pub fn is_over(ban_until: Option<DayStart>, now: LeaderTime) -> bool {
    ban_until.is_some_and(|until| now >= until.start())
}

/// Whether the operator may sign on the day `signed` a ban that ends on `until`: the end must lie behind that day (`BanInThePast` otherwise:
/// a grace that is over before it began is no grace) and no later than [`MAX_BAN_GRACE`] after it (`GraceTooLong`). A sum that overflows is no
/// limit.
///
/// The day of signing decides, and not the time of the entry. Example: somebody was banned in spring until 10 May. In June all servers burn, and
/// the copy is from before the ban. The order goes to the registry again, and it is as right as it was in spring.
///
/// Caller: `banned`.
pub(crate) fn check_until(until: DayStart, signed: DayStart) -> Result<(), AccountRefusal> {
    if until <= signed {
        return Err(AccountRefusal::BanInThePast);
    }
    if let Some(latest) = signed.plus_days(MAX_BAN_GRACE) {
        if until > latest {
            return Err(AccountRefusal::GraceTooLong);
        }
    }
    Ok(())
}

/// The account's row after a `Ban { until }`, not yet settled: `Ok(None)` when the ban changes
/// nothing.
///
/// - an end that was in the past or beyond the longest grace on the day of signing is refused;
/// - a ban whose end is over when it comes locks at once (`settle`);
/// - a ban whose grace is already over keeps the account locked, and a new `Ban` does not give it a
///   new grace (that would open a locked account on a ban's word): the operator lifts the ban first
///   (DRIFT X-DELTA-W1S9D-10);
/// - the same end again changes nothing;
/// - a ban on an account that is being deleted ends the deletion: the operator holds the account,
///   and an erasure the account's owner asked for waits until the ban is lifted and is asked again
///   (DRIFT X-DELTA-W1S9D-8).
///
/// It sets `ban_until` and clears nothing else.
///
/// Implements planning/architecture.md section 4.1 and COMMANDS2 section 12 (`ban`).
///
/// Caller: `operator::apply_operator` (`OperatorAction::Ban`).
pub(crate) fn banned(
    row: &AccountRow,
    until: DayStart,
    signed: DayStart,
    now: LeaderTime,
) -> Result<Option<AccountRow>, AccountRefusal> {
    check_until(until, signed)?;
    if is_over(row.ban_until, now) || row.ban_until == Some(until) {
        return Ok(None);
    }
    let mut edited = if row.state == AccountState::Deleting {
        delete::leave_deleting(row)
    } else {
        row.clone()
    };
    edited.ban_until = Some(until);
    Ok(Some(edited))
}

/// The account's row after an `Unban`, not yet settled: `None` when there is no ban.
///
/// It clears `ban_until`. When the ban's grace was over, the operator hold the ban's end made goes
/// with it (DRIFT X-DELTA-W1S9D-10: the hold is one bit that `Lock` sets too, so a lock the operator
/// set before the ban's end is lifted with it); the state the entitlement implies is what
/// `settle` makes of the rest.
///
/// Implements planning/architecture.md section 4.1 and COMMANDS2 section 12 (`unban`).
///
/// Caller: `operator::apply_operator` (`OperatorAction::Unban`).
pub(crate) fn unbanned(row: &AccountRow, now: LeaderTime) -> Option<AccountRow> {
    let until = row.ban_until?;
    let mut edited = row.clone();
    if is_over(Some(until), now) {
        edited.holds = edited.holds.without(ReadOnlyWhy::Operator);
    }
    edited.ban_until = None;
    Some(edited)
}
