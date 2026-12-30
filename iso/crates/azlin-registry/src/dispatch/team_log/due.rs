//! Orders that waited and count now: the part of the regular work that belongs to the two signed lists. For a team log it is here, for the
//! member list of a space in `spaces/waits.rs`. One loop goes over both, in the order in which they are due.
//!
//! Example: on Friday at noon an owner takes another owner out. The entry stands in the log at once, and it counts from Sunday at noon.
//! No entry comes on Sunday. The mark of the log says "due: Sunday, noon", so the regular work finds the account, and the library of the
//! log says what counts now ([`settle`]). The rows are written with it in one step.
//!
//! Nobody has to wait for this. Whoever asks for the state of a team gets it settled to his own time
//! ([`team_now`](super::state::team_now)), also when the regular work is late.

use std::sync::Arc;

use azlin_regbase::{AccountId, LeaderTime};
use azlin_seams::Span;
use azlin_teamlog::{settle, TeamState};

use super::keys;
use super::rows::{broken, waits, Cause, NotTaken, Rows};
use super::state::{team_at, TeamStates};
use crate::apply::{Applied, ApplyCtx};
use crate::canon::{Canon, Reader, Writer};
use crate::dispatch::spaces::waits::end_waits;
use crate::dispatch::{Broken, Entry};
use crate::entries::{LogMark, LogOf};
use crate::error::{ApplyError, CanonError, Invariant, StoreError};
use crate::events::{DerivedEvent, Effect};
use crate::store::{Change, Overlay, PageLimit, RegistryRead};

/// When an account whose log and whose tables contradict each other is looked at again. Without a pause it would be the first of every
/// page, and with enough such accounts no other one would ever come up.
const AFTER_A_CONTRADICTION: Span = Span::hours(1);

/// A list that contradicts the tables, or of which a row is damaged. Nobody can change this list until somebody has looked at it, so the
/// server writes its account and the name of the rule into its own log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contradicts {
    pub account: AccountId,
    pub log: LogOf,
    pub broken: Broken,
}

fields_in_bytes! { Contradicts { account, log, broken } }

/// What one run did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamsSettled {
    /// Lists in which something counts since this run.
    pub settled: usize,
    /// Nothing of these was written.
    pub contradictions: Vec<Contradicts>,
    /// There were more than one run looks at.
    pub more: bool,
}

impl Canon for TeamsSettled {
    fn put(&self, w: &mut Writer) {
        let TeamsSettled {
            settled,
            contradictions,
            more,
        } = self;
        w.count(*settled);
        contradictions.put(w);
        more.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<TeamsSettled, CanonError> {
        Ok(TeamsSettled {
            settled: r.count()?,
            contradictions: Vec::get(r)?,
            more: bool::get(r)?,
        })
    }
}

/// The next time after `now` at which something in this state begins to count.
pub(super) fn next(state: &TeamState, now: LeaderTime) -> Option<LeaderTime> {
    let orders = state.waiting().map(|waiting| waiting.counts_from);
    orders.filter(|from| *from > now).min()
}

/// Lets everything in the signed lists count whose time has come. At most `limit` of them, the ones that wait longest first.
///
/// # Errors
///
/// The store did not answer. Then nothing counts, and the next run begins again.
pub fn settle_due(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    limit: PageLimit,
) -> Result<Applied<TeamsSettled>, ApplyError> {
    let ctx = &entry.ctx;
    let due = view.logs_due(ctx.now, limit)?;
    let mut seen = Overlay::new(view);
    let mut events: Vec<DerivedEvent> = Vec::new();
    let mut effects: Vec<Effect> = Vec::new();
    let mut done = TeamsSettled {
        settled: 0,
        contradictions: Vec::new(),
        more: due.len() >= limit.get(),
    };
    for (account, log) in due {
        let mark = seen
            .log_mark(&account, &log)?
            .ok_or(StoreError::Corrupt("a log is due and has no mark"))?;
        let one = match log {
            LogOf::Team => settle_one(&seen, ctx, entry.checks.teams, account, &mark),
            LogOf::Space(space) => end_waits(&seen, entry, &account, &space),
        };
        match one {
            Ok(one) => {
                seen.push(&one.changes);
                events.extend(one.events);
                effects.extend(one.effects);
                done.settled += 1;
            }
            Err(why) => {
                let broken = rule_of(why)?;
                // `settled` stays, so the next one begins with the same orders.
                seen.push(&[Change::PutLogMark(LogMark {
                    due: ctx.now.checked_add(AFTER_A_CONTRADICTION),
                    ..mark
                })]);
                done.contradictions.push(Contradicts {
                    account,
                    log,
                    broken: broken.into(),
                });
            }
        }
    }
    Ok(Applied {
        changes: seen.into_changes(),
        events,
        effects,
        reply: done,
    })
}

/// The rule that one list breaks, by its name.
///
/// # Errors
///
/// It is no fault of this list: the next one would get no answer either.
fn rule_of(why: ApplyError) -> Result<Invariant, ApplyError> {
    let name = match why {
        ApplyError::Invariant(broken) => return Ok(broken),
        ApplyError::Store(StoreError::Unavailable | StoreError::NeedsUpdate) => return Err(why),
        ApplyError::Store(StoreError::Corrupt(_)) => "signed_list_damaged",
        ApplyError::Store(StoreError::TooLarge(_)) => "signed_list_too_large",
        ApplyError::Store(
            StoreError::BadPage
            | StoreError::NotNext
            | StoreError::NotItsSpace
            | StoreError::NotItsShare,
        ) => "signed_list_beside_the_tables",
    };
    Ok(Invariant::new(name))
}

fn settle_one(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    teams: &dyn TeamStates,
    account: AccountId,
    mark: &LogMark,
) -> Result<Applied<()>, ApplyError> {
    let mut state = TeamState::clone(&*team_at(view, teams, mark)?);
    let mut rows = Rows::new(view, *ctx, account);
    catch_up(&mut rows, &mut state, ctx.now).map_err(of_the_tables)?;
    keys::tidy(&mut rows, &state, ctx.now)?;
    let after = LogMark {
        settled: ctx.now,
        due: next(&state, ctx.now),
        ..mark.clone()
    };
    rows.mark(after.clone());
    teams.keep(&after, Arc::new(state));
    Ok(rows.finish(()))
}

/// Writes what counts since the time up to which the state was settled. Nothing here comes from somebody who asks, so there is nobody
/// whom a refusal would tell something: the tables contradict the log.
pub(super) fn of_the_tables(why: NotTaken) -> ApplyError {
    match why {
        NotTaken::Device(_) => broken("team_log_device_is_another_one"),
        NotTaken::Account(_) => broken("team_log_order_that_the_account_refuses"),
        NotTaken::Failed(why) => why,
    }
}

/// Lets the orders of a state count whose time has come, and writes the rows that follow from them.
pub(super) fn catch_up<V: RegistryRead>(
    rows: &mut Rows<'_, V>,
    state: &mut TeamState,
    now: LeaderTime,
) -> Result<(), NotTaken> {
    let before = waits(state);
    let effects = settle(state, now);
    rows.take(&effects, &before, state, Cause::Time)
}
