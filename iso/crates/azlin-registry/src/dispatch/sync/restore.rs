//! The operator sets the files of a space back to those of a former head.
//!
//! Example: somebody overwrote all files of a space on Friday, and nobody there has a device any more that could write a new head. The operator
//! signs a record, "the log of this space ends with the entry of Thursday", with the key that signs the map of the cluster. Every device asks for
//! this record before it takes the older state.
//!
//! ```text
//!  head 7 (Thursday)  head 8, 9 (Friday)  ->  head 10 = the value of head 7, made by the operator
//!    what 7 needed and 9 did not   -> needed again, and what was deleted of it comes back
//!    what only 8 and 9 needed      -> free
//! ```
//!
//! A restore of the whole storage out of a copy is [`crate::restore`]. Both kinds leave their signed records here, and [`restores`] reads them for
//! whoever judges the signed lists.
//!
//! Every server of the group checks the signature itself, with the keys of the map in its own registry ([`MapKeys`]). So a leader that somebody has
//! taken over cannot set anybody's files back.
//!
//! No head is taken away: 8 and 9 stay in the history. Objects of the older state can be gone for good. Then only their number is told, and the
//! operator says whether he wants the rest.
//!
//! **In steps.** A space can have a million objects, and one order looks at 500 of them ([`Went::GoesOn`]). The server sends the same order again until
//! the last one is done:
//!
//! ```text
//!  1. count what cannot come back      nothing has changed yet, so the operator can still say no
//!  2. write into the row of each object what it is afterwards ([`Prepared`]), and show again what was deleted
//!  3. the new head and the record of the restore: from here on each row means what was prepared in it
//! ```
//!
//! Everybody sees the old state until the third part, which is one order. While the steps go on nobody writes a new head. A server that stops in the
//! middle leaves the old state: a minute later there are new heads again, and an hour later the regular work takes back what was prepared.

use azlin_chain::{
    verify_record, RestoreNotice, RestoreRecord, RestoreRefusal, RestoreTrust, Restores,
    VerifiedRestore,
};
use azlin_cluster_map::keys::{key_trust, MapTrust, RestoreSigRefusal};
use azlin_cluster_map::names::MapKeyId;
use azlin_content::PackId;
use azlin_regbase::{AccountId, Again, LeaderTime, ObjectName, SpaceId};
use azlin_seams::{Hash48, RestoreEpoch, Span};
use azlin_space_log::{EntryRef, UpTo};
use azlin_wire::head::Header;
use azlin_wire::ids::HeadNumber;
use azlin_wire::limits::RESTORE_SIGNERS_MOST;
use azlin_wire::values::{Amount, List, Switch};
use azlin_wire::verbs as wire;
use azlin_wire::verbs::Restoring;

use super::heads::{head_is, head_row, locked_by_the_rule, put_head, Made, NextHead};
use super::objects::{needed_by, show};
use super::refused::NoSync;
use super::step::{after, restored, Step, Stop, Thing, OTHER_ROW};
use super::{FilesAreBack, RestoreAsOf};
use crate::dispatch::spaces::heads as moves;
use crate::error::{ApplyError, Invariant, StoreError};
use crate::restore::numbers::NUMBER_MOST;
use crate::store::{Change, RegistryRead};
use crate::sync_rows::{
    each_sync_row, ByHead, FilesBack, GoOn, Gone, HeadPlace, HeadRow, HeadWriter, NewestRestores,
    ObjectMove, ObjectRow, ObjectSeen, Prepared, RestoreRow, SetsBackRow, SettingBack, SignedRow,
    SyncFact, SyncPart, SyncRow, SyncRowKey, Then, CLUSTER,
};

/// How many objects one order looks at. Each of them is one small row, so an order stays far below a second.
pub(super) const AT_ONCE: usize = 500;

/// What became of an order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Went {
    Done(wire::Restored),
    /// There are more objects. Until the last one the old state counts.
    GoesOn,
}

/// The keys that sign the map, as they are at one moment. The operator signs a restore with one of them.
///
/// Caller: the order that sets the files of a space back; the server that brings it, before it bothers the group.
pub struct MapKeys {
    keys: MapTrust,
    now: i64,
}

