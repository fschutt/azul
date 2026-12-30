//! The table of a restore: how far every list and every log goes in the copy.
//!
//! The computer of the operator reads it out of the copy, shows it to him and signs its root. The first server of the new storage reads it again
//! out of the same copy and compares. So nobody has to send a table, and a server that has another copy than the operator writes nothing.
//!
//! One bad space does not stop the others. Example: somebody who may write in a space put a head there that names entry 9,000,000 where the space
//! has 12. No device follows that head, before the restore or after it. The table says nothing about the files of this space then, the operator
//! sees it in a list ([`LeftOut`]), and he sets the space back with `restore_as_of` when the storage runs again.

use core::num::NonZeroU64;

use azlin_chain::{
    ChainId, Head, LogEnd, RestoreRecord, RestoreRow, RestoreRows, RestoreSig, RowsError,
};
use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::RestoreEpoch;
use azlin_space_log::{EntryNumber, EntryRef, UpTo};
use azlin_wire::ids::HeadNumber;
use azlin_wire::verbs::{SignedRestore, Survived};

use super::numbers::{self, NUMBER_MOST};
use crate::dispatch::spaces::lists::{list_now, NoMemory};
use crate::dispatch::sync::restore::{document, newest};
use crate::entries::{EntriesLimit, EntryRow, LogOf};
use crate::error::StoreError;
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey};
use crate::store::{PageLimit, RegistryRead};
use crate::sync_rows::{HeadRow, KeptHeads, SpaceSync, SyncFact, SyncPart, SyncRowKey};

/// Why no table can be made. Then nothing is written, and the new storage does not open.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotReadable {
    #[error("the copy cannot be read: {0}")]
    Store(#[from] StoreError),
    /// There is a restore with this number or a later one.
    #[error("the number of a restore has to be higher than {highest}, the newest one in the copy")]
    NumberTaken { highest: RestoreEpoch },
    #[error("the number of a restore is a time before 2106")]
    NumberTooHigh,
    /// A head or a row names an earlier restore, and the copy does not have its signed record. Every device would refuse to go on: it cannot
    /// find out what is left of its own state.
    #[error("the signed record of restore {number} is not in the copy")]
    OlderRecord { number: RestoreEpoch },
    #[error("there is no account in the copy")]
    NoAccount,
    #[error("{0}")]
    Rows(#[from] RowsError),
}

/// What becomes of the files of a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    /// Nobody had written anything yet.
    Never,
    /// The head `from` of the copy gets this new number.
    Head { from: HeadNumber, to: HeadNumber },
    /// The table says nothing about them, see [`LeftOut`].
    LeftOut,
}

/// A space in the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Planned {
    pub account: AccountId,
    pub space: SpaceId,
    pub files: Files,
}

