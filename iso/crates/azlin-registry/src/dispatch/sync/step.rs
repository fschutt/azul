//! One order at work: the rows of its space, with what the order has changed so far.
//!
//! Everything is written into an overlay, so the second name of an order sees what the first one did. The caller gets the changes at the end
//! and commits them together, or gets none of them when the order is refused.

use core::cell::Cell;

use azlin_regbase::{AccountId, LeaderTime, Named, ObjectName, SpaceId};
use azlin_seams::Span;
use azlin_spaces::{HistoryDays, SpaceRow};

use super::refused::NoSync;
use crate::account::note;
use crate::apply::{settles_to, Applied, ApplyCtx, Sure};
use crate::check::{rows, NoRow};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::restore::coming::{all_back, ComesBack};
use crate::rows::AccountRow;
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey};
use crate::store::{Change, Overlay, RegistryRead};
/// The time so much later, and never one that no message can carry.
pub(super) use crate::sync_rows::later as after;
use crate::sync_rows::{
    ByHead, Gone, ObjectAt, ObjectChange, ObjectFact, ObjectMove, ObjectRow, ObjectSeen, SpaceSync,
    SyncFact, SyncPart, SyncRow, SyncRowKey, Then,
};

/// For how long a deleted object can come back at least, whatever the space says.
pub(super) const HIDDEN_LEAST: Span = Span::days(14);

/// Why an order ends here.
#[derive(Debug)]
pub(super) enum Stop {
    /// It is refused, and changes nothing.
    No(Box<NoSync>),
    /// The store failed, or the registry contradicts itself. That is no refusal.
    Failed(ApplyError),
}

impl From<NoSync> for Stop {
    fn from(why: NoSync) -> Stop {
        Stop::No(Box::new(why))
    }
}

impl From<StoreError> for Stop {
    fn from(why: StoreError) -> Stop {
        Stop::Failed(why.into())
    }
}

impl From<ApplyError> for Stop {
    fn from(why: ApplyError) -> Stop {
        Stop::Failed(why)
    }
}

/// An object as the tables of the objects have it, with what the registry knows about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Thing {
    pub fact: ObjectFact,
    pub row: ObjectRow,
}

/// One order, or one piece of the regular work.
pub(super) struct Step<'a, V: RegistryRead> {
    pub rows: Overlay<'a, V>,
    pub ctx: ApplyCtx,
    /// The time that is written down.
    pub now: LeaderTime,
    /// The time by which something is over. It is an older one than `now` while the servers do not agree on the time: otherwise a false clock could end
    /// a lock.
    pub settled: LeaderTime,
    pub account: AccountRow,
    pub space: SpaceRow,
    /// Whether an object was asked for that is not here and may still come out of the copy. See [`Step::unless_on_its_way`].
    misses: Misses,
}

/// What a step knows about files that are still on their way.
#[derive(Debug, Default)]
struct Misses {
    /// Whether the space has all its files. `None`: nobody has asked yet, because no object was missing.
    space: Cell<Option<ComesBack>>,
    one: Cell<bool>,
}

