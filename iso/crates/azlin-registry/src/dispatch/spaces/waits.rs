//! The orders in a member list that waited, and count from now on.
//!
//! Example: a program on Anna's computer lets Mallory into a space, and no passkey signed that. The entry stands in the list at once and counts 24
//! hours later, unless somebody stops it. No entry comes at that time, so the regular work of the group ends the wait: Mallory has a right from then
//! on, and it stands in the rows.
//!
//! An order waits only when it gives something. So nobody keeps a right for longer when the regular work is late.

use std::sync::Arc;

use azlin_regbase::{AccountId, SpaceId};
use azlin_spaces::{settle, SpaceState};

use super::account::{Account, RootSpace};
use super::lists;
use super::take::Stop;
use super::writes::{self, next_due};
use crate::apply::{settles_to, Applied};
use crate::dispatch::team_log::{team_now, NoTeam};
use crate::dispatch::Entry;
use crate::entries::{LogMark, LogOf};
use crate::error::{ApplyError, Invariant};
use crate::events::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::store::{Change, RegistryRead};

/// Ends the waits of this list whose time has come, at the time of the entry. Without one nothing changes.
///
/// # Errors
///
/// The store does not answer, or its rows contradict each other. Then every wait stays as it is, and the next round tries again.
///
/// Caller: the regular work of the group, for every member list among `logs_due`.
pub fn end_waits(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    account: &AccountId,
    space: &SpaceId,
) -> Result<Applied<()>, ApplyError> {
    // The clock of one server ends no wait. This is a time on which the servers agreed.
    let now = settles_to(view, entry.ctx.now)?;
    let checks = entry.checks;
    let before = view.log_mark(account, &LogOf::Space(*space))?;
    let Some(before) = before.filter(|mark| mark.due.is_some_and(|due| due <= now)) else {
        return Ok(Applied::nothing(()));
    };
    let list = lists::list_at(view, checks.spaces, space, &before)?;
    let team = team_now(view, checks.teams, account, now).map_err(|why| match why {
        NoTeam::NotBegun => Invariant::new("space_without_a_team_log").into(),
        NoTeam::Unreadable(why) => ApplyError::Store(why),
    })?;
    // The end of a wait is judged by the rules of that moment, which the view looks up itself.
    let policy = team.policy().clone();
    let people = Account::new(view, &team, checks.passkeys, policy, RootSpace::There, now)
        .map_err(|_| Invariant::new("space_without_a_team_log"))?;
    let mut state = SpaceState::clone(&list);
    let effects = settle(&mut state, &people, now).map_err(|_| match people.failure() {
        Some(why) => ApplyError::Store(why),
        None => Invariant::new("wait_not_judged").into(),
    })?;
    let mark = LogMark {
        settled: now,
        due: next_due(&state),
        ..before
    };
    let changes = writes::follows(view, &state, &effects);
    let mut changes = changes.map_err(|stop| match stop {
        Stop::Failed(why) => why,
        // A new file request counts at once, so no wait ends with one.
        Stop::Refused(_) => Invariant::new("end_of_a_wait_refused").into(),
    })?;
    changes.push(Change::PutLogMark(mark.clone()));
    // Whoever has a right from now on hears it by his row. The others hear that the list says something new, although it has no new entry: a device
    // of a manager looks who has no key yet (`space_key_get`, `Missing`).
    let list_is_new = DerivedEvent {
        kind: EventKind::LogAppended,
        account: *account,
        subject: EventSubject::Space(*space),
        audience: Audience::AllDevicesOfAccount,
        index: entry.ctx.index,
    };
    checks.spaces.keep(&mark, Arc::new(state));
    Ok(Applied {
        changes,
        events: vec![list_is_new],
        effects: Vec::new(),
        reply: (),
    })
}

#[cfg(test)]
#[path = "waits_test.rs"]
mod tests;
