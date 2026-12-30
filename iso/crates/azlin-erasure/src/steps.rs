//! The deletion of one account, step by step (planning/architecture.md section 5.17 steps 3 and 4).
//!
//! ```text
//! begin -> key of the names -> links -> each space: look, then go or stay
//!                                         |
//!            the spaces that stay <-------+-------> sessions, keys, groups, devices, members, the account -> gone
//!            (look again later)                      (when no space is left)
//! ```
//!
//! Each step is one entry of the metadata log and touches at most [`Rows::PLAN`] rows. An account with a million files takes some thousand
//! steps, and everybody else is served in between. How far it is stands in a row ([`Erasing`]), written with the changes of the step. So a
//! server that was off, or a new leader, goes on at the same place.
//!
//! Example: the power goes off while the files of the space "Photos" go. The keys of "Photos" went first, so what is left of it is noise.
//! After the start the next step takes the next 500 rows.

use core::num::NonZeroU32;

use azlin_regbase::{AccountId, DayStart, LeaderTime, SpaceId};
use azlin_teamlog::EntitlementVersion;

use crate::journal::Erased;
use crate::order::DueOrder;
use crate::parts::{LastPart, OncePart, Part, SpacePart};
use crate::spaces::{latest, Hold, Kept, Mark, Next};
use crate::store::{AccountIs, AccountNow, Left, Store};

/// How many rows one step may read and take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rows(NonZeroU32);

impl Rows {
    /// 500 rows (est.): some milliseconds of work for a server.
    pub const PLAN: Rows = match NonZeroU32::new(500) {
        Some(rows) => Rows(rows),
        None => Rows(NonZeroU32::MIN),
    };

    /// So many rows.
    #[must_use]
    pub const fn new(rows: NonZeroU32) -> Rows {
        Rows(rows)
    }
}

/// Where a deletion is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    /// It takes what goes at once.
    Once(OncePart),
    /// It looks for the first space behind this one.
    NextSpace {
        /// The space before; `None` at the start.
        after: Option<SpaceId>,
    },
    /// It looks for locks in a space.
    Looks {
        /// The space.
        space: SpaceId,
        /// Where it goes on; `None` at the start.
        from: Option<Mark>,
        /// The latest end of a lock so far.
        locked: Option<LeaderTime>,
    },
    /// It takes a space away.
    Goes {
        /// The space.
        space: SpaceId,
        /// What of it.
        part: SpacePart,
    },
    /// Only spaces are left that have to stay.
    Waits {
        /// When it looks at the first of them again.
        until: LeaderTime,
    },
    /// No space is left. It takes the rest.
    Last(LastPart),
}

/// How far the deletion of one account is. The registry keeps it as a row until the account is gone.
///
/// Only [`begin`] and [`begin_again`] make the first one. The one needs the order, the other the line that the order has left. The registry
/// makes the others out of its own rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Erasing {
    /// The account.
    pub account: AccountId,
    /// Where it is.
    pub stage: Stage,
}

/// Why a deletion does not begin. The account stays as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotBegun<F> {
    /// The order counts later than the time of this entry.
    #[error("the order does not count yet")]
    TooEarly,
    /// It has begun already.
    #[error("the deletion is under way")]
    UnderWay,
    /// There is no such account.
    #[error("there is no such account")]
    NoAccount,
    /// The registry does not say that the account is being deleted, or its 14 days are not over. The team log says something else, so one of
    /// both is damaged, or behind the other after a restore.
    #[error("the registry does not say that this account is being deleted")]
    InUse,
    /// An operator has closed the account. While that holds, all of it stays.
    #[error("the account is closed by an operator, so it stays")]
    Banned,
    /// The registry failed.
    #[error("the registry: {0}")]
    Store(#[source] F),
}