/// Why the record of a restore does not count.
#[derive(Debug, thiserror::Error)]
pub enum NotByTheOperator {
    #[error("nobody has signed it")]
    Unsigned,
    #[error("one of its signatures does not count: {0}")]
    Signature(#[from] RestoreSigRefusal),
    #[error("its rows: {0}")]
    Rows(RestoreRefusal),
}

impl MapKeys {
    #[must_use]
    pub fn new(keys: MapTrust, now: LeaderTime) -> MapKeys {
        // Far in the future only the newest key counts.
        let now = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
        MapKeys { keys, now }
    }

    /// The keys that the group took with its maps, each with the word of the root key. A registry that has taken no map believes nobody.
    ///
    /// # Errors
    ///
    /// The rows cannot be read.
    pub fn read(
        rows: &(impl RegistryRead + ?Sized),
        now: LeaderTime,
    ) -> Result<MapKeys, StoreError> {
        let keys = key_trust(rows.issuer()?.as_ref(), &rows.map_keys()?, &[]);
        Ok(MapKeys::new(keys, now))
    }

    /// The record, when the operator has signed it and each row that it shows stands in the signed tree.
    ///
    /// Every signature has to count, and not only one of them: the record is kept with all of them, and each device takes the first one that it can
    /// check.
    ///
    /// # Errors
    ///
    /// [`NotByTheOperator`].
    pub fn check(&self, record: &wire::SignedRestore) -> Result<VerifiedRestore, NotByTheOperator> {
        let notice = RestoreNotice::from(record.clone());
        if notice.record.signatures.is_empty() {
            return Err(NotByTheOperator::Unsigned);
        }
        let bytes = notice.record.signed_bytes();
        for by in &notice.record.signatures {
            let key = MapKeyId::from_bytes(*by.key.as_bytes());
            self.keys.check_restore(&key, &bytes, &by.sig, self.now)?;
        }
        verify_record(&notice, &CountedAlready).map_err(NotByTheOperator::Rows)
    }

