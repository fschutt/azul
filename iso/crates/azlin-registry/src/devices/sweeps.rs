//! The regular work on devices: those that nobody let in, and revocations that nobody can ask for any more.
//!
//! No device begins to count here. When the waiting time of a new device is over is said by the team log, and
//! [`crate::dispatch::team_log::due`] writes it into the row. So a clock that jumps ahead lets nobody in by itself, and a log that
//! contradicts its tables holds up its own devices and no others.

use azlin_regbase::DayStart;

use super::enroll::is_stale_begin;
use super::limits::PENDING_BEGIN_TTL;
use super::revoke::revoke_device;
use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, StoreError};
use crate::rows::RevokeReason;
use crate::store::{Change, PageLimit, RegistryRead};

/// What [`sweep_begins`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BeginSweep {
    /// So many devices were forgotten.
    pub expired: usize,
    /// The run used its whole limit up, so there may be more.
    pub more: bool,
}

/// What [`sweep_revocations`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RevocationSweep {
    /// So many rows are gone.
    pub pruned: usize,
    /// The run used its whole limit up, so there may be more.
    pub more: bool,
}

/// Takes out the devices that nobody has let in for longer than [`PENDING_BEGIN_TTL`], the oldest first.
///
/// Nobody hears of it, because nobody was told when they asked.
///
/// # Errors
/// The store did not answer, or its list names a device that does not belong there.
///
/// Caller: the regular work (`dispatch/tick.rs`).
pub fn sweep_begins(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    limit: PageLimit,
) -> Result<Applied<BeginSweep>, ApplyError> {
    let today = DayStart::of(ctx.now);
    let stale = match today.minus_days(PENDING_BEGIN_TTL) {
        Some(day) => view.devices_unapproved_before(day, limit)?,
        None => Vec::new(),
    };
    let mut changes: Vec<Change> = Vec::new();
    for id in &stale {
        let row = view.device(id)?;
        let Some(row) = row.filter(|row| is_stale_begin(row, today)) else {
            return Err(StoreError::Corrupt("the list of new devices names another one").into());
        };
        revoke_device(&row, today, RevokeReason::NeverApproved, None, &mut changes);
    }
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: BeginSweep {
            expired: stale.len(),
            more: stale.len() >= limit.get(),
        },
    })
}

/// Takes away the revocations whose `prune_after` has come, the oldest first. A row without such a day stays for good.
///
/// *Example:* a credential was revoked that would have ended on Monday. From Tuesday on nobody can use it, whether the row is
/// there or not.
///
/// # Errors
/// The store did not answer.
///
/// Caller: the regular work (`dispatch/tick.rs`).
pub fn sweep_revocations(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    limit: PageLimit,
) -> Result<Applied<RevocationSweep>, ApplyError> {
    let due = view.revocations_prunable(DayStart::of(ctx.now), limit)?;
    let pruned = due.len();
    let changes: Vec<Change> = due.into_iter().map(Change::DeleteRevocation).collect();
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: RevocationSweep {
            pruned,
            more: pruned >= limit.get(),
        },
    })
}