/// Why a step failed. It changes no row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EraseFault<F> {
    /// The registry failed.
    #[error("the registry: {0}")]
    Store(#[source] F),
    /// The registry says that rows are left and takes none.
    #[error("rows are left that do not go")]
    Stuck(Part),
    /// The registry gives the same page of a space again and again.
    #[error("the look for locks in a space does not advance")]
    Circles(SpaceId),
    /// The journal has no line for the account.
    #[error("a deletion is under way, and the journal has no line for it")]
    NoLine,
}

impl<F> From<F> for EraseFault<F> {
    fn from(fault: F) -> EraseFault<F> {
        EraseFault::Store(fault)
    }
}

/// What a step came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Went {
    /// There is more to do. The leader writes the next step at its next tick.
    More,
    /// Some spaces have to stay.
    Waits {
        /// The next step makes sense from then on.
        until: LeaderTime,
    },
    /// An operator has closed the account, so the step changed no row.
    Banned,
    /// The account is gone.
    Gone,
    /// No deletion is under way for this account. The entry came twice, or from an older leader.
    NotUnderWay,
}

/// Begins the deletion that `due` orders. `now` is the time of the entry.
///
/// It writes the line of the journal and the first [`Erasing`]. From then on the account is closed.
///
/// # Errors
///
/// [`NotBegun`].
pub fn begin<S: Store>(
    store: &mut S,
    due: &DueOrder,
    now: LeaderTime,
) -> Result<Erasing, NotBegun<S::Fault>> {
    let account = due.account();
    if due.since() > now {
        return Err(NotBegun::TooEarly);
    }
    if store.erasing(&account).map_err(NotBegun::Store)?.is_some() {
        return Err(NotBegun::UnderWay);
    }
    let paper = match store.account(&account, now).map_err(NotBegun::Store)? {
        AccountNow::Missing => return Err(NotBegun::NoAccount),
        AccountNow::There { is, paper } => match is {
            AccountIs::InUse => return Err(NotBegun::InUse),
            AccountIs::Banned => return Err(NotBegun::Banned),
            AccountIs::Deleting => paper,
        },
    };
    let before = store.line(&account).map_err(NotBegun::Store)?;
    let line = with_paper(account, before, paper, now);
    starts(store, &line).map_err(NotBegun::Store)
}

/// Why a deletion does not begin once more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotAgain<F> {
    /// The journal has no line for the account, or one with another day. An account that was never erased goes by its own order only.
    #[error("the journal does not say that this account was erased from that day on")]
    NotErased,
    /// It is under way.
    #[error("the deletion is under way")]
    UnderWay,
    /// The account is gone.
    #[error("there is no such account")]
    Gone,
    /// An operator has closed the account in the restored copy. While that holds, all of it stays.
    #[error("the account is closed by an operator, so it stays")]
    Banned,
    /// The registry failed.
    #[error("the registry: {0}")]
    Store(#[source] F),
}

/// Begins the deletion of an account once more that came back with a restored copy, `Standing::SetAside` in the journal's words. `day` is
/// the day in its line.
///
/// Whoever calls it has checked that the operator signed this account and this day. It needs no [`DueOrder`]: the first deletion had one, and
/// the line is what is left of it. In the restored copy the order can be missing, because it came later than the copy.
///
/// Example: the servers were set back to Monday, and Anna's order counted on Tuesday. She does not have to ask for it a second time, and
/// nobody asks her devices, which have thrown everything away.
///
/// # Errors
///
/// [`NotAgain`].
pub fn begin_again<S: Store>(
    store: &mut S,
    account: AccountId,
    day: DayStart,
    now: LeaderTime,
) -> Result<Erasing, NotAgain<S::Fault>> {
    let line = store
        .line(&account)
        .map_err(NotAgain::Store)?
        .filter(|line| line.day == day)
        .ok_or(NotAgain::NotErased)?;
    if store.erasing(&account).map_err(NotAgain::Store)?.is_some() {
        return Err(NotAgain::UnderWay);
    }
    let paper = match store.account(&account, now).map_err(NotAgain::Store)? {
        AccountNow::Missing => return Err(NotAgain::Gone),
        AccountNow::There { is, paper } => match is {
            AccountIs::Banned => return Err(NotAgain::Banned),
            AccountIs::InUse | AccountIs::Deleting => paper,
        },
    };
    let line = with_paper(account, Some(line), paper, now);
    starts(store, &line).map_err(NotAgain::Store)
}

