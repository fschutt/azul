//! The entries of the signed logs, as the registry keeps them: the team log of an account, and the member list of each of its spaces.
//!
//! They lie in the registry and never on the disks of the servers. Example: two of three servers are away, no file can be written, and
//! Anna's stolen phone has to be taken out. The entry that does it needs only the metadata group, so it counts at once.
//!
//! An entry and the rows that follow from it are one list of [`Change`](crate::store::Change)s, and a store commits a list whole or not
//! at all. So nobody ever reads an entry "Bob is out" beside a row in which Bob is still in.
//!
//! The registry does not read an entry here. What an entry means is said by the library of its log (`libs/teamlog`, `libs/spaces`),
//! the same one that runs on every device.
//!
//! | row | table | key |
//! |---|---|---|
//! | [`EntryRow`] | `reg_log_entry` | account, log, number |
//! | [`LogMark`] | `reg_log_mark` | account, log |

use azlin_keys::ChainSeq;
use azlin_regbase::{AccountId, LeaderTime, Place, SpaceId};
use azlin_seams::{hash48, Hash48, Hash48Writer, RestoreEpoch};

use crate::canon::{Canon, Reader, Writer};
use crate::columns::{Column, ColumnKind, TimeKind};
use crate::error::{CanonError, StoreError};
use crate::store::RegistryRead;

/// The most bytes of one entry with its signatures, its passkeys and its sealed names. The longest one that `libs/wire` reads is
/// shorter (about 750 KiB: sixteen people sign, each with a passkey), and the server that writes entries checks that when it is built.
pub const ENTRY_LENGTH_MOST: usize = 1024 * 1024;

/// The most entries of one page. An entry of a normal day has about 10 KB, the longest one a hundred times that.
pub const ENTRIES_PAGE_MOST: usize = 32;

/// The domain of [`entries_digest`].
const ENTRIES_DOMAIN: &str = "azlin-account-entries-v1";
/// The first byte of a part of [`entries_digest`] that is an entry. Without it an entry could read like the mark of a log.
const AN_ENTRY: u8 = 1;
/// The first byte of a part that is the mark of a log.
const A_MARK: u8 = 2;

/// The domain of [`LogMark::run`].
const RUN_DOMAIN: &str = "azlin-registry-log-mark-v1";

/// Which signed log of an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogOf {
    /// The team log: who belongs to the account.
    Team,
    /// The member list of a space: who may read and write in it.
    Space(SpaceId),
}

impl Canon for LogOf {
    fn put(&self, w: &mut Writer) {
        match self {
            LogOf::Team => w.u8(0),
            LogOf::Space(space) => {
                w.u8(1);
                w.raw(space.as_bytes());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<LogOf, CanonError> {
        match r.u8()? {
            0 => Ok(LogOf::Team),
            1 => Ok(LogOf::Space(SpaceId::from_bytes(r.array::<16>()?))),
            _ => Err(CanonError::BadTag("LogOf")),
        }
    }
}

/// The place of an entry among all entries of an account: the team log first, then the spaces by their numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntryKey {
    pub log: LogOf,
    pub seq: ChainSeq,
}

impl EntryKey {
    /// The place of the first entry of a log, whether there is one or not.
    #[must_use]
    pub const fn first_of(log: LogOf) -> EntryKey {
        EntryKey {
            log,
            seq: ChainSeq::MIN,
        }
    }

    /// The last place that a log can have.
    #[must_use]
    pub const fn last_of(log: LogOf) -> EntryKey {
        EntryKey {
            log,
            seq: ChainSeq::new(u64::MAX),
        }
    }

    /// The place behind this one in the same log. Nothing behind the last place.
    #[must_use]
    pub fn next(self) -> Option<EntryKey> {
        self.seq.next().map(|seq| EntryKey { seq, ..self })
    }
}

/// One entry, as the metadata group took it. A row is written once, and no order changes it or takes it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryRow {
    pub account: AccountId,
    pub key: EntryKey,
    /// The leader's time. It decides, and not the time that the device signed: a device can set its clock back.
    pub time: LeaderTime,
    /// The hash of the signed bytes. The next entry of the log names it.
    pub hash: Hash48,
    /// The whole entry, in the form in which it goes to every device: the signed bytes, the signatures, the passkeys, the sealed names.
    pub entry: Vec<u8>,
}

impl Canon for EntryRow {
    fn put(&self, w: &mut Writer) {
        self.account.put(w);
        self.key.log.put(w);
        w.u64(self.key.seq.get());
        self.time.put(w);
        w.raw(self.hash.as_bytes());
        w.blob(&self.entry);
    }

