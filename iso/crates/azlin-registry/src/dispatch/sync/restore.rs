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

use azlin_chain::{
    verify_record, RestoreNotice, RestoreRecord, RestoreRefusal, RestoreTrust, Restores,
    VerifiedRestore,
};
use azlin_cluster_map::keys::{key_trust, MapTrust, RestoreSigRefusal};
use azlin_cluster_map::names::MapKeyId;
use azlin_content::PackId;
use azlin_regbase::{AccountId, Again, LeaderTime, ObjectName, SpaceId};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_space_log::{EntryRef, UpTo};
use azlin_wire::head::Header;
use azlin_wire::ids::HeadNumber;
use azlin_wire::limits::RESTORE_SIGNERS_MOST;
use azlin_wire::values::{Amount, List, Switch};
use azlin_wire::verbs as wire;
use azlin_wire::verbs::Restoring;

use super::heads::{head_is, head_row, locked_by_the_rule, put_head, NextHead};
use super::objects::show;
use super::refused::NoSync;
use super::step::{Step, Stop, Thing, OTHER_ROW};
use super::{FilesAreBack, RestoreAsOf};
use crate::dispatch::spaces::heads as moves;
use crate::error::{ApplyError, Invariant, StoreError};
use crate::store::{Change, RegistryRead};
use crate::sync_rows::{
    each_sync_row, ByHead, FilesBack, GoOn, Gone, HeadPlace, HeadRow, HeadWriter, NewestRestores,
    ObjectRow, ObjectSeen, RestoreRow, SignedRow, SyncFact, SyncPart, SyncRow, SyncRowKey, CLUSTER,
};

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
) -> Result<wire::Restored, Stop> {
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
            Restoring::SignAgain => Ok(wire::Restored::Signed { again }),
            Restoring::SetBack { .. } => {
                match restore_row(step, number)?.and_then(|row| row.head) {
                    Some(at) => Ok(was_set_back(Again::Already, at)),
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

    let then = objects_at(step, from)?;
    if then.gone > 0 && without_the_gone == Switch::Off {
        return Ok(wire::Restored::Missing {
            count: Amount::of(then.gone),
        });
    }
    let locked = locked_by_the_rule(step.space.new_objects, step.now);
    let place = put_head(
        step,
        sync,
        NextHead {
            writer: HeadWriter::Operator,
            restored: Some(from),
            restores: number,
            locked,
            key_epoch: old.key_epoch,
            value: old.value,
        },
    )?;
    for thing in then.again {
        needed_again(step, thing);
    }
    for row in then.free {
        free(step, row, place);
    }
    // The entries behind this one are no part of the log any more, and the next ones get their numbers again.
    let (account, space) = (step.account.account, step.space.space);
    let end = UpTo::Entry(entry.point);
    let forgotten = moves::set_back(&step.rows, account, space, &end)?;
    step.change(&forgotten);
    keep(step, asked, place)?;
    Ok(was_set_back(Again::Now, place))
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

/// What a former head means for the objects of the space.
struct Then {
    /// It needed these, and they are here.
    again: Vec<Thing>,
    /// It did not need these yet.
    free: Vec<ObjectRow>,
    /// It needed so many that nobody can bring back.
    gone: u64,
}

/// Looks at every object of the space that a head ever named. It is the one order whose work grows with the space, and only the operator gives it.
fn objects_at<V: RegistryRead>(step: &Step<'_, V>, from: HeadNumber) -> Result<Then, StoreError> {
    let mut then = Then {
        again: Vec::new(),
        free: Vec::new(),
        gone: 0,
    };
    let mut rows = Vec::new();
    each_object_row(step, |row| rows.push(row))?;
    for row in rows {
        let needed = match row.by_head {
            ByHead::Never => continue,
            ByHead::Needs { since } if since > from => {
                then.free.push(row);
                continue;
            }
            ByHead::Needs { .. } => true,
            ByHead::Freed { since, by, .. } => since <= from && from < by,
        };
        if !needed {
            continue;
        }
        let thing = step.thing(&row.object.name)?;
        match thing.filter(|thing| thing.fact.hash == row.object.hash) {
            None => then.gone = then.gone.saturating_add(1),
            // Somebody ordered to erase it. Setting the files back does not take that order back.
            Some(thing) if matches!(thing.row.gone, Gone::Erasing { .. }) => {
                then.gone = then.gone.saturating_add(1);
            }
            Some(thing) => then.again.push(thing),
        }
    }
    Ok(then)
}

/// The rows of all objects of the space, in the order of their names.
fn each_object_row<V: RegistryRead>(
    step: &Step<'_, V>,
    mut each: impl FnMut(ObjectRow),
) -> Result<(), StoreError> {
    let space = step.space.space;
    let first = ObjectName::Pack {
        id: PackId::from_bytes([0; 16]),
    };
    let from = SyncRowKey::Of(space, SyncPart::Object(first));
    each_sync_row(&step.rows, &step.account.account, from, |row| {
        let SyncFact::Object(of, row) = row.fact else {
            return Ok(GoOn::Enough);
        };
        if of != space {
            return Ok(GoOn::Enough);
        }
        each(row);
        Ok::<GoOn, StoreError>(GoOn::Yes)
    })
}

fn needed_again<V: RegistryRead>(step: &mut Step<'_, V>, thing: Thing) {
    let since = match thing.row.by_head {
        ByHead::Needs { since } | ByHead::Freed { since, .. } => since,
        ByHead::Never => return,
    };
    let hidden = matches!(thing.fact.seen, ObjectSeen::Hidden { .. });
    let row = ObjectRow {
        by_head: ByHead::Needs { since },
        ..thing.row
    };
    if hidden {
        show(step, Thing { row, ..thing });
    } else {
        step.put_object(row);
    }
}

fn free<V: RegistryRead>(step: &mut Step<'_, V>, row: ObjectRow, by: HeadPlace) {
    if let ByHead::Needs { since } = row.by_head {
        let by_head = ByHead::Freed {
            since,
            by: by.number,
            time: by.time,
        };
        step.put_object(ObjectRow { by_head, ..row });
    }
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