/// Writes the line and the first step.
fn starts<S: Store>(store: &mut S, line: &Erased) -> Result<Erasing, S::Fault> {
    store.write_line(line)?;
    let erasing = Erasing {
        account: line.account,
        stage: Stage::Once(OncePart::FIRST),
    };
    store.write_erasing(&erasing)?;
    Ok(erasing)
}

/// Goes on with a deletion. `now` is the time of the entry.
///
/// # Errors
///
/// [`EraseFault`].
pub fn go_on<S: Store>(
    store: &mut S,
    account: &AccountId,
    now: LeaderTime,
    rows: Rows,
) -> Result<Went, EraseFault<S::Fault>> {
    let Some(mut erasing) = store.erasing(account)? else {
        return Ok(Went::NotUnderWay);
    };
    match store.account(account, now)? {
        AccountNow::There { is, .. } => match is {
            AccountIs::Banned => return Ok(Went::Banned),
            // The end of a ban may have left another word in the row. The order still counts, and a part of the account is gone.
            AccountIs::InUse | AccountIs::Deleting => {}
        },
        AccountNow::Missing => {}
    }
    let mut left = rows.0.get();
    loop {
        if left == 0 {
            store.write_erasing(&erasing)?;
            return Ok(Went::More);
        }
        // Looking costs something too, so a step ends in any case.
        let most = left;
        left -= 1;
        erasing.stage = match erasing.stage {
            Stage::Once(part) => {
                let (rows, gone) = take(store, account, Part::Once(part), most)?;
                left = left.saturating_sub(rows);
                match (gone, part.next()) {
                    (Left::Some, _) => Stage::Once(part),
                    (Left::None, Some(next)) => Stage::Once(next),
                    (Left::None, None) => Stage::NextSpace { after: None },
                }
            }
            Stage::NextSpace { after } => next_space(store, account, after, now)?,
            Stage::Looks {
                space,
                from,
                locked,
            } => {
                let (read, stage) = look(store, account, space, from, locked, now, most)?;
                left = left.saturating_sub(read);
                stage
            }
            Stage::Goes { space, part } => {
                let (rows, gone) = take(store, account, Part::OfSpace(space, part), most)?;
                left = left.saturating_sub(rows);
                match (gone, part.next()) {
                    (Left::Some, _) => Stage::Goes { space, part },
                    (Left::None, Some(part)) => Stage::Goes { space, part },
                    (Left::None, None) => Stage::NextSpace { after: Some(space) },
                }
            }
            Stage::Waits { until } if until > now => {
                store.write_erasing(&erasing)?;
                return Ok(Went::Waits { until });
            }
            Stage::Waits { .. } => Stage::NextSpace { after: None },
            Stage::Last(part) => {
                if part == LastPart::Account {
                    last_line(store, account, now)?;
                }
                let (rows, gone) = take(store, account, Part::Last(part), most)?;
                left = left.saturating_sub(rows);
                match (gone, part.next()) {
                    (Left::Some, _) => Stage::Last(part),
                    (Left::None, Some(next)) => Stage::Last(next),
                    (Left::None, None) => {
                        store.erasing_is_over(account)?;
                        return Ok(Went::Gone);
                    }
                }
            }
        };
    }
}

fn take<S: Store>(
    store: &mut S,
    account: &AccountId,
    part: Part,
    most: u32,
) -> Result<(u32, Left), EraseFault<S::Fault>> {
    let took = store.take(account, part, most)?;
    match took.left {
        Left::Some if took.rows == 0 => Err(EraseFault::Stuck(part)),
        Left::Some | Left::None => Ok((took.rows, took.left)),
    }
}