    fn get(r: &mut Reader<'_>) -> Result<EntryRow, CanonError> {
        Ok(EntryRow {
            account: AccountId::get(r)?,
            key: EntryKey {
                log: LogOf::get(r)?,
                seq: ChainSeq::new(r.u64()?),
            },
            time: LeaderTime::get(r)?,
            hash: Hash48::from_bytes(r.array::<48>()?),
            entry: r.blob(ENTRY_LENGTH_MOST)?.to_vec(),
        })
    }
}

/// The columns of `reg_log_entry`. The time is exact, not the start of a day: a removal that has to wait two days waits from this moment.
pub const ENTRY_COLUMNS: &[Column] = &[
    column(ENTRIES, "account_id", TimeKind::NotATime, ColumnKind::Id),
    column(ENTRIES, "log", TimeKind::NotATime, ColumnKind::Id),
    column(ENTRIES, "seq", TimeKind::NotATime, ColumnKind::Count),
    column(ENTRIES, "time", TimeKind::Exact, ColumnKind::Time),
    column(ENTRIES, "hash", TimeKind::NotATime, ColumnKind::Hash),
    column(ENTRIES, "entry", TimeKind::NotATime, ColumnKind::Signed),
];

/// The columns of `reg_log_mark`. Both times are exact, like the one of an entry.
pub const MARK_COLUMNS: &[Column] = &[
    column(MARKS, "account_id", TimeKind::NotATime, ColumnKind::Id),
    column(MARKS, "log", TimeKind::NotATime, ColumnKind::Id),
    column(MARKS, "run", TimeKind::NotATime, ColumnKind::Hash),
    column(MARKS, "settled", TimeKind::Exact, ColumnKind::Time),
    column(MARKS, "due", TimeKind::Exact, ColumnKind::Time),
];

const ENTRIES: &str = "reg_log_entry";
const MARKS: &str = "reg_log_mark";

const fn column(
    table: &'static str,
    name: &'static str,
    time: TimeKind,
    holds: ColumnKind,
) -> Column {
    Column {
        table,
        name,
        time,
        holds,
    }
}

/// How far the rows of the registry follow a log. Each log with an entry has one.
///
/// Example: a second owner is taken out on Friday, and that counts 48 hours later. The entry is in the log on Friday, `due` says Sunday, and
/// the regular work of Sunday writes his row and moves `settled` on. A server that was off until Monday reads the same mark and does not
/// write the row a second time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogMark {
    pub account: AccountId,
    pub log: LogOf,
    /// The hash over all entries of the log and their times, one after the other. Two servers with the same value have worked out the same
    /// state from the log, so a state that somebody kept in memory is found by it.
    pub run: Hash48,
    /// All that counts since a time up to this one is in the rows.
    pub settled: LeaderTime,
    /// The next time from which something counts that already stands in the log.
    pub due: Option<LeaderTime>,
}

impl LogMark {
    /// The mark of the log after `row`, which stands behind the entries of `before`. The caller says what is due next.
    #[must_use]
    pub fn after(before: Option<&LogMark>, row: &EntryRow, due: Option<LeaderTime>) -> LogMark {
        let start = Hash48::from_bytes([0; 48]);
        let run = before.map_or(&start, |mark| &mark.run);
        LogMark {
            account: row.account,
            log: row.key.log,
            run: hash48(
                RUN_DOMAIN,
                &[
                    run.as_bytes(),
                    row.hash.as_bytes(),
                    &row.time.as_secs().to_be_bytes(),
                ],
            ),
            settled: row.time,
            due,
        }
    }
}

impl Canon for LogMark {
    fn put(&self, w: &mut Writer) {
        self.account.put(w);
        self.log.put(w);
        w.raw(self.run.as_bytes());
        self.settled.put(w);
        self.due.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<LogMark, CanonError> {
        Ok(LogMark {
            account: AccountId::get(r)?,
            log: LogOf::get(r)?,
            run: Hash48::from_bytes(r.array::<48>()?),
            settled: LeaderTime::get(r)?,
            due: Option::<LeaderTime>::get(r)?,
        })
    }
}

/// How many entries a page may hold: at least one, at most [`ENTRIES_PAGE_MOST`].
///
/// It is not the [`PageLimit`](crate::store::PageLimit) of the other tables, which goes up to 1,000: a thousand entries can have as many
/// megabytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntriesLimit(usize);

impl EntriesLimit {
    /// The largest page.
    pub const MAX: EntriesLimit = EntriesLimit(ENTRIES_PAGE_MOST);

