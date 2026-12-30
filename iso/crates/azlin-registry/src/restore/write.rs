//! The rows of a storage that came back from a copy.
//!
//! ```text
//!  in the copy: space 7 has head 9
//!    head 9    -> an old head now, it stays as long as the history of the space
//!    head 10   -> the value of head 9, "made by the operator", with the number of the restore
//!    the space -> newest head 10, newest restore
//!    a row with the signed record and the three rows about space 7: the team log, the member list, the files.
//!              It also says "the files are still on their way"
//!  for account 3: a row with the signed record and the row about its team log
//!  for all: the list of the restores, with this one as the newest. The numbers in all logs begin with its number from now on
//! ```
//!
//! Which objects a space needs is left as it is: the rows about them come out of the same moment as the heads.

use std::collections::{BTreeMap, BTreeSet};

use azlin_chain::{
    ChainId, RestoreNotice, RestoreRecord, RestoreSig, RowName, RowsError, ShownRow,
};
use azlin_regbase::AccountId;
use azlin_wire::head::Header;
use azlin_wire::restore::NotSendable;
use azlin_wire::verbs::SignedRestore;

use super::plan::{newest_head, sync_of, Files, Plan, Planned};
use crate::dispatch::sync::heads::{locked_by_the_rule, stays_until};
use crate::dispatch::sync::step::history_of;
use crate::error::StoreError;
use crate::rows::AccountRow;
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey};
use crate::store::{Change, RegistryRead, RegistryStore};
use crate::sync_rows::{
    FilesBack, HeadPlace, HeadRow, HeadStays, HeadWriter, KeptHeads, NewestRestores, RestoreRow,
    SignedRow, SpaceSync, SyncFact, SyncRow, CLUSTER,
};

/// How many spaces or teams go into one step. Each one has a few rows, and their proofs are in the memory for so long.
const AT_ONCE: usize = 1_000;