/// The first space behind `after` that has to be looked at now. When there is none, the spaces that stay decide.
fn next_space<S: Store>(
    store: &S,
    account: &AccountId,
    after: Option<SpaceId>,
    now: LeaderTime,
) -> Result<Stage, EraseFault<S::Fault>> {
    let Some(space) = store.space_after(account, after.as_ref())? else {
        return Ok(match store.next_look(account)? {
            Some(until) => Stage::Waits { until },
            None => Stage::Last(LastPart::FIRST),
        });
    };
    let stays = store
        .kept(account, &space)?
        .is_some_and(|kept| kept.look_again > now);
    Ok(if stays {
        Stage::NextSpace { after: Some(space) }
    } else {
        Stage::Looks {
            space,
            from: None,
            locked: None,
        }
    })
}

/// Reads one page of a space, and at its end says whether the space stays. It gives the number of rows that it read.
fn look<S: Store>(
    store: &mut S,
    account: &AccountId,
    space: SpaceId,
    from: Option<Mark>,
    locked: Option<LeaderTime>,
    now: LeaderTime,
    most: u32,
) -> Result<(u32, Stage), EraseFault<S::Fault>> {
    // A hold is asked at the start, because it saves the reading, and at the end, because somebody may have ordered one in the meantime.
    if from.is_none() {
        if let Some(stage) = held(store, account, space, now)? {
            return Ok((0, stage));
        }
    }
    let page = store.locks(account, &space, from.as_ref(), most)?;
    let locked = latest(locked, &page.locks, now);
    let stage = match page.next {
        Next::From(mark) if page.read == 0 || from.as_ref() == Some(&mark) => {
            return Err(EraseFault::Circles(space));
        }
        Next::From(mark) => Stage::Looks {
            space,
            from: Some(mark),
            locked,
        },
        Next::End => match (held(store, account, space, now)?, locked) {
            (Some(stage), _) => stage,
            (None, Some(until)) => {
                store.keep(account, &Kept::by_lock(space, until))?;
                Stage::NextSpace { after: Some(space) }
            }
            (None, None) => {
                store.keep_no_more(account, &space)?;
                Stage::Goes {
                    space,
                    part: SpacePart::FIRST,
                }
            }
        },
    };
    Ok((page.read, stage))
}

/// Keeps a space on which a hold lies.
fn held<S: Store>(
    store: &mut S,
    account: &AccountId,
    space: SpaceId,
    now: LeaderTime,
) -> Result<Option<Stage>, EraseFault<S::Fault>> {
    match store.hold(account, &space)? {
        Hold::None => Ok(None),
        Hold::Stands => {
            store.keep(account, &Kept::by_hold(space, now))?;
            Ok(Some(Stage::NextSpace { after: Some(space) }))
        }
    }
}

/// Writes the line once more before the row of the account goes. While a space had to stay, for months maybe, newer papers about the payment
/// came in, and their version goes with the row.
fn last_line<S: Store>(
    store: &mut S,
    account: &AccountId,
    now: LeaderTime,
) -> Result<(), EraseFault<S::Fault>> {
    let before = store.line(account)?.ok_or(EraseFault::NoLine)?;
    match store.account(account, now)? {
        AccountNow::There { paper, .. } => {
            store.write_line(&with_paper(*account, Some(before), paper, now))?;
            Ok(())
        }
        // The row went with the step before, and its line was written then.
        AccountNow::Missing => Ok(()),
    }
}

/// The line with the higher of both versions. A deletion that began earlier keeps its day.
fn with_paper(
    account: AccountId,
    before: Option<Erased>,
    paper: EntitlementVersion,
    now: LeaderTime,
) -> Erased {
    match before {
        Some(line) => Erased {
            paper: line.paper.max(paper),
            ..line
        },
        None => Erased {
            account,
            paper,
            day: DayStart::of(now),
        },
    }
}

#[cfg(test)]
#[path = "steps_test.rs"]
mod tests;