    /// Whether the key with this name signs now.
    fn count(&self, name: &Hash48) -> bool {
        let pins = self.keys.trusted().iter();
        let named = pins.filter(|pin| pin.key.map_key_id().bytes() == name.as_bytes());
        named
            .into_iter()
            .any(|pin| self.keys.accepts(pin.gen, self.now))
    }
}

pub(super) fn set_back<V: RegistryRead>(
    step: &mut Step<'_, V>,
    asked: &RestoreAsOf,
) -> Result<Went, Stop> {
    let number = asked.record.number;
    let keys = MapKeys::read(&step.rows, step.now)?;
    if keys.check(&asked.record).is_err() {
        return Err(NoSync::BadRestore.into());
    }
    let newest = newest(&step.rows)?;
    if let Some(kept) = signed(&step.rows, number)? {
        if !kept.says_the_same(&asked.record) {
            return Err(NoSync::OtherRestore { newest }.into());
        }
        let again = sign(step, kept, asked, &keys)?;
        return match asked.ask.what {
            Restoring::SignAgain => Ok(Went::Done(wire::Restored::Signed { again })),
            Restoring::SetBack { .. } => {
                match restore_row(step, number)?.and_then(|row| row.head) {
                    Some(at) => Ok(Went::Done(was_set_back(Again::Already, at))),
                    // the record is about another space
                    None => Err(NoSync::BadRestore.into()),
                }
            }
        };
    }
    let (now, hash, from, without_the_gone) = match asked.ask.what {
        Restoring::SignAgain => return Err(NoSync::NoSuchRestore.into()),
        Restoring::SetBack {
            now,
            hash,
            from,
            without_the_gone,
        } => (now, hash, from, without_the_gone),
    };
    // Somebody who signs a time in milliseconds would leave no number for the next restore, and none for the records of a log.
    if number > NUMBER_MOST {
        return Err(NoSync::BadRestore.into());
    }
    // The number is the time in seconds, or one more than the last one. So there are gaps.
    if number <= newest {
        return Err(NoSync::OtherRestore { newest }.into());
    }
    let sync = step.sync()?;
    let is_newest = sync
        .heads
        .is_some_and(|kept| kept.newest.number == now && kept.newest.hash == hash);
    if !is_newest {
        return Err(NoSync::OtherHead(head_is(step, &sync)?).into());
    }
    let old = head_row(step, from)?.ok_or(NoSync::NoSuchHead)?;
    let entry = EntryRef::from_head_value(&old.value).map_err(|_| NoSync::BadRestore)?;
    let named = asked
        .ask
        .entry(&asked.record)
        .map_err(|_| NoSync::BadRestore)?;
    let same = entry.number().get() == named.number.get() && entry.hash() == named.hash;
    if !(same && stands_in(step, &old, named.before)?) {
        return Err(NoSync::BadRestore.into());
    }

    let begun = sets_back(step)?;
    let work = match &begun {
        Some(row) if (row.number, row.now, row.from) == (number, now, from) => SetsBackRow {
            time: step.now,
            ..row.clone()
        },
        Some(row) => {
            quiet(row, step.now)?;
            begins(number, now, from, step.now)
        }
        None => begins(number, now, from, step.now),
    };
    let prepared = match look(step, work, without_the_gone)? {
        Looked::More(work) => {
            step.put(SyncFact::SetsBack(step.space.space, work));
            return Ok(Went::GoesOn);
        }
        Looked::Missing { count } => {
            if begun.is_some() {
                step.drop_row(SyncPart::SetsBack);
            }
            let count = Amount::of(count);
            return Ok(Went::Done(wire::Restored::Missing { count }));
        }
        Looked::All { prepared } => prepared,
    };
    let locked = locked_by_the_rule(step.space.new_objects, step.now);
    let place = put_head(
        step,
        sync,
        NextHead {
            writer: HeadWriter::Operator,
            made: Made::Of {
                head: from,
                before: old.before,
            },
            restores: number,
            locked,
            key_epoch: old.key_epoch,
            value: old.value,
        },
    )?;
    // The entries behind this one are no part of the log any more, and the next ones get their numbers again.
    let (account, space) = (step.account.account, step.space.space);
    let end = UpTo::Entry(entry.point);
    let forgotten = moves::set_back(&step.rows, account, space, &end)?;
    step.change(&forgotten);
    keep(step, asked, place)?;
    // From here on every row means what was prepared in it. Those of this order get it written down at once, the others by the regular work.
    for name in prepared {
        if let Some(row) = step.object_row(&name)? {
            step.put_object(row);
        }
    }
    if begun.is_some() {
        step.drop_row(SyncPart::SetsBack);
    }
    Ok(Went::Done(was_set_back(Again::Now, place)))
}

/// All files of the space are back that the copy has. From now on an object that is not there is gone. A second order like this changes nothing.
pub(super) fn files_are_back<V: RegistryRead>(
    step: &mut Step<'_, V>,
    said: &FilesAreBack,
) -> Result<(), Stop> {
    let row = restore_row(step, said.restore)?.ok_or(NoSync::NoSuchRestore)?;
    match row.files {
        FilesBack::All => {}
        FilesBack::OnTheWay => {
            let files = FilesBack::All;
            step.put(SyncFact::Restore(said.space, RestoreRow { files, ..row }));
        }
    }
    Ok(())
}

const fn was_set_back(again: Again, at: HeadPlace) -> wire::Restored {
    wire::Restored::SetBack {
        again,
        number: at.number,
        hash: at.hash,
        time: at.time,
    }
}

/// Whether the entry of this head stands in the history of the restore that the record names. A head that a restore made has the entry of an
/// older one, so the older one says it.
fn stands_in<V: RegistryRead>(
    step: &Step<'_, V>,
    row: &HeadRow,
    before: RestoreEpoch,
) -> Result<bool, StoreError> {
    let mut restores = row.restores;
    let mut from = row.restored;
    while let Some(older) = from {
        // each one names a lower number, so this ends
        let Some(older) = head_row(step, older)? else {
            // It is no longer kept. The devices compare the number with the entry itself.
            return Ok(true);
        };
        restores = older.restores;
        from = older.restored;
    }
    Ok(restores == before)
}

// ---- the steps ----

/// How far the servers are with setting back this space.
fn sets_back<V: RegistryRead>(step: &Step<'_, V>) -> Result<Option<SetsBackRow>, StoreError> {
    match step.row(SyncPart::SetsBack)? {
        None => Ok(None),
        Some(SyncFact::SetsBack(_, row)) => Ok(Some(row)),
        Some(_) => Err(OTHER_ROW),
    }
}

/// Refuses a new head while the files of the space are being set back. The restore begins with the head that is the newest one, so each new head would
/// make it begin again.
pub(super) fn being_set_back<V: RegistryRead>(step: &Step<'_, V>) -> Result<(), Stop> {
    match sets_back(step)? {
        Some(row) => Ok(quiet(&row, step.now)?),
        None => Ok(()),
    }
}

fn quiet(row: &SetsBackRow, now: LeaderTime) -> Result<(), NoSync> {
    let wait = row.quiet_until().as_secs().saturating_sub(now.as_secs());
    if wait == 0 {
        return Ok(());
    }
    let wait = Span::secs(wait);
    Err(NoSync::BeingSetBack { wait })
}

/// Whether the restore with this number is still at work here.
pub(super) fn goes_on<V: RegistryRead>(
    step: &Step<'_, V>,
    number: RestoreEpoch,
) -> Result<bool, StoreError> {
    let row = sets_back(step)?;
    Ok(row.is_some_and(|row| row.number == number && row.given_up() > step.now))
}

const fn begins(
    number: RestoreEpoch,
    now: HeadNumber,
    from: HeadNumber,
    time: LeaderTime,
) -> SetsBackRow {
    SetsBackRow {
        number,
        now,
        from,
        part: SettingBack::Counts,
        after: None,
        gone: 0,
        time,
    }
}

/// How far one order came.
enum Looked {
    /// This is where the next order goes on.
    More(SetsBackRow),
    /// So many objects cannot come back, and the operator has not said that he wants the rest.
    Missing { count: u64 },
    /// Every object is prepared, and these ones in this order.
    All { prepared: Vec<ObjectName> },
}

/// Looks at the next objects of the space.
fn look<V: RegistryRead>(
    step: &mut Step<'_, V>,
    mut work: SetsBackRow,
    without_the_gone: Switch,
) -> Result<Looked, StoreError> {
    let mut left = AT_ONCE;
    let mut prepared = Vec::new();
    loop {
        let (rows, further) = next_objects(step, work.after.as_ref(), left)?;
        left = left.saturating_sub(rows.len());
        if let Some(last) = rows.last() {
            work.after = Some(last.object.name.clone());
        }
        for row in rows {
            let row = restored(&step.rows, &step.account.account, &step.space.space, row)?;
            let meaning = meaning(step, &row, work.from)?;
            if matches!(meaning, Meaning::Gone) {
                work.gone = work.gone.saturating_add(1);
            }
            match work.part {
                SettingBack::Counts => {}
                SettingBack::Prepares => {
                    prepared.push(row.object.name.clone());
                    prepare(step, row, meaning, work.number)?;
                }
            }
        }
        match further {
            Further::More => return Ok(Looked::More(work)),
            Further::Ended => {}
        }
        // An object can go for good while the steps go on, so this is asked after both parts.
        if work.gone > 0 && without_the_gone == Switch::Off {
            return Ok(Looked::Missing { count: work.gone });
        }
        match work.part {
            SettingBack::Prepares => return Ok(Looked::All { prepared }),
            SettingBack::Counts => {
                work = SetsBackRow {
                    part: SettingBack::Prepares,
                    after: None,
                    gone: 0,
                    ..work
                }
            }
        }
    }
}

/// Whether there are objects behind the ones of this order.
enum Further {
    More,
    Ended,
}

/// The rows of the next objects of the space, in the order of their names. They are as they stand there, see [`restored`].
fn next_objects<V: RegistryRead>(
    step: &Step<'_, V>,
    behind: Option<&ObjectName>,
    most: usize,
) -> Result<(Vec<ObjectRow>, Further), StoreError> {
    let space = step.space.space;
    let first = ObjectName::Pack {
        id: PackId::from_bytes([0; 16]),
    };
    let from = behind.cloned().unwrap_or(first);
    let from = SyncRowKey::Of(space, SyncPart::Object(from));
    let mut rows = Vec::new();
    let mut further = Further::Ended;
    each_sync_row(&step.rows, &step.account.account, from, |row| {
        let row = match row.fact {
            SyncFact::Object(of, row) if of == space => row,
            // here begin the other rows of the space
            _ => return Ok(GoOn::Enough),
        };
        if behind == Some(&row.object.name) {
            return Ok(GoOn::Yes);
        }
        if rows.len() >= most {
            further = Further::More;
            return Ok(GoOn::Enough);
        }
        rows.push(row);
        Ok::<GoOn, StoreError>(GoOn::Yes)
    })?;
    Ok((rows, further))
}

/// What a former head means for one object of the space.
enum Meaning {
    /// The row says already what holds afterwards.
    Stays,
    /// The older state needed it, and it is here.
    Needed(Thing),
    /// The older state did not need it yet.
    Free,
    /// The older state needed it, and nobody can bring it back.
    Gone,
}

fn meaning<V: RegistryRead>(
    step: &Step<'_, V>,
    row: &ObjectRow,
    from: HeadNumber,
) -> Result<Meaning, StoreError> {
    let needed_now = match row.by_head {
        ByHead::Never => return Ok(Meaning::Stays),
        ByHead::Needs { since } if since > from => return Ok(Meaning::Free),
        ByHead::Needs { .. } => true,
        ByHead::Freed { since, by, .. } if since <= from && from < by => false,
        ByHead::Freed { .. } => return Ok(Meaning::Stays),
    };
    let thing = step.thing(&row.object.name)?;
    Ok(
        match thing.filter(|thing| thing.fact.hash == row.object.hash) {
            None => Meaning::Gone,
            // Somebody ordered to erase it. Setting the files back does not take that order back.
            Some(thing) if matches!(thing.row.gone, Gone::Erasing { .. }) => Meaning::Gone,
            Some(thing)
                if needed_now && row.prepared.is_none() && thing.fact.seen == ObjectSeen::There =>
            {
                Meaning::Stays
            }
            Some(thing) => Meaning::Needed(thing),
        },
    )
}

/// Writes into the row what the object is after the restore. `row` can still have what an earlier restore prepared that did not go to its end.
fn prepare<V: RegistryRead>(
    step: &mut Step<'_, V>,
    row: ObjectRow,
    meaning: Meaning,
    restore: RestoreEpoch,
) -> Result<(), StoreError> {
    let look = after(step.now, SetsBackRow::GIVEN_UP);
    let prepared = |then, hidden| {
        Some(Prepared {
            restore,
            then,
            hidden,
            look,
        })
    };
    match meaning {
        Meaning::Stays | Meaning::Gone => {
            if row.prepared.is_some() {
                take_back(step, row)?;
            }
        }
        Meaning::Free => {
            let row = match row.prepared {
                Some(_) => take_back(step, row)?,
                None => row,
            };
            step.put_object(ObjectRow {
                prepared: prepared(Then::Free, None),
                ..row
            });
        }
        Meaning::Needed(thing) => match thing.row.gone {
            Gone::Hidden { since, until } => {
                let row = ObjectRow {
                    prepared: prepared(Then::Needed, Some((since, until))),
                    ..thing.row
                };
                show(step, Thing { row, ..thing });
            }
            Gone::No | Gone::Erasing { .. } | Gone::Purged { .. } | Gone::Erased { .. } => {
                // An earlier one can have shown it already.
                let hidden = thing.row.prepared.and_then(|earlier| earlier.hidden);
                step.put_object(ObjectRow {
                    prepared: prepared(Then::Needed, hidden),
                    ..thing.row
                });
            }
        },
    }
    Ok(())
}

/// Takes away what a restore has prepared that did not go to its end. What it had shown again is deleted as before, unless somebody needs it by now.
pub(super) fn take_back<V: RegistryRead>(
    step: &mut Step<'_, V>,
    row: ObjectRow,
) -> Result<ObjectRow, StoreError> {
    let hidden = row.prepared.and_then(|prepared| prepared.hidden);
    let mut row = ObjectRow {
        prepared: None,
        ..row
    };
    if let (Some((since, until)), None) = (hidden, needed_by(&row)) {
        let name = row.object.name.clone();
        let there = step.thing(&name)?.filter(|thing| {
            thing.fact.hash == row.object.hash && thing.fact.seen == ObjectSeen::There
        });
        if let Some(thing) = there {
            step.move_object(&name, thing.fact, ObjectMove::Hide { since });
            row.gone = Gone::Hidden { since, until };
        }
    }
    step.put_object(row.clone());
    Ok(row)
}

// ---- the record itself ----

/// The number of the newest restore that this group has a record of.
///
/// # Errors
///
/// The row cannot be read. That is never "there was none".
pub fn newest(rows: &(impl RegistryRead + ?Sized)) -> Result<RestoreEpoch, StoreError> {
    Ok(newest_ones(rows)?.any)
}

/// The numbers of the newest restores: of the newest one at all, and of the newest one of the whole storage.
///
/// # Errors
///
/// As [`newest`].
pub fn newest_ones(rows: &(impl RegistryRead + ?Sized)) -> Result<NewestRestores, StoreError> {
    let row = rows.sync_row(&CLUSTER, &SyncRowKey::Restores)?;
    match row.map(|row| row.fact) {
        None => Ok(NewestRestores::NONE),
        Some(SyncFact::Restores(newest)) => Ok(newest),
        Some(_) => Err(OTHER_ROW),
    }
}

/// The record of a restore with every signature that it has by now, and without the rows of any space.
fn signed(
    rows: &(impl RegistryRead + ?Sized),
    number: RestoreEpoch,
) -> Result<Option<wire::SignedRestore>, StoreError> {
    let row = rows.sync_row(&CLUSTER, &SyncRowKey::Signed(number))?;
    match row.map(|row| row.fact) {
        None => Ok(None),
        Some(SyncFact::Signed(row)) => read(&row.document).map(Some),
        Some(_) => Err(OTHER_ROW),
    }
}

fn read(document: &[u8]) -> Result<wire::SignedRestore, StoreError> {
    wire::SignedRestore::decode(document)
        .map_err(|_| StoreError::Corrupt("the record of a restore"))
}

fn restore_row<V: RegistryRead>(
    step: &Step<'_, V>,
    number: RestoreEpoch,
) -> Result<Option<RestoreRow>, StoreError> {
    row_of(&step.rows, &step.account.account, &step.space.space, number)
}

/// What the registry knows about one restore in one space. `None`: that restore did not touch the space.
pub(crate) fn row_of(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    number: RestoreEpoch,
) -> Result<Option<RestoreRow>, StoreError> {
    let key = SyncRowKey::Of(*space, SyncPart::Restore(number));
    match rows.sync_row(account, &key)?.map(|row| row.fact) {
        None => Ok(None),
        Some(SyncFact::Restore(_, row)) => Ok(Some(row)),
        Some(_) => Err(OTHER_ROW),
    }
}

/// The record of a restore as a device of the space gets it: the rows about this space, and every signature that came since.
///
/// `None`: no restore with this number touched the space.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: `object_get` for a restore.
pub fn document(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    number: RestoreEpoch,
) -> Result<Option<wire::SignedRestore>, StoreError> {
    let Some(row) = row_of(rows, account, space, number)? else {
        return Ok(None);
    };
    let of_the_space = read(&row.document)?;
    let signed = signed(rows, number)?;
    let signed = signed.ok_or(StoreError::Corrupt("a restore without its signatures"))?;
    Ok(Some(wire::SignedRestore {
        signed: signed.signed,
        ..of_the_space
    }))
}

/// The signed restores by which the member list of a space and the log of its files are judged: those of the space, and those that set back the
/// team logs of `teams`. These are the account that has the space, and the accounts of its guests.
///
/// Example: an entry of the member list says "I had read the team log up to entry 75", and the storage was set back to a copy that ends with
/// entry 45. The log has another entry 75 now. Only the record says that the author had read the first 45, and without it nobody can tell whether a
/// person who writes files could do so at that time.
///
/// Each record counted when it was written into these rows, and it goes on counting after the key that signed it was replaced. Otherwise a new map
/// key would stop every new key of every space until somebody has signed the old records again. A device does not have these rows, so there the
/// newest map decides.
///
/// # Errors
///
/// A row cannot be read, or two records do not fit to each other. That is never "there was no restore".
pub fn restores(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    teams: &[AccountId],
) -> Result<Restores, StoreError> {
    let mut restores = Restores::new();
    let of_the_space = SyncRowKey::Of(*space, SyncPart::Restore(RestoreEpoch::ZERO));
    each_sync_row(rows, account, of_the_space, |row| match row.fact {
        SyncFact::Restore(of, row) if of == *space => {
            take(&mut restores, &row.document).map(|()| GoOn::Yes)
        }
        _ => Ok(GoOn::Enough),
    })?;
    for team in teams {
        take_those_of(&mut restores, rows, team)?;
    }
    Ok(restores)
}

/// The signed restores that set back the team log of an account. See [`restores`].
///
/// # Errors
///
/// A row cannot be read, or two records do not fit to each other.
pub fn of_a_team(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
) -> Result<Restores, StoreError> {
    let mut restores = Restores::new();
    take_those_of(&mut restores, rows, account)?;
    Ok(restores)
}

fn take_those_of(
    restores: &mut Restores,
    rows: &(impl RegistryRead + ?Sized),
    team: &AccountId,
) -> Result<(), StoreError> {
    let from = SyncRowKey::OfTeam(RestoreEpoch::ZERO);
    each_sync_row(rows, team, from, |row| match row.fact {
        SyncFact::OfTeam(row) => take(restores, &row.document).map(|()| GoOn::Yes),
        _ => Ok(GoOn::Enough),
    })
}

fn take(restores: &mut Restores, document: &[u8]) -> Result<(), StoreError> {
    let checked = in_its_tree(&read(document)?);
    let checked =
        checked.map_err(|_| StoreError::Corrupt("a restore whose rows are not in its tree"))?;
    restores
        .add(checked)
        .map_err(|_| StoreError::Corrupt("two restores that do not fit to each other"))
}

/// The record, when each row that it shows stands in the tree whose root the operator signed.
pub(crate) fn in_its_tree(record: &wire::SignedRestore) -> Result<VerifiedRestore, RestoreRefusal> {
    verify_record(&RestoreNotice::from(record.clone()), &CountedAlready)
}

/// Whether the signatures count is decided before, see [`restores`].
struct CountedAlready;

impl RestoreTrust for CountedAlready {
    fn check(&self, _: &RestoreRecord) -> Result<(), RestoreRefusal> {
        Ok(())
    }
}

/// Keeps the record of a new restore.
fn keep<V: RegistryRead>(
    step: &mut Step<'_, V>,
    asked: &RestoreAsOf,
    head: HeadPlace,
) -> Result<(), Stop> {
    let number = asked.record.number;
    let row = RestoreRow {
        number,
        document: written(&asked.record)?,
        head: Some(head),
        files: FilesBack::All,
    };
    step.put(SyncFact::Restore(step.space.space, row));
    let alone = wire::SignedRestore {
        shown: List::new(Vec::new()).ok_or(ApplyError::from(NOT_WRITTEN))?,
        ..asked.record.clone()
    };
    let newest = NewestRestores {
        any: number,
        ..newest_ones(&step.rows)?
    };
    let changes = begun(newest, &alone)?;
    step.change(&changes);
    Ok(())
}

/// The rows of the whole cluster about a new restore: its number, and its record without the rows of any space. Whoever brings the whole storage
/// back from a copy writes them too, and a [`RestoreRow`] for each space.
fn begun(newest: NewestRestores, alone: &wire::SignedRestore) -> Result<[Change; 2], Stop> {
    let of_the_cluster = |fact| {
        Change::PutSyncRow(SyncRow {
            account: CLUSTER,
            fact,
        })
    };
    Ok([
        of_the_cluster(SyncFact::Restores(newest)),
        of_the_cluster(SyncFact::Signed(SignedRow {
            number: alone.number,
            document: written(alone)?,
        })),
    ])
}

const NOT_WRITTEN: Invariant = Invariant::new("a_restore_that_was_read_cannot_be_written");

fn written(record: &wire::SignedRestore) -> Result<Vec<u8>, ApplyError> {
    record.encode().map_err(|_| NOT_WRITTEN.into())
}

/// Adds the signatures that the record does not have yet. When there is no room, those of keys that count no longer go.
fn sign<V: RegistryRead>(
    step: &mut Step<'_, V>,
    kept: wire::SignedRestore,
    asked: &RestoreAsOf,
    keys: &MapKeys,
) -> Result<Again, Stop> {
    let old = kept.signed.as_slice();
    let news = asked.record.signed.as_slice().iter();
    let news: Vec<wire::RestoreSigned> = news
        .filter(|new| !old.iter().any(|old| old.key == new.key))
        .cloned()
        .collect();
    if news.is_empty() {
        return Ok(Again::Already);
    }
    let mut all: Vec<wire::RestoreSigned> = old.iter().cloned().chain(news).collect();
    if all.len() > RESTORE_SIGNERS_MOST as usize {
        all.retain(|one| keys.count(&one.key));
    }
    // More keys than that never sign the map at one time. The newest signatures are the last ones.
    let too_many = all.len().saturating_sub(RESTORE_SIGNERS_MOST as usize);
    all.drain(..too_many);
    let record = wire::SignedRestore {
        signed: List::new(all).ok_or(ApplyError::from(NOT_WRITTEN))?,
        ..kept
    };
    let row = SignedRow {
        number: record.number,
        document: written(&record)?,
    };
    step.change(&[Change::PutSyncRow(SyncRow {
        account: CLUSTER,
        fact: SyncFact::Signed(row),
    })]);
    Ok(Again::Now)
}