/// Something that the table does not cover. The operator sees it before he signs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeftOut {
    pub account: AccountId,
    pub space: SpaceId,
    pub why: WhyLeftOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WhyLeftOut {
    /// Nothing of the space is in the table, not even its member list.
    #[error("the space is damaged in the copy: {0}")]
    Damaged(&'static str),
    #[error("the newest head of its files is one that no device follows")]
    NoGoodHead,
    #[error("there is no number left for its next head")]
    NoNumber,
    #[error("it has no head, and its member list names one")]
    HeadIsGone,
}

/// The table of a restore, and what is signed about it.
pub struct Plan {
    record: RestoreRecord,
    rows: RestoreRows,
    accounts: u64,
    /// The accounts with a team log.
    teams: Vec<AccountId>,
    spaces: Vec<Planned>,
    left_out: Vec<LeftOut>,
}

impl Plan {
    /// Reads the table out of a copy. `number` comes from [`numbers::next`], and `at` is the time that the record says.
    ///
    /// # Errors
    ///
    /// See [`NotReadable`].
    ///
    /// Caller: `azctl restore`, which shows and signs it; the server that begins the new storage.
    pub fn read(
        copy: &(impl RegistryRead + ?Sized),
        number: RestoreEpoch,
        at: LeaderTime,
    ) -> Result<Plan, NotReadable> {
        if number > NUMBER_MOST {
            return Err(NotReadable::NumberTooHigh);
        }
        let highest = newest(copy)?;
        if number <= highest {
            return Err(NotReadable::NumberTaken { highest });
        }
        if highest > RestoreEpoch::ZERO && super::alone(copy, highest)?.is_none() {
            return Err(NotReadable::OlderRecord { number: highest });
        }
        let mut table = Table {
            before: super::newest_of_storage(copy)?,
            rows: Vec::new(),
            teams: Vec::new(),
            spaces: Vec::new(),
            left_out: Vec::new(),
        };
        let mut accounts = 0u64;
        let mut after: Option<AccountId> = None;
        loop {
            let page = copy.accounts_page(after.as_ref(), PageLimit::MAX)?;
            let Some(last) = page.last().map(|row| row.account) else {
                break;
            };
            for row in &page {
                table.account(copy, &row.account)?;
                accounts = accounts.saturating_add(1);
            }
            after = Some(last);
        }
        if accounts == 0 {
            return Err(NotReadable::NoAccount);
        }
        let Table {
            rows,
            teams,
            spaces,
            left_out,
            ..
        } = table;
        let rows = RestoreRows::new(rows)?;
        Ok(Plan {
            record: rows.record(number, at)?,
            rows,
            accounts,
            teams,
            spaces,
            left_out,
        })
    }

    /// What the operator signs, [`RestoreRecord::signed_bytes`] of it. No signature is in it yet.
    #[must_use]
    pub fn record(&self) -> &RestoreRecord {
        &self.record
    }

    /// The same record with these signatures.
    #[must_use]
    pub fn signed(&self, signatures: Vec<RestoreSig>) -> RestoreRecord {
        RestoreRecord {
            signatures,
            ..self.record.clone()
        }
    }

    /// Whether the operator signed this table: the same number, the same time, the same rows. Who signed is another question.
    #[must_use]
    pub fn agrees(&self, signed: &RestoreRecord) -> bool {
        self.record.signed_bytes() == signed.signed_bytes()
    }

    #[must_use]
    pub fn accounts(&self) -> u64 {
        self.accounts
    }

    /// The spaces in the table, in the order of their accounts.
    #[must_use]
    pub fn spaces(&self) -> &[Planned] {
        &self.spaces
    }

    /// What the operator has to look after himself.
    #[must_use]
    pub fn left_out(&self) -> &[LeftOut] {
        &self.left_out
    }

    pub(super) fn teams(&self) -> &[AccountId] {
        &self.teams
    }

    pub(super) fn rows(&self) -> &RestoreRows {
        &self.rows
    }
}

// ---- reading ----

struct Table {
    /// The newest restore of the whole storage in the copy: every list of people stands in its history.
    before: RestoreEpoch,
    rows: Vec<RestoreRow>,
    teams: Vec<AccountId>,
    spaces: Vec<Planned>,
    left_out: Vec<LeftOut>,
}

/// The files of one space.
struct Found {
    files: Files,
    row: RestoreRow,
}

/// Why a space is not in the table, or why there is no table.
enum Stop {
    LeftOut(WhyLeftOut),
    All(NotReadable),
}

/// Damage in the rows of one space concerns this space. A store that does not answer concerns all.
impl From<StoreError> for Stop {
    fn from(why: StoreError) -> Stop {
        match why {
            StoreError::Corrupt(what) => Stop::LeftOut(WhyLeftOut::Damaged(what)),
            other => Stop::All(other.into()),
        }
    }
}

impl Table {
    fn account(
        &mut self,
        copy: &(impl RegistryRead + ?Sized),
        account: &AccountId,
    ) -> Result<(), NotReadable> {
        if let Some(end) = copy.log_end(account, &LogOf::Team)? {
            let row = self.list(ChainId::team_log(*account), &end);
            self.rows.push(row);
            self.teams.push(*account);
        }
        let mut next = Some(SpaceId::from_bytes([0; 16]));
        while let Some(from) = next {
            let Some(space) = first_space(copy, account, from)? else {
                break;
            };
            self.space(copy, account, space)?;
            next = behind(space);
        }
        Ok(())
    }

    fn space(
        &mut self,
        copy: &(impl RegistryRead + ?Sized),
        account: &AccountId,
        space: SpaceId,
    ) -> Result<(), NotReadable> {
        let (account, mut leave_out) = (*account, None);
        let named = match named(copy, &account, &space) {
            Ok((end, named)) => {
                let row = self.list(ChainId::space(space), &end);
                self.rows.push(row);
                named
            }
            Err(Stop::LeftOut(why)) => {
                self.left_out.push(LeftOut {
                    account,
                    space,
                    why,
                });
                return Ok(());
            }
            Err(Stop::All(why)) => return Err(why),
        };
        let files = match files(copy, &account, &space, named) {
            Ok(Found { files, row }) => {
                self.rows.push(row);
                files
            }
            Err(Stop::LeftOut(why)) => {
                leave_out = Some(why);
                Files::LeftOut
            }
            Err(Stop::All(why)) => return Err(why),
        };
        self.left_out.extend(leave_out.map(|why| LeftOut {
            account,
            space,
            why,
        }));
        self.spaces.push(Planned {
            account,
            space,
            files,
        });
        Ok(())
    }

    /// The row of a list of people.
    fn list(&self, chain: ChainId, end: &EntryRow) -> RestoreRow {
        RestoreRow::Chain {
            head: Head {
                chain,
                seq: end.key.seq,
                hash: end.hash,
            },
            before: self.before,
        }
    }
}

/// The first space of the account from this number on. Its other rows are not read: a space can have thousands.
pub(super) fn first_space(
    copy: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    from: SpaceId,
) -> Result<Option<SpaceId>, StoreError> {
    let from = SpaceRowKey::Of(from, SpacePart::Now);
    let page = copy.space_rows_page(account, &from, EntriesLimit::new(1)?)?;
    Ok(page.first().and_then(|row| row.key().space()))
}

/// The number behind this one. `None`: it is the last one.
pub(super) fn behind(space: SpaceId) -> Option<SpaceId> {
    let number = u128::from_be_bytes(*space.as_bytes());
    let next = number.checked_add(1)?;
    Some(SpaceId::from_bytes(next.to_be_bytes()))
}

/// The newest entry of the member list, and the highest entry of the files that a new key in it names.
fn named(
    copy: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<(EntryRow, Option<EntryNumber>), Stop> {
    const NO_LIST: StoreError = StoreError::Corrupt("a space without its member list");
    let row = copy.space_row(account, &SpaceRowKey::Of(*space, SpacePart::Now))?;
    let Some(SpaceFact::Now(_)) = row.map(|row| row.fact) else {
        return Err(StoreError::Corrupt("rows of a space that is not there").into());
    };
    let list = list_now(copy, &NoMemory, account, space)?.ok_or(NO_LIST)?;
    let log = LogOf::Space(*space);
    let end = copy.log_end(account, &log)?.ok_or(NO_LIST)?;
    let named = list.key_changes().iter().filter_map(|key| match key.after {
        UpTo::Nothing => None,
        UpTo::Entry(point) => Some(point.number),
    });
    Ok((end, named.max()))
}

fn files(
    copy: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    named: Option<EntryNumber>,
) -> Result<Found, Stop> {
    let sync = sync_of(copy, account, space)?;
    let before = sync.restores;
    older_records(copy, account, space, before)?;
    let Some(kept) = sync.heads else {
        if named.is_some() {
            return Err(Stop::LeftOut(WhyLeftOut::HeadIsGone));
        }
        return Ok(Found {
            files: Files::Never,
            row: RestoreRow::Log {
                space: *space,
                end: LogEnd::Empty,
                before,
            },
        });
    };
    let row = newest_head(copy, account, space, &kept)?;
    let entry =
        EntryRef::from_head_value(&row.value).map_err(|_| Stop::LeftOut(WhyLeftOut::NoGoodHead))?;
    let number = kept.newest.number;
    // A device follows a head at its own entry, or above it after a restore.
    let good = match row.restored {
        None => entry.number().get() == number.get(),
        Some(_) => entry.number().get() < number.get(),
    };
    if !good {
        return Err(Stop::LeftOut(WhyLeftOut::NoGoodHead));
    }
    let entry_number =
        NonZeroU64::new(entry.number().get()).ok_or(Stop::LeftOut(WhyLeftOut::NoGoodHead))?;
    let to = numbers::head_after(number, entry.number(), named);
    Ok(Found {
        files: Files::Head {
            from: number,
            to: to.ok_or(Stop::LeftOut(WhyLeftOut::NoNumber))?,
        },
        row: RestoreRow::Log {
            space: *space,
            end: LogEnd::Entry {
                number: entry_number,
                hash: entry.hash(),
            },
            before,
        },
    })
}

/// What holds for the files of a space. No row says that nobody has written yet.
pub(super) fn sync_of(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<SpaceSync, StoreError> {
    let row = rows.sync_row(account, &SyncRowKey::Of(*space, SyncPart::Now))?;
    match row.map(|row| row.fact) {
        None => Ok(SpaceSync::EMPTY),
        Some(SyncFact::Now(_, sync)) => Ok(sync),
        Some(_) => Err(StoreError::Corrupt("another row in the place of a space")),
    }
}

pub(super) fn newest_head(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    kept: &KeptHeads,
) -> Result<HeadRow, StoreError> {
    let key = SyncRowKey::Of(*space, SyncPart::Head(kept.newest.number));
    match rows.sync_row(account, &key)?.map(|row| row.fact) {
        Some(SyncFact::Head(_, row)) => Ok(row),
        Some(_) | None => Err(StoreError::Corrupt("the newest head without its row")),
    }
}

/// Goes back over the restores that touched the files of a space. Each row names the restore before it, and a device walks the same way to find
/// out what is left of its own state. A copy knows every restore in whose history it was made, so a record that is missing means that something
/// is wrong with the copy.
fn older_records(
    copy: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    newest: RestoreEpoch,
) -> Result<(), Stop> {
    let mut number = newest;
    while number > RestoreEpoch::ZERO {
        let missing = || Stop::All(NotReadable::OlderRecord { number });
        super::alone(copy, number)?.ok_or_else(missing)?;
        let paper = document(copy, account, space, number)?.ok_or_else(missing)?;
        let before = log_before(&paper, space).ok_or_else(missing)?;
        if before >= number {
            return Err(StoreError::Corrupt("a restore that names a later one").into());
        }
        number = before;
    }
    Ok(())
}

/// The restore in whose history the files of the space stood when this one came.
fn log_before(paper: &SignedRestore, space: &SpaceId) -> Option<RestoreEpoch> {
    let mut rows = paper.shown.as_slice().iter();
    let row = rows.find(|shown| match &shown.row {
        Survived::SpaceLog { space: of, .. } | Survived::EmptyLog { space: of } => of == space,
        Survived::TeamLog { .. } | Survived::SpaceChain { .. } => false,
    })?;
    Some(row.before)
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod tests;