/// Why the rows are not written.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotWritten {
    #[error("the registry: {0}")]
    Store(#[from] StoreError),
    #[error("the tree over the rows: {0}")]
    Rows(#[from] RowsError),
    /// For example nobody has signed it.
    #[error("the record cannot be sent to a device: {0}")]
    NotSendable(#[from] NotSendable),
    #[error("the record is longer than a device reads")]
    TooLong,
}

impl Plan {
    /// Writes the restore into `store`, which is the registry of the copy. Whoever calls it has checked the signatures.
    ///
    /// It goes in steps, and the rows for all come last. A store that stopped in between is thrown away and made out of the copy again: a second
    /// try on a store that has some of the rows would take a new head for one of the copy.
    ///
    /// # Errors
    ///
    /// See [`NotWritten`].
    ///
    /// Caller: the server that begins the new storage.
    pub fn write<S: RegistryStore>(
        &self,
        store: &mut S,
        signatures: Vec<RestoreSig>,
    ) -> Result<(), NotWritten> {
        let record = self.signed(signatures);
        for spaces in self.spaces().chunks(AT_ONCE) {
            let shown = self.shown(spaces.iter().flat_map(names))?;
            let mut changes = Vec::new();
            for space in spaces {
                changes.extend(of_a_space(&*store, &record, space, &shown)?);
            }
            store.commit(&changes)?;
        }
        for teams in self.teams().chunks(AT_ONCE) {
            let log = |team: &AccountId| RowName::Chain(ChainId::team_log(*team));
            let shown = self.shown(teams.iter().map(log))?;
            let changes = teams.iter().map(|team| {
                let row = shown.get(&log(team)).ok_or(NO_ROW)?;
                let row = signed(&record, vec![row.clone()])?;
                Ok(put(*team, SyncFact::OfTeam(row)))
            });
            let changes = changes.collect::<Result<Vec<Change>, NotWritten>>()?;
            store.commit(&changes)?;
        }
        store.commit(&of_the_cluster(&record)?)?;
        Ok(())
    }

    /// The rows with these names, each with its proof. One walk over the tree for all of them: a walk for each would take the square of the
    /// time.
    fn shown(
        &self,
        names: impl Iterator<Item = RowName>,
    ) -> Result<BTreeMap<RowName, ShownRow>, RowsError> {
        let wanted: BTreeSet<RowName> = names.collect();
        let shown = self.rows().show(|name| wanted.contains(name))?;
        Ok(shown.into_iter().map(|row| (row.row.name(), row)).collect())
    }
}

const NO_ROW: NotWritten =
    NotWritten::Store(StoreError::Corrupt("a list that is not in its table"));

fn put(account: AccountId, fact: SyncFact) -> Change {
    Change::PutSyncRow(SyncRow { account, fact })
}

/// The three rows that a device of the space reads, in the order in which they stand in the tree.
fn names(space: &Planned) -> [RowName; 3] {
    [
        RowName::Chain(ChainId::team_log(space.account)),
        RowName::Chain(ChainId::space(space.space)),
        RowName::Log(space.space),
    ]
}

fn of_a_space(
    rows: &impl RegistryRead,
    record: &RestoreRecord,
    planned: &Planned,
    shown: &BTreeMap<RowName, ShownRow>,
) -> Result<Vec<Change>, NotWritten> {
    let Planned {
        account,
        space,
        files,
    } = *planned;
    let sync = sync_of(rows, &account, &space)?;
    let put = |fact| put(account, fact);
    let mut changes = Vec::new();
    let sync = match files {
        Files::LeftOut => sync,
        Files::Never => SpaceSync {
            restores: record.epoch,
            ..sync
        },
        Files::Head { from, to } => {
            let kept = sync.heads.filter(|kept| kept.newest.number == from);
            let kept = kept.ok_or(StoreError::Corrupt("a store that is not the copy"))?;
            let old = newest_head(rows, &account, &space, &kept)?;
            let of = space_of(rows, planned)?;
            let place = HeadPlace {
                number: to,
                time: record.at,
                ..old.at
            };
            let new = HeadRow {
                at: place,
                writer: HeadWriter::Operator,
                key_epoch: old.key_epoch,
                restores: record.epoch,
                restored: Some(from),
                before: old.before,
                locked: locked_by_the_rule(of.space.new_objects, record.at),
                stays: HeadStays::Newest,
                value: old.value.clone(),
            };
            let until = stays_until(&old, record.at, history_of(&of.space, &of.account));
            let old = HeadRow {
                stays: HeadStays::Until(until),
                ..old
            };
            changes.push(put(SyncFact::Head(space, old)));
            changes.push(put(SyncFact::Head(space, new)));
            SpaceSync {
                heads: Some(KeptHeads {
                    newest: place,
                    ..kept
                }),
                restores: record.epoch,
                ..sync
            }
        }
    };
    changes.push(put(SyncFact::Now(space, sync)));
    let its_own = names(planned);
    let its_own = its_own.iter().filter_map(|name| shown.get(name));
    changes.push(put(SyncFact::Restore(
        space,
        RestoreRow {
            number: record.epoch,
            document: document(record, its_own.cloned().collect())?,
            head: None,
            // The rows are here with this entry, and the files come one by one. See [`super::coming`].
            files: FilesBack::OnTheWay,
        },
    )));
    Ok(changes)
}

/// The rows that say how long the heads of a space stay.
struct Of {
    account: AccountRow,
    space: azlin_spaces::SpaceRow,
}

fn space_of(rows: &impl RegistryRead, planned: &Planned) -> Result<Of, StoreError> {
    const GONE: StoreError = StoreError::Corrupt("a space of the table that is not there");
    let key = SpaceRowKey::Of(planned.space, SpacePart::Now);
    let row = rows.space_row(&planned.account, &key)?;
    let Some(SpaceFact::Now(space)) = row.map(|row| row.fact) else {
        return Err(GONE);
    };
    Ok(Of {
        account: rows.account(&planned.account)?.ok_or(GONE)?,
        space,
    })
}

/// The number of the newest restore, and its record without the rows of any space.
fn of_the_cluster(record: &RestoreRecord) -> Result<[Change; 2], NotWritten> {
    let signed = SyncFact::Signed(signed(record, Vec::new())?);
    let newest = SyncFact::Restores(NewestRestores {
        any: record.epoch,
        of_storage: record.epoch,
    });
    Ok([put(CLUSTER, signed), put(CLUSTER, newest)])
}

fn signed(record: &RestoreRecord, rows: Vec<ShownRow>) -> Result<SignedRow, NotWritten> {
    Ok(SignedRow {
        number: record.epoch,
        document: document(record, rows)?,
    })
}

fn document(record: &RestoreRecord, rows: Vec<ShownRow>) -> Result<Vec<u8>, NotWritten> {
    let notice = RestoreNotice {
        record: record.clone(),
        rows,
    };
    let sent = SignedRestore::try_from(notice)?;
    sent.encode().map_err(|_| NotWritten::TooLong)
}

#[cfg(test)]
#[path = "write_test.rs"]
mod tests;
