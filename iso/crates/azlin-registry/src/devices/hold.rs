//! The enrollment hold and the tick's sweeps (planning/architecture.md section 7.5 "Notice and
//! hold: ... The group withholds the wrap until `hold_until` (48 h by policy, D42)" and section 12
//! E2 "no key is released before its hold ends on any path"; section 4.1 "the leader commits a tick
//! entry every minute even when idle"; section 1.4 rule 4; build unit S9, lane W1-S9c).
//!
//! The hold has ONE door: [`sweep_holds`], run by the leader's tick, turns a pending device whose
//! `hold_until` has come into an active one. Nothing else reads the clock to release a wrap:
//! [`wraps_releasable`] looks at the device's state and never at a time, so a clock that jumps
//! forward releases nothing by itself (S40's time guard is what refuses the jump), and a veto
//! (a cancel) is final because a revoked device is `Never`.

use azlin_regbase::{DayStart, DeviceId, LeaderTime};

use crate::apply::{Applied, ApplyCtx};
use crate::entries::LogOf;
use crate::error::{ApplyError, StoreError};
use crate::rows::{DeviceRow, DeviceState, RevokeReason};
use crate::store::{Change, PageLimit, RegistryRead};

use super::limits::{PENDING_BEGIN_TTL, SWEEP_SCAN_ACCOUNTS_MAX};
use super::revoke::revoke_device;

/// Whether the metadata group may serve a wrap (`reg_wrap`) to a device.
///
/// Implements planning/architecture.md section 7.5 ("The group withholds the wrap until
/// `hold_until`") and section 12 E2.
///
/// Caller: S15 (the wrap serving of the metadata group) before it serves any wrap; the E2 matrix of
/// S47b.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Releasable {
    /// The device is active: its wraps may be served.
    Yes,
    /// The device is pending: nothing is served. `until` is the end of its hold, when it has one
    /// (an enrollment nobody approved yet has none). A hold that is over but not yet ended by the
    /// tick is still `Not`: the tick is the one door.
    Not {
        /// The exact time the hold ends.
        until: Option<LeaderTime>,
    },
    /// The device is revoked, or there is none: nothing is ever served.
    Never,
}

/// Whether a wrap may be served to `device`: `Yes` only for an ACTIVE device, `Not` for a pending
/// one (whatever its `hold_until`, however long ago it passed), `Never` for a revoked device and for
/// one that does not exist. A failed read is an error, never `Never`.
///
/// Implements planning/architecture.md section 7.5 and section 12 E2.
///
/// Caller: S15 (`azlin-keys` wrap serving) before it serves a wrap; S9i's origin tests.
pub fn wraps_releasable(
    view: &impl RegistryRead,
    device: &DeviceId,
) -> Result<Releasable, StoreError> {
    let Some(row) = view.device(device)? else {
        return Ok(Releasable::Never);
    };
    Ok(match row.state {
        DeviceState::Active => Releasable::Yes,
        DeviceState::Pending => Releasable::Not {
            until: row.hold_until,
        },
        DeviceState::Revoked => Releasable::Never,
    })
}

/// What one pass of a sweep did.
///
/// Caller: `sweep_holds`, `sweep_revocations`; S9i's tick adds the counts to its report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SweepReport {
    /// Pending devices whose hold ended and are active now.
    pub activated: usize,
    /// Enrollments nobody approved, revoked after [`PENDING_BEGIN_TTL`].
    pub expired: usize,
    /// Revocation rows past their `prune_after`, removed.
    pub pruned: usize,
    /// Whether the pass used its whole limit: more work may be due, the next tick continues.
    pub more: bool,
}

/// Whether `row` is a begin nobody approved that is older than [`PENDING_BEGIN_TTL`]: pending, no
/// hold, and its `last_seen` day (the day of the begin) more than the TTL back. A begin is never
/// stale on the TTL's last day: it lives at least the whole TTL. A day too far ahead to add the TTL
/// to is never stale.
///
/// Caller: `sweep_holds`, `enroll::begin` (a stale begin counts for nothing against the limits).
pub(crate) fn is_stale_begin(row: &DeviceRow, today: DayStart) -> bool {
    if row.state != DeviceState::Pending || row.hold_until.is_some() {
        return false;
    }
    match row.last_seen.plus_days(PENDING_BEGIN_TTL) {
        Some(lapses) => lapses < today,
        None => false,
    }
}