impl<'a, V: RegistryRead> Step<'a, V> {
    /// # Errors
    ///
    /// The account does not have this space. That is the same answer as for a space that nobody has.
    pub fn begin(
        view: &'a V,
        ctx: &ApplyCtx,
        account: AccountId,
        space: SpaceId,
    ) -> Result<Step<'a, V>, Stop> {
        let row = space_row(view, &account, &space)?.ok_or(NoSync::NoSpace)?;
        let account = match rows::account(view, &account) {
            Ok(account) => account,
            Err(NoRow::Unreadable(_, why)) => return Err(why.into()),
            Err(NoRow::Missing(_) | NoRow::Old(_) | NoRow::Foreign(_)) => {
                return Err(ApplyError::from(Invariant::new("space_without_its_account")).into())
            }
        };
        let settled = match ctx.sure {
            Sure::Agreed => ctx.now,
            Sure::NotAgreed => settles_to(view, ctx.now)?,
        };
        Ok(Step {
            rows: Overlay::new(view),
            ctx: *ctx,
            now: ctx.now,
            settled,
            account,
            space: row,
            misses: Misses::default(),
        })
    }

    /// The answer of the order, unless it asked for an object that may still come out of the copy.
    ///
    /// Example: the servers burnt down, the rows are back, and the files are written back one by one. Anna deletes a file that comes in an hour.
    /// "It is not there" would be wrong, and the file would be there again tomorrow. So the whole order changes nothing, and her device sends it
    /// again later. This is asked here, once for all orders, whatever they say about an object that they do not find.
    pub fn unless_on_its_way<R>(&self, reply: Result<R, Stop>) -> Result<R, Stop> {
        match reply {
            Err(Stop::Failed(why)) => Err(Stop::Failed(why)),
            Ok(_) | Err(Stop::No(_)) if self.misses.one.get() => Err(NoSync::OnTheWay.into()),
            answer @ (Ok(_) | Err(Stop::No(_))) => answer,
        }
    }

    /// Whether files of the space may still come out of the copy.
    pub fn comes_back(&self) -> Result<ComesBack, StoreError> {
        if let Some(known) = self.misses.space.get() {
            return Ok(known);
        }
        let says = all_back(&self.rows, &self.account.account, &self.space.space)?;
        self.misses.space.set(Some(says));
        Ok(says)
    }

    /// The changes, with the answer.
    ///
    /// # Errors
    ///
    /// How much the account has stored could not be read. Then the order does not happen.
    pub fn end<R>(mut self, reply: R) -> Result<Applied<R>, StoreError> {
        if let Some(account) = self.holds_less()? {
            self.rows.push(&[Change::PutAccount(account)]);
        }
        Ok(Applied {
            changes: self.rows.into_changes(),
            // Who hears of it is read from the changes themselves.
            events: Vec::new(),
            effects: Vec::new(),
            reply,
        })
    }

    /// The row of an account that takes no files, when it holds less after this step. `None`: the row stays as it is.
    ///
    /// Example: nobody has paid for an account with 400 GB, and its owner deletes 100 GB. From this step on it holds 300 GB. With the old number
    /// somebody could fill the 100 GB again with entries and heads ([`crate::account::held`]).
    fn holds_less(&self) -> Result<Option<AccountRow>, StoreError> {
        if self.account.held.is_none() {
            return Ok(None);
        }
        let stored = self.rows.stored(&self.account.account)?;
        let row = note(self.account.clone(), stored);
        Ok((row != self.account).then_some(row))
    }

    // ---- times ----

    /// How long the space keeps what was replaced or deleted. When its own list says nothing about it, the plan of the account counts.
    pub fn history(&self) -> Span {
        history_of(&self.space, &self.account)
    }

    /// Until when something that goes now can come back.
    pub fn comes_back_until(&self) -> LeaderTime {
        after(self.now, self.history().max(HIDDEN_LEAST))
    }

    // ---- rows ----

    pub fn row(&self, part: SyncPart) -> Result<Option<SyncFact>, StoreError> {
        let key = SyncRowKey::Of(self.space.space, part);
        let row = self.rows.sync_row(&self.account.account, &key)?;
        Ok(row.map(|row| row.fact))
    }

    pub fn put(&mut self, fact: SyncFact) {
        let account = self.account.account;
        self.rows
            .push(&[Change::PutSyncRow(SyncRow { account, fact })]);
    }

    pub fn drop_row(&mut self, part: SyncPart) {
        let account = self.account.account;
        let key = SyncRowKey::Of(self.space.space, part);
        self.rows.push(&[Change::DropSyncRow { account, key }]);
    }

    pub fn change(&mut self, changes: &[Change]) {
        self.rows.push(changes);
    }

    /// What holds for the whole space.
    pub fn sync(&self) -> Result<SpaceSync, StoreError> {
        sync_of(&self.rows, &self.account.account, &self.space.space)
    }

    pub fn put_sync(&mut self, sync: SpaceSync) {
        self.put(SyncFact::Now(self.space.space, sync));
    }

    // ---- objects ----

    pub fn at(&self, name: &ObjectName) -> ObjectAt {
        ObjectAt {
            account: self.account.account,
            space: self.space.space,
            name: name.clone(),
        }
    }

    /// The row about an object, also when the object itself is gone.
    pub fn object_row(&self, name: &ObjectName) -> Result<Option<ObjectRow>, StoreError> {
        object_row(&self.rows, &self.at(name))
    }

    /// The object with this name. `None`: nobody can bring one back, or it is still on its way and the order ends with that
    /// ([`Step::unless_on_its_way`]).
    pub fn thing(&self, name: &ObjectName) -> Result<Option<Thing>, StoreError> {
        let found = thing(&self.rows, &self.at(name))?;
        if found.is_none() && self.comes_back()? == ComesBack::StillComing {
            self.misses.one.set(true);
        }
        Ok(found)
    }

    pub fn put_object(&mut self, row: ObjectRow) {
        self.put(SyncFact::Object(self.space.space, row));
    }

    /// Hides, shows or gives up an object. The rows and the tables of the objects change in one step.
    pub fn move_object(&mut self, name: &ObjectName, was: ObjectFact, to: ObjectMove) {
        let change = ObjectChange {
            at: self.at(name),
            was,
            to,
        };
        self.rows.push(&[Change::ChangeObject(change)]);
    }
}