    /// A page of `entries` entries, or of [`ENTRIES_PAGE_MOST`] when more are asked for.
    ///
    /// # Errors
    ///
    /// [`StoreError::BadPage`] for a page of none.
    pub fn new(entries: usize) -> Result<EntriesLimit, StoreError> {
        if entries == 0 {
            return Err(StoreError::BadPage);
        }
        Ok(EntriesLimit(entries.min(ENTRIES_PAGE_MOST)))
    }

    /// The number of entries.
    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

/// The place of the newest entry of an account's team log, as signed things name it, or nothing when the account has no entry yet.
/// `restores` is the number of the newest restore, which the caller knows from the operator's signed records.
///
/// # Errors
///
/// A failed read.
pub fn team_place<R: RegistryRead + ?Sized>(
    r: &R,
    account: &AccountId,
    restores: RestoreEpoch,
) -> Result<Option<Place>, StoreError> {
    let end = r.log_end(account, &LogOf::Team)?;
    Ok(end.map(|entry| Place {
        seq: entry.key.seq,
        hash: entry.hash,
        restores,
    }))
}

/// Gives each entry of a log from `from` on to `each`, oldest first, and never holds more than one page of them. It ends at the end of the
/// log, or with the first error, which can be one of `each`.
///
/// Example: the state of a team is made from all entries of its log; with 50,000 of them that is about 400 MB, which no server reads into
/// its memory at once.
///
/// # Errors
///
/// A failed read, a gap in the numbers ([`StoreError::Corrupt`]), or what `each` says.
pub fn each_entry<R, E>(
    r: &R,
    account: &AccountId,
    from: EntryKey,
    mut each: impl FnMut(EntryRow) -> Result<(), E>,
) -> Result<(), E>
where
    R: RegistryRead + ?Sized,
    E: From<StoreError>,
{
    let mut next = Some(from);
    while let Some(place) = next {
        let page = r.entries_page(account, &place, EntriesLimit::MAX)?;
        let full = page.len() == ENTRIES_PAGE_MOST;
        let mut expected = Some(place);
        for row in page {
            if row.key.log != from.log {
                return Ok(());
            }
            if Some(row.key) != expected {
                return Err(StoreError::Corrupt("a log with a gap").into());
            }
            expected = row.key.next();
            each(row)?;
        }
        next = if full { expected } else { None };
    }
    Ok(())
}

/// The hash over all entries of an account and the marks of its logs, or nothing when it has none. Two servers of the metadata group
/// compare it: a server that kept another signature under the same entry is found.
///
/// It is not a part of [`account_digest`](crate::digest::account_digest), because the entries move to another group in parts of their own.
///
/// The mark of a log without an entry is not in it. There is one only while an account is erased: the entries of a folder go in one step and
/// their mark in a later one. How far that work has come is a row of its own, and that one is hashed.
///
/// # Errors
///
/// A failed read, or a page that does not go on where the one before ended.
pub fn entries_digest<R: RegistryRead + ?Sized>(
    r: &R,
    account: &AccountId,
) -> Result<Option<Hash48>, StoreError> {
    let mut hash = Hash48Writer::new(ENTRIES_DOMAIN);
    let mut log: Option<LogOf> = None;
    let mut next = Some(EntryKey::first_of(LogOf::Team));
    while let Some(from) = next {
        let page = r.entries_page(account, &from, EntriesLimit::MAX)?;
        let full = page.len() == ENTRIES_PAGE_MOST;
        let mut last: Option<EntryKey> = None;
        for row in &page {
            if row.key < from || last.is_some_and(|last| row.key <= last) {
                return Err(StoreError::Corrupt("a page of entries did not advance"));
            }
            last = Some(row.key);
            if let Some(before) = log.replace(row.key.log) {
                if before != row.key.log {
                    hash_mark(r, account, &before, &mut hash)?;
                }
            }
            let mut w = Writer::new();
            w.u8(AN_ENTRY);
            row.put(&mut w);
            hash.part(w.as_bytes());
        }
        next = if full {
            last.and_then(EntryKey::next)
        } else {
            None
        };
    }
    let Some(last) = log else {
        return Ok(None);
    };
    hash_mark(r, account, &last, &mut hash)?;
    Ok(Some(hash.finish()))
}

/// Adds the mark of a log behind its last entry.
fn hash_mark<R: RegistryRead + ?Sized>(
    r: &R,
    account: &AccountId,
    log: &LogOf,
    hash: &mut Hash48Writer,
) -> Result<(), StoreError> {
    let mut w = Writer::new();
    w.u8(A_MARK);
    r.log_mark(account, log)?.put(&mut w);
    hash.part(w.as_bytes());
    Ok(())
}