/// The stale begins of the first [`SWEEP_SCAN_ACCOUNTS_MAX`] accounts (one page of devices each),
/// oldest first, ties by device id. A STOP-GAP: the store has no work list for them, so the scan is
/// bounded by constants and an account beyond the bound is not reached until the store has the list
/// (drift row X-DELTA-W1S9C-4, request to lane W1-S9a: `devices_unapproved_before`). A begin that is
/// not reached still counts for nothing against its member's limits.
///
/// Caller: `sweep_holds`.
fn stale_begins(view: &impl RegistryRead, today: DayStart) -> Result<Vec<DeviceRow>, StoreError> {
    let accounts = view.accounts_page(None, PageLimit::new(SWEEP_SCAN_ACCOUNTS_MAX)?)?;
    let mut found: Vec<DeviceRow> = Vec::new();
    for account in &accounts {
        for row in view.devices_page(&account.account, None, PageLimit::MAX)? {
            if is_stale_begin(&row, today) {
                found.push(row);
            }
        }
    }
    found.sort_by_key(|row| (row.last_seen, row.device));
    Ok(found)
}

/// Whether the team log of the device's account has been settled up to the end of the hold. An account whose log has no mark says
/// nothing about the device yet, so the device goes on waiting.
fn settled_past_the_hold(view: &impl RegistryRead, row: &DeviceRow) -> Result<bool, StoreError> {
    let mark = view.log_mark(&row.account, &LogOf::Team)?;
    Ok(match (mark, row.hold_until) {
        (Some(mark), Some(until)) => until <= mark.settled,
        (Some(_), None) | (None, Some(_) | None) => false,
    })
}

/// The tick's sweep of enrollments: every pending device whose `hold_until` has come (at most
/// `limit`, the oldest hold first, ties by device id) becomes active (`hold_until` stays as history),
/// and with what is left of the limit the begins nobody approved for longer than
/// [`PENDING_BEGIN_TTL`] are revoked with the reason `NeverApproved`, oldest first. The tick is the
/// only door of a hold: this function is the one place a pending device becomes active by the
/// clock. Activation and expiry send no event: the enrollment was announced when it was approved
/// (a begin was never announced).
///
/// Whether the hold of a device in the team log ends well is decided by the log alone
/// (`dispatch::team_log::due`). Example: Anna's new laptop was to count from Sunday on, and on Saturday
/// she was taken out of the team. So a device whose log has not been settled up to the end of the hold
/// stays as it is, and the log says what becomes of it.
///
/// Implements planning/architecture.md section 7.5 ("The group withholds the wrap until
/// `hold_until`"), section 4.1 (the tick) and section 1.4 rule 4 (bounded work per entry).
///
/// Caller: S9i's `tick` (`dispatch/tick.rs`).
pub fn sweep_holds(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    limit: PageLimit,
) -> Result<Applied<SweepReport>, ApplyError> {
    let today = DayStart::of(ctx.now);
    let mut changes: Vec<Change> = Vec::new();

    let due = view.devices_hold_due(ctx.now, limit)?;
    let mut activated = 0usize;
    for id in &due {
        let Some(row) = view.device(id)? else {
            return Err(StoreError::Corrupt("the hold list names a device without a row").into());
        };
        let over = row.state == DeviceState::Pending
            && matches!(row.hold_until, Some(until) if until <= ctx.now);
        if !over {
            return Err(
                StoreError::Corrupt("the hold list names a device whose hold is not over").into(),
            );
        }
        if !settled_past_the_hold(view, &row)? {
            continue;
        }
        changes.push(Change::PutDevice(DeviceRow {
            state: DeviceState::Active,
            ..row
        }));
        activated += 1;
    }
    // A page of which every device waits for its log would come again in the same way.
    let mut more = due.len() >= limit.get() && activated > 0;

    let room = limit.get().saturating_sub(activated);
    let mut expired = 0usize;
    if room > 0 {
        let stale = stale_begins(view, today)?;
        more |= stale.len() > room;
        for row in stale.into_iter().take(room) {
            revoke_device(
                view,
                &row,
                today,
                RevokeReason::NeverApproved,
                None,
                &mut changes,
            )?;
            expired += 1;
        }
    }
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: SweepReport {
            activated,
            expired,
            pruned: 0,
            more,
        },
    })
}

/// The tick's sweep of revocation rows: every row whose `prune_after` day has come (at most
/// `limit`, the oldest first, ties by subject) is removed. Only a revoked credential nonce names a
/// `prune_after` (it is forgotten once the credential cannot be used any more); every other
/// revocation is kept, so the sweep removes exactly what the row itself says may go.
///
/// Implements planning/architecture.md section 5.3 (`reg_revocation`) and section 1.4 rule 4.
///
/// Caller: S9i's `tick` (`dispatch/tick.rs`).
pub fn sweep_revocations(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    limit: PageLimit,
) -> Result<Applied<SweepReport>, ApplyError> {
    let due = view.revocations_prunable(DayStart::of(ctx.now), limit)?;
    let pruned = due.len();
    let changes: Vec<Change> = due.into_iter().map(Change::DeleteRevocation).collect();
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: SweepReport {
            activated: 0,
            expired: 0,
            pruned,
            more: pruned >= limit.get(),
        },
    })
}