/// The row of a space of this account.
pub(crate) fn space_row(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<Option<SpaceRow>, StoreError> {
    let key = SpaceRowKey::Of(*space, SpacePart::Now);
    match rows.space_row(account, &key)?.map(|row| row.fact) {
        None => Ok(None),
        Some(SpaceFact::Now(row)) => Ok(Some(row)),
        Some(
            SpaceFact::Root(_)
            | SpaceFact::Grant(..)
            | SpaceFact::Key(..)
            | SpaceFact::Took(..)
            | SpaceFact::Moved(..),
        ) => Err(StoreError::Corrupt("the row of a space")),
    }
}

pub(super) fn sync_of(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<SpaceSync, StoreError> {
    let key = SyncRowKey::Of(*space, SyncPart::Now);
    match rows.sync_row(account, &key)?.map(|row| row.fact) {
        None => Ok(SpaceSync::EMPTY),
        Some(SyncFact::Now(_, sync)) => Ok(sync),
        Some(_) => Err(OTHER_ROW),
    }
}

/// A row whose key says something else than the row itself.
pub(super) const OTHER_ROW: StoreError = StoreError::Corrupt("a row about files in another place");

pub(crate) fn object_row(
    rows: &(impl RegistryRead + ?Sized),
    at: &ObjectAt,
) -> Result<Option<ObjectRow>, StoreError> {
    let key = SyncRowKey::Of(at.space, SyncPart::Object(at.name.clone()));
    match rows.sync_row(&at.account, &key)?.map(|row| row.fact) {
        None => Ok(None),
        Some(SyncFact::Object(_, row)) => restored(rows, &at.account, &at.space, row).map(Some),
        Some(_) => Err(OTHER_ROW),
    }
}

/// The row as it is after the restore that was prepared in it. As long as that one is not done, the row is as it was. Whoever reads the row of an object
/// goes this way, so all of them see the same: the state before the last step of the restore, or the one after it.
pub(super) fn restored(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    row: ObjectRow,
) -> Result<ObjectRow, StoreError> {
    let Some(prepared) = row.prepared else {
        return Ok(row);
    };
    let key = SyncRowKey::Of(*space, SyncPart::Restore(prepared.restore));
    let head = match rows.sync_row(account, &key)?.map(|row| row.fact) {
        None => return Ok(row),
        Some(SyncFact::Restore(_, restore)) => restore.head.ok_or(OTHER_ROW)?,
        Some(_) => return Err(OTHER_ROW),
    };
    let by_head = match (prepared.then, row.by_head) {
        (Then::Needed, ByHead::Needs { since } | ByHead::Freed { since, .. }) => {
            ByHead::Needs { since }
        }
        (Then::Free, ByHead::Needs { since }) => ByHead::Freed {
            since,
            by: head.number,
            time: head.time,
        },
        (Then::Needed, ByHead::Never) | (Then::Free, ByHead::Never | ByHead::Freed { .. }) => {
            row.by_head
        }
    };
    Ok(ObjectRow {
        by_head,
        prepared: None,
        ..row
    })
}

/// See [`Step::thing`].
pub(super) fn thing(
    rows: &(impl RegistryRead + ?Sized),
    at: &ObjectAt,
) -> Result<Option<Thing>, StoreError> {
    let Some(fact) = rows.object(at)? else {
        return Ok(None);
    };
    let row = with(object_row(rows, at)?, &at.name, &fact);
    Ok(Some(Thing { fact, row }))
}

/// The row as it fits to the object that is there.
///
/// Example: a pack was erased last year, and somebody puts the same file into the space again. The row still says "erased", and the pack is
/// there. What needs the pack still counts, and that it was erased does not.
pub(super) fn with(row: Option<ObjectRow>, name: &ObjectName, fact: &ObjectFact) -> ObjectRow {
    let new = Named {
        name: name.clone(),
        hash: fact.hash,
    };
    let row = match row {
        Some(row) if row.object == new => row,
        // another object had this name before
        Some(_) | None => ObjectRow::new(new),
    };
    let gone = match (row.gone, fact.seen) {
        (_, ObjectSeen::There) => Gone::No,
        (gone @ (Gone::Hidden { .. } | Gone::Erasing { .. }), ObjectSeen::Hidden { .. }) => gone,
        // Another order hid it, for example the one that takes a file out of a file request.
        (Gone::No | Gone::Purged { .. } | Gone::Erased { .. }, ObjectSeen::Hidden { since }) => {
            Gone::Hidden {
                since,
                until: after(since, HIDDEN_LEAST),
            }
        }
    };
    ObjectRow { gone, ..row }
}

/// See [`Step::history`].
pub(crate) fn history_of(space: &SpaceRow, account: &AccountRow) -> Span {
    let days = |days: HistoryDays| Span::days(u32::from(days.get()));
    match space.history_days {
        Some(own) => days(own),
        None => account
            .retention
            .clamp(days(HistoryDays::LEAST), days(HistoryDays::MOST)),
    }
}
