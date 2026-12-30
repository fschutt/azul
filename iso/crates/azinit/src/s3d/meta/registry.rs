//! The registry of accounts in `meta.db`: who has an account, which people and devices belong to it, and what was
//! taken away again. The rules are not here. They are in the crate `azlin-registry`, which reads through
//! [`RegistryRead`] and answers with a list of [`Change`]s; this module is the SQLite behind both.
//!
//! It uses the database of the object metadata, so one transaction can hold both. When an order of the registry and
//! a change of objects belong together, a crash leaves both or neither ([`order`]).
//!
//! Every table has the row in the strict byte form of the crate ([`azlin_registry::canon`]), and beside it only the
//! columns that a question looks for. `id` is the key of the row in the same byte form. Numbers stand in it with
//! the highest byte first, so SQLite sorts the ids as the crate does.
//!
//! What a row says is taken from its bytes, never from the columns beside it. When the two disagree, the database is
//! damaged, and the question gets [`StoreError::Corrupt`] instead of an answer about somebody else.

use std::cell::RefCell;
use std::ops::Bound;

use azlin_regbase::{
    AccountId, AnchorSet, DayStart, DeviceId, FamilyId, LeaderTime, MemberId, MetaGroupId, SpaceId,
    UserGroupId,
};
use azlin_registry::canon::{from_slice, to_vec, Canon};
use azlin_registry::entries::{
    EntriesLimit, EntryKey, EntryRow, LogMark, LogOf, ENTRY_LENGTH_MOST,
};
use azlin_registry::rows::{KEY_SEALED_MAX, VOTERS_MAX};
use azlin_registry::share_rows::{RequestPart, ShareRowKey, ShareRowOf, SharedId};
use azlin_registry::space_rows::{SpaceRowKey, SpaceRowOf};
use azlin_registry::store::{
    KeyEpochKey, LoggedLine, DEVICE_FAMILIES_MAX, KEY_EPOCHS_PER_GROUP_MAX, LOG_LINES_KEPT,
    MEMBER_DEVICES_MAX,
};
use azlin_registry::sync_rows::{ObjectAt, ObjectFact, SyncRow, SyncRowKey};
use azlin_registry::team_rows::{TeamRowKey, TeamRowOf};
use azlin_registry::{
    anchors_fit, AccountRow, Change, DeviceRow, DeviceState, FamilyRow, GroupMemberKey,
    GroupMemberRow, GroupPolicyRow, GroupRow, InvitationRow, KeyEpochRow, LogLine, LogSeq,
    MemberRow, PageLimit, RegistryRead, RegistryStore, RevocationRow, RevocationSubject,
    StoreError, VoterSet, GROUPS_OF_MEMBER_MAX,
};
use azlin_seams::{ByteCount, Hash48};
use rusqlite::{params, Connection, OptionalExtension, ToSql};

use super::db::MetaError;

pub mod checks;
pub mod issue;
pub mod look;
pub mod map;
pub mod order;
mod parts;
pub mod right;
pub mod sync;
pub mod upkeep;

#[cfg(test)]
#[path = "registry_bed_test.rs"]
mod bed_tests;
#[cfg(test)]
#[path = "registry_entries_test.rs"]
mod entries_tests;
#[cfg(test)]
#[path = "registry_leader_test.rs"]
pub(crate) mod leader_tests;
#[cfg(test)]
#[path = "registry_order_test.rs"]
mod order_tests;
#[cfg(test)]
#[path = "registry_test.rs"]
mod tests;

/// The tables. `meta.db` makes them when it opens, before the first entry is applied.
///
/// The columns of times hold 8 bytes, the highest first, and are empty when the row is on no work list. So the
/// questions of the tick ("whose waiting time is over?") read an index and never the whole table.
pub const SCHEMA: &str = r#"
create table if not exists reg_account(id blob primary key, step_due blob, row blob not null);
create index if not exists reg_account_due on reg_account(step_due, id) where step_due is not null;
create table if not exists reg_member(id blob primary key, row blob not null);
create table if not exists reg_device(id blob primary key, account blob not null, member blob not null,
  hold_due blob, unapproved blob, row blob not null);
create index if not exists reg_device_account on reg_device(account, id);
create index if not exists reg_device_member on reg_device(account, member, id);
create index if not exists reg_device_hold on reg_device(hold_due, id) where hold_due is not null;
create index if not exists reg_device_unapproved on reg_device(unapproved, id) where unapproved is not null;
create table if not exists reg_family(id blob primary key, account blob not null, device blob not null,
  idle_since blob, row blob not null);
create index if not exists reg_family_account on reg_family(account, id);
create index if not exists reg_family_device on reg_family(device, id);
create index if not exists reg_family_idle on reg_family(idle_since, id) where idle_since is not null;
create table if not exists reg_revocation(id blob primary key, prune_after blob, row blob not null);
create index if not exists reg_revocation_prune on reg_revocation(prune_after, id) where prune_after is not null;
create table if not exists reg_invitation(id blob primary key, over_from blob not null, row blob not null);
create index if not exists reg_invitation_over on reg_invitation(over_from, id);
create table if not exists reg_account_log(account blob not null, seq integer not null, row blob not null,
  primary key(account, seq));
create table if not exists reg_key_epoch(id blob primary key, row blob not null);
create table if not exists reg_group(id blob primary key, row blob not null);
create table if not exists reg_group_member(id blob primary key, account blob not null, member blob not null,
  row blob not null);
create index if not exists reg_group_member_member on reg_group_member(account, member, id);
create table if not exists reg_group_policy(id blob primary key, row blob not null);
create table if not exists reg_log_entry(id blob primary key, row blob not null);
create table if not exists reg_log_mark(id blob primary key, due blob, row blob not null);
create index if not exists reg_log_mark_due on reg_log_mark(due, id) where due is not null;
create table if not exists reg_sync_row(id blob primary key, due blob, row blob not null);
create index if not exists reg_sync_row_due on reg_sync_row(due, id) where due is not null;
create table if not exists reg_space_row(id blob primary key, row blob not null);
create table if not exists reg_space_owner(id blob primary key, account blob not null);
create table if not exists reg_share_row(id blob primary key, row blob not null);
create table if not exists reg_share_owner(id blob primary key, account blob not null);
create table if not exists reg_team_row(id blob primary key, row blob not null);
create table if not exists reg_state(name text primary key, row blob not null);
"#;

/// The names of the values in `reg_state`: the keys that the voters check with, the servers that vote, whose signed maps
/// the group takes, and what it keeps of the newest one.
const ANCHORS: &str = "anchors";
const VOTERS: &str = "voters";
const ISSUER: &str = "issuer";
const TAKEN_MAP: &str = "taken_map";

/// Longer than the rest of any id. A prefix with this behind it sorts after every id that begins with the prefix.
const PAST_EVERY_ID: [u8; 48] = [0xff; 48];

/// A row that is found by its key.
trait Stored: Canon {
    /// The table. An error about a damaged row names it.
    const TABLE: &'static str;
    /// The row of one id.
    const ONE: &'static str;
    /// The rows after one id and before another.
    const RANGE: &'static str;

    /// The key of this row.
    fn id(&self) -> Vec<u8>;
}

macro_rules! stored {
    ($row:ident, $table:literal, $id:expr) => {
        impl Stored for $row {
            const TABLE: &'static str = $table;
            const ONE: &'static str = concat!("select id, row from ", $table, " where id = ?1");
            const RANGE: &'static str = concat!(
                "select id, row from ",
                $table,
                " where id > ?1 and id < ?2 order by id limit ?3"
            );

            fn id(&self) -> Vec<u8> {
                let id: fn(&$row) -> Vec<u8> = $id;
                id(self)
            }
        }
    };
}

stored!(AccountRow, "reg_account", |row| to_vec(&row.account));
stored!(MemberRow, "reg_member", |row| to_vec(&(
    row.account,
    row.member
)));
stored!(DeviceRow, "reg_device", |row| to_vec(&row.device));
stored!(FamilyRow, "reg_family", |row| to_vec(&row.family));
stored!(RevocationRow, "reg_revocation", |row| to_vec(&row.subject));
stored!(InvitationRow, "reg_invitation", |row| to_vec(
    &row.secret_hash
));
stored!(KeyEpochRow, "reg_key_epoch", |row| key_epoch_id(
    &KeyEpochKey::of(row)
));
stored!(GroupRow, "reg_group", |row| to_vec(&(
    row.account,
    row.group
)));
stored!(GroupMemberRow, "reg_group_member", |row| to_vec(&(
    row.account,
    (row.group, row.member)
)));
stored!(GroupPolicyRow, "reg_group_policy", |row| to_vec(&(
    row.account,
    row.group
)));

stored!(EntryRow, "reg_log_entry", |row| entry_id(
    &row.account,
    &row.key
));
stored!(LogMark, "reg_log_mark", |row| to_vec(&(
    row.account,
    row.log
)));

/// The id of an entry of a signed log. It begins with the account and the log, so the entries of one log lie behind
/// each other, and the team log of an account before the member lists of its spaces.
fn entry_id(account: &AccountId, key: &EntryKey) -> Vec<u8> {
    to_vec(&((*account, key.log), key.seq.get()))
}

fn key_epoch_id(key: &KeyEpochKey) -> Vec<u8> {
    to_vec(&(key.group, (key.kind, key.epoch)))
}

/// A page as SQLite counts it. The crate has bounded it, so it always fits.
fn rows_of(limit: PageLimit) -> i64 {
    i64::try_from(limit.get()).unwrap_or(i64::MAX)
}

/// One more than a bound, so that a list which is too long is seen and not cut off.
fn one_more_than(most: usize) -> i64 {
    i64::try_from(most.saturating_add(1)).unwrap_or(i64::MAX)
}

/// The value of stored bytes, or the word that `what` is damaged.
fn read_back<T: Canon>(bytes: &[u8], what: &'static str) -> Result<T, StoreError> {
    from_slice(bytes).map_err(|_| StoreError::Corrupt(what))
}

/// The row of `bytes`, if it is the row of `id`.
fn checked<T: Stored>(id: &[u8], bytes: &[u8]) -> Result<T, StoreError> {
    let row: T = read_back(bytes, T::TABLE)?;
    if row.id() == id {
        Ok(row)
    } else {
        Err(StoreError::Corrupt(T::TABLE))
    }
}

/// The registry in the database behind `conn`. Inside a transaction it reads what the transaction has written.
///
/// [`StoreError`] has one word for everything that SQLite can say, and the node needs more than that: a full disk
/// is an alarm of its own. So the first error of SQLite is kept, and [`SqlRegistry::why`] gives it back.
pub struct SqlRegistry<'a> {
    conn: &'a Connection,
    failed: RefCell<Option<rusqlite::Error>>,
}

impl<'a> SqlRegistry<'a> {
    #[must_use]
    pub fn new(conn: &'a Connection) -> SqlRegistry<'a> {
        SqlRegistry {
            conn,
            failed: RefCell::new(None),
        }
    }

    /// The error of the database behind `error`, which this registry has answered.
    #[must_use]
    pub fn why(&self, error: StoreError) -> MetaError {
        match (error, self.failed.borrow_mut().take()) {
            (StoreError::Unavailable, Some(sql)) => MetaError::Sql(sql),
            (StoreError::Unavailable, None) => MetaError::Unread(error.to_string()),
            (
                StoreError::BadPage
                | StoreError::Corrupt(_)
                | StoreError::TooLarge(_)
                | StoreError::NotNext
                | StoreError::NotItsSpace
                | StoreError::NotItsShare
                // this server stops before the entry, and a later release tries it again
                | StoreError::NeedsUpdate,
                _,
            ) => MetaError::Encoding(error.to_string()),
        }
    }

    /// The answer of SQLite. Of several errors the first one is kept: the others mostly follow from it.
    fn ran<T>(&self, answer: rusqlite::Result<T>) -> Result<T, StoreError> {
        answer.map_err(|error| {
            self.failed.borrow_mut().get_or_insert(error);
            StoreError::Unavailable
        })
    }

    /// The row of one key.
    fn one<T: Stored>(&self, id: &[u8]) -> Result<Option<T>, StoreError> {
        let answer = self.conn.prepare_cached(T::ONE).and_then(|mut ask| {
            ask.query_row(params![id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()
        });
        let found: Option<(Vec<u8>, Vec<u8>)> = self.ran(answer)?;
        found.map(|(id, bytes)| checked(&id, &bytes)).transpose()
    }

    /// The rows of a question that answers `id, row`. `belongs` is what the question asked for: a row that is
    /// about somebody else is damage.
    fn listed<T: Stored>(
        &self,
        sql: &str,
        with: &[&dyn ToSql],
        belongs: impl Fn(&T) -> bool,
    ) -> Result<Vec<T>, StoreError> {
        let answer = self.conn.prepare_cached(sql).and_then(|mut ask| {
            let rows = ask.query_map(with, |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect()
        });
        let found: Vec<(Vec<u8>, Vec<u8>)> = self.ran(answer)?;
        let mut rows = Vec::with_capacity(found.len());
        for (id, bytes) in found {
            let row: T = checked(&id, &bytes)?;
            if !belongs(&row) {
                return Err(StoreError::Corrupt(T::TABLE));
            }
            rows.push(row);
        }
        Ok(rows)
    }

    /// The rows whose id begins with `prefix`, after the id `after`.
    fn range<T: Stored>(
        &self,
        prefix: &[u8],
        after: Option<Vec<u8>>,
        most: i64,
    ) -> Result<Vec<T>, StoreError> {
        let from = after.unwrap_or_else(|| prefix.to_vec());
        let to = [prefix, &PAST_EVERY_ID].concat();
        // the ids lie between the two, so all of them begin with the prefix
        self.listed(T::RANGE, params![from, to, most], |_| true)
    }

    /// The keys of a work list, the ones that wait longest first.
    fn due<T: Canon>(
        &self,
        sql: &str,
        until: Vec<u8>,
        limit: PageLimit,
        table: &'static str,
    ) -> Result<Vec<T>, StoreError> {
        let answer = self.conn.prepare_cached(sql).and_then(|mut ask| {
            let rows = ask.query_map(params![until, rows_of(limit)], |r| r.get(0))?;
            rows.collect()
        });
        let found: Vec<Vec<u8>> = self.ran(answer)?;
        found.iter().map(|id| read_back(id, table)).collect()
    }

    /// One of the two values that exist once. `None` while nobody has written it.
    fn state<T: Canon>(&self, name: &'static str) -> Result<Option<T>, StoreError> {
        let answer = self
            .conn
            .prepare_cached("select row from reg_state where name = ?1")
            .and_then(|mut ask| ask.query_row(params![name], |r| r.get(0)).optional());
        let found: Option<Vec<u8>> = self.ran(answer)?;
        found.map(|bytes| read_back(&bytes, name)).transpose()
    }

    fn run(&self, sql: &str, with: &[&dyn ToSql]) -> Result<(), StoreError> {
        let ran = self
            .conn
            .prepare_cached(sql)
            .and_then(|mut statement| statement.execute(with));
        self.ran(ran).map(drop)
    }

    fn put_state<T: Canon>(&self, name: &'static str, value: &T) -> Result<(), StoreError> {
        self.run(
            "insert or replace into reg_state(name, row) values(?1, ?2)",
            params![name, to_vec(value)],
        )
    }

    fn put_account(&self, row: &AccountRow) -> Result<(), StoreError> {
        let step_due = row.step_due.map(|day| to_vec(&day));
        self.run(
            "insert or replace into reg_account(id, step_due, row) values(?1, ?2, ?3)",
            params![row.id(), step_due, to_vec(row)],
        )
    }

    fn put_device(&self, row: &DeviceRow) -> Result<(), StoreError> {
        // a device waits either for the end of its time or for somebody who lets it in, never for both
        let (hold_due, unapproved) = match (row.state, row.hold_until) {
            (DeviceState::Pending, Some(until)) => (Some(to_vec(&until)), None),
            (DeviceState::Pending, None) => (None, Some(to_vec(&row.last_seen))),
            (DeviceState::Active | DeviceState::Revoked, _) => (None, None),
        };
        self.run(
            "insert or replace into reg_device(id, account, member, hold_due, unapproved, row) values(?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                row.id(),
                to_vec(&row.account),
                to_vec(&row.member),
                hold_due,
                unapproved,
                to_vec(row)
            ],
        )
    }

    fn put_family(&self, row: &FamilyRow) -> Result<(), StoreError> {
        let idle_since = match row.revoked_at {
            None => Some(to_vec(&row.last_used)),
            Some(_) => None,
        };
        self.run(
            "insert or replace into reg_family(id, account, device, idle_since, row) values(?1, ?2, ?3, ?4, ?5)",
            params![
                row.id(),
                to_vec(&row.account),
                to_vec(&row.device),
                idle_since,
                to_vec(row)
            ],
        )
    }

    fn put_revocation(&self, row: &RevocationRow) -> Result<(), StoreError> {
        let prune_after = row.prune_after.map(|day| to_vec(&day));
        self.run(
            "insert or replace into reg_revocation(id, prune_after, row) values(?1, ?2, ?3)",
            params![row.id(), prune_after, to_vec(row)],
        )
    }

    fn put_group_member(&self, row: &GroupMemberRow) -> Result<(), StoreError> {
        self.run(
            "insert or replace into reg_group_member(id, account, member, row) values(?1, ?2, ?3, ?4)",
            params![
                row.id(),
                to_vec(&row.account),
                to_vec(&row.member),
                to_vec(row)
            ],
        )
    }

    /// Writes a line under the next number of its account, and drops the oldest ones past the bound. The newest line
    /// always stays, so a number is never given twice.
    fn append_log(&self, line: &LogLine) -> Result<(), StoreError> {
        let account = to_vec(&line.account);
        let answer = self
            .conn
            .prepare_cached("select max(seq) from reg_account_log where account = ?1")
            .and_then(|mut ask| ask.query_row(params![account], |r| r.get(0)));
        let last: Option<i64> = self.ran(answer)?;
        let seq = last.map_or(0, |last| last.saturating_add(1));
        self.run(
            "insert into reg_account_log(account, seq, row) values(?1, ?2, ?3)",
            params![account, seq, to_vec(line)],
        )?;
        let kept = i64::try_from(LOG_LINES_KEPT).unwrap_or(i64::MAX);
        self.run(
            "delete from reg_account_log where account = ?1 and seq <= ?2",
            params![account, seq.saturating_sub(kept)],
        )
    }

    /// Writes the next entry of a signed log. It is a plain insert, and there is no statement in this file that
    /// changes or deletes one: what a device has signed and the group has taken stays as it is.
    fn add_entry(&self, row: &EntryRow) -> Result<(), StoreError> {
        let expected = match self.newest_of(&row.account, &row.key.log)? {
            Some(newest) => newest.key.next(),
            None => Some(EntryKey::first_of(row.key.log)),
        };
        if expected != Some(row.key) {
            return Err(StoreError::NotNext);
        }
        self.run(
            "insert into reg_log_entry(id, row) values(?1, ?2)",
            params![row.id(), to_vec(row)],
        )
    }

    fn put_log_mark(&self, mark: &LogMark) -> Result<(), StoreError> {
        let due = mark.due.map(|time| to_vec(&time));
        self.run(
            "insert or replace into reg_log_mark(id, due, row) values(?1, ?2, ?3)",
            params![mark.id(), due, to_vec(mark)],
        )
    }

    /// The newest entry of a signed log.
    fn newest_of(&self, account: &AccountId, log: &LogOf) -> Result<Option<EntryRow>, StoreError> {
        let from = to_vec(&(*account, *log));
        let to = [from.as_slice(), &PAST_EVERY_ID].concat();
        let newest = self.listed(
            "select id, row from reg_log_entry where id > ?1 and id < ?2 order by id desc limit 1",
            params![from, to],
            |row: &EntryRow| row.account == *account && row.key.log == *log,
        )?;
        Ok(newest.into_iter().next())
    }

    fn write(&self, change: &Change) -> Result<(), StoreError> {
        match change {
            Change::PutAccount(row) => self.put_account(row),
            Change::PutMember(row) => self.run(
                "insert or replace into reg_member(id, row) values(?1, ?2)",
                params![row.id(), to_vec(row)],
            ),
            Change::PutDevice(row) => self.put_device(row),
            Change::PutFamily(row) => self.put_family(row),
            Change::DeleteFamily(family) => self.run(
                "delete from reg_family where id = ?1",
                params![to_vec(family)],
            ),
            Change::PutRevocation(row) => self.put_revocation(row),
            Change::DeleteRevocation(subject) => self.run(
                "delete from reg_revocation where id = ?1",
                params![to_vec(subject)],
            ),
            Change::PutInvitation(row) => self.run(
                "insert or replace into reg_invitation(id, over_from, row) values(?1, ?2, ?3)",
                params![row.id(), to_vec(&row.over_from), to_vec(row)],
            ),
            Change::DeleteInvitation(secret_hash) => self.run(
                "delete from reg_invitation where id = ?1",
                params![to_vec(secret_hash)],
            ),
            Change::AppendLog(line) => self.append_log(line),
            Change::PutAnchors(anchors) => self.put_state(ANCHORS, anchors),
            Change::PutVoters(voters) => self.put_state(VOTERS, voters),
            Change::PutIssuer(issuer) => self.put_state(ISSUER, issuer),
            Change::PutTakenMap(taken) => self.put_state(TAKEN_MAP, taken),
            Change::PutKeyEpoch(row) => self.run(
                "insert or replace into reg_key_epoch(id, row) values(?1, ?2)",
                params![row.id(), to_vec(row)],
            ),
            Change::DeleteKeyEpoch(key) => self.run(
                "delete from reg_key_epoch where id = ?1",
                params![key_epoch_id(key)],
            ),
            Change::PutGroup(row) => self.run(
                "insert or replace into reg_group(id, row) values(?1, ?2)",
                params![row.id(), to_vec(row)],
            ),
            Change::PutGroupMember(row) => self.put_group_member(row),
            Change::DeleteGroupMember {
                account,
                group,
                member,
            } => self.run(
                "delete from reg_group_member where id = ?1",
                params![to_vec(&(*account, (*group, *member)))],
            ),
            Change::PutGroupPolicy(row) => self.run(
                "insert or replace into reg_group_policy(id, row) values(?1, ?2)",
                params![row.id(), to_vec(row)],
            ),
            Change::DeleteGroupPolicy { account, group } => self.run(
                "delete from reg_group_policy where id = ?1",
                params![to_vec(&(*account, *group))],
            ),
            Change::AddEntry(row) => self.add_entry(row),
            Change::PutLogMark(mark) => self.put_log_mark(mark),
            Change::PutSpaceRow(row) => self.put_space_row(row),
            Change::DropSpaceRow {
                account,
                space,
                which,
            } => self.drop_part::<SpaceRowOf>(account, &which.of(*space)),
            Change::PutShareRow(row) => self.put_share_row(row),
            Change::DropShareRow {
                account,
                request,
                drop,
            } => {
                let here = ShareRowKey::Request(*request, RequestPart::Here(*drop));
                self.drop_part::<ShareRowOf>(account, &here)
            }
            Change::PutTeamRow(row) => self.put_part(row),
            Change::DropTeamRow { account, key } => self.drop_part::<TeamRowOf>(account, key),
            Change::PutSyncRow(row) => self.put_sync_row(row),
            Change::DropSyncRow { account, key } => self.drop_sync_row(account, key),
            Change::ChangeObject(change) => self.change_object(change),
        }
    }
}

/// What a commit refuses before it writes, the same as the registry in memory: these four have a bound that their
/// type does not enforce.
fn fits(change: &Change) -> Result<(), StoreError> {
    match change {
        Change::PutAnchors(anchors) => anchors_fit(anchors),
        Change::PutKeyEpoch(row) if row.sealed.len() > KEY_SEALED_MAX => {
            Err(StoreError::TooLarge("key epoch sealed blobs"))
        }
        Change::PutVoters(voters) if voters.len() > VOTERS_MAX => {
            Err(StoreError::TooLarge("voters"))
        }
        Change::AddEntry(row) if row.entry.len() > ENTRY_LENGTH_MOST => {
            Err(StoreError::TooLarge("a log entry"))
        }
        _ => Ok(()),
    }
}

impl RegistryStore for SqlRegistry<'_> {
    /// All changes or none, in a savepoint: the entry of the log that they belong to has the transaction around it.
    fn commit(&mut self, changes: &[Change]) -> Result<(), StoreError> {
        for change in changes {
            fits(change)?;
        }
        self.ran(self.conn.execute_batch("savepoint reg_commit"))?;
        let written = changes.iter().try_for_each(|change| self.write(change));
        if written.is_ok() {
            return self.ran(self.conn.execute_batch("release reg_commit"));
        }
        // what stopped the changes is kept already, and stays the answer when this fails too
        self.ran(
            self.conn
                .execute_batch("rollback to reg_commit; release reg_commit"),
        )?;
        written
    }
}

impl RegistryRead for SqlRegistry<'_> {
    fn account(&self, id: &AccountId) -> Result<Option<AccountRow>, StoreError> {
        self.one(&to_vec(id))
    }

    fn stored(&self, account: &AccountId) -> Result<ByteCount, StoreError> {
        self.stored_by(account)
    }

    fn member(
        &self,
        account: &AccountId,
        member: &MemberId,
    ) -> Result<Option<MemberRow>, StoreError> {
        self.one(&to_vec(&(*account, *member)))
    }

    fn device(&self, id: &DeviceId) -> Result<Option<DeviceRow>, StoreError> {
        self.one(&to_vec(id))
    }

    fn family(&self, id: &FamilyId) -> Result<Option<FamilyRow>, StoreError> {
        self.one(&to_vec(id))
    }

    fn revocation(&self, subject: &RevocationSubject) -> Result<Option<RevocationRow>, StoreError> {
        self.one(&to_vec(subject))
    }

    fn invitation(&self, secret_hash: &Hash48) -> Result<Option<InvitationRow>, StoreError> {
        self.one(&to_vec(secret_hash))
    }

    fn devices_of_member(
        &self,
        account: &AccountId,
        member: &MemberId,
    ) -> Result<Vec<DeviceRow>, StoreError> {
        let rows = self.listed(
            "select id, row from reg_device where account = ?1 and member = ?2 order by id limit ?3",
            params![to_vec(account), to_vec(member), one_more_than(MEMBER_DEVICES_MAX)],
            |row: &DeviceRow| row.account == *account && row.member == *member,
        )?;
        if rows.len() > MEMBER_DEVICES_MAX {
            return Err(StoreError::TooLarge("devices of a member"));
        }
        Ok(rows)
    }

    fn families_of_device(&self, device: &DeviceId) -> Result<Vec<FamilyRow>, StoreError> {
        let rows = self.listed(
            "select id, row from reg_family where device = ?1 order by id limit ?2",
            params![to_vec(device), one_more_than(DEVICE_FAMILIES_MAX)],
            |row: &FamilyRow| row.device == *device,
        )?;
        if rows.len() > DEVICE_FAMILIES_MAX {
            return Err(StoreError::TooLarge("families of a device"));
        }
        Ok(rows)
    }

    fn members_page(
        &self,
        account: &AccountId,
        after: Option<&MemberId>,
        limit: PageLimit,
    ) -> Result<Vec<MemberRow>, StoreError> {
        let after = after.map(|member| to_vec(&(*account, *member)));
        self.range(&to_vec(account), after, rows_of(limit))
    }

    fn devices_page(
        &self,
        account: &AccountId,
        after: Option<&DeviceId>,
        limit: PageLimit,
    ) -> Result<Vec<DeviceRow>, StoreError> {
        // no bytes at all sort before every id
        let after = after.map_or_else(Vec::new, to_vec);
        self.listed(
            "select id, row from reg_device where account = ?1 and id > ?2 order by id limit ?3",
            params![to_vec(account), after, rows_of(limit)],
            |row: &DeviceRow| row.account == *account,
        )
    }

    fn families_page(
        &self,
        account: &AccountId,
        after: Option<&FamilyId>,
        limit: PageLimit,
    ) -> Result<Vec<FamilyRow>, StoreError> {
        let after = after.map_or_else(Vec::new, to_vec);
        self.listed(
            "select id, row from reg_family where account = ?1 and id > ?2 order by id limit ?3",
            params![to_vec(account), after, rows_of(limit)],
            |row: &FamilyRow| row.account == *account,
        )
    }

    fn accounts_page(
        &self,
        after: Option<&AccountId>,
        limit: PageLimit,
    ) -> Result<Vec<AccountRow>, StoreError> {
        self.range(&[], after.map(to_vec), rows_of(limit))
    }

    fn log_page(
        &self,
        account: &AccountId,
        after: Option<LogSeq>,
        limit: PageLimit,
    ) -> Result<Vec<LoggedLine>, StoreError> {
        const TABLE: &str = "reg_account_log";
        // a number that SQLite cannot count to is past every line
        let after = after.map_or(-1, |seq| i64::try_from(seq.get()).unwrap_or(i64::MAX));
        let answer = self
            .conn
            .prepare_cached(
                "select seq, row from reg_account_log where account = ?1 and seq > ?2 order by seq limit ?3",
            )
            .and_then(|mut ask| {
                let page = params![to_vec(account), after, rows_of(limit)];
                let rows = ask.query_map(page, |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect()
            });
        let found: Vec<(i64, Vec<u8>)> = self.ran(answer)?;
        let mut lines = Vec::with_capacity(found.len());
        for (seq, bytes) in found {
            let seq = u64::try_from(seq).map_err(|_| StoreError::Corrupt(TABLE))?;
            let line: LogLine = read_back(&bytes, TABLE)?;
            if line.account != *account {
                return Err(StoreError::Corrupt(TABLE));
            }
            lines.push(LoggedLine {
                seq: LogSeq::new(seq),
                line,
            });
        }
        Ok(lines)
    }

    fn revocations_page(
        &self,
        after: Option<&RevocationSubject>,
        limit: PageLimit,
    ) -> Result<Vec<RevocationRow>, StoreError> {
        self.range(&[], after.map(to_vec), rows_of(limit))
    }

    fn invitations_page(
        &self,
        after: Option<&Hash48>,
        limit: PageLimit,
    ) -> Result<Vec<InvitationRow>, StoreError> {
        self.range(&[], after.map(to_vec), rows_of(limit))
    }

    fn anchors(&self) -> Result<AnchorSet, StoreError> {
        Ok(self.state(ANCHORS)?.unwrap_or_default())
    }

    fn voters(&self) -> Result<VoterSet, StoreError> {
        Ok(self.state(VOTERS)?.unwrap_or_default())
    }

    fn issuer(&self) -> Result<Option<Issuer>, StoreError> {
        self.state(ISSUER)
    }

    fn taken_map(&self) -> Result<Option<TakenMap>, StoreError> {
        self.state(TAKEN_MAP)
    }

    fn key_epochs(&self, group: MetaGroupId) -> Result<Vec<KeyEpochRow>, StoreError> {
        let most = one_more_than(KEY_EPOCHS_PER_GROUP_MAX);
        let rows = self.range(&to_vec(&group), None, most)?;
        if rows.len() > KEY_EPOCHS_PER_GROUP_MAX {
            return Err(StoreError::TooLarge("key epochs of a group"));
        }
        Ok(rows)
    }

    fn key_epochs_page(
        &self,
        after: Option<&KeyEpochKey>,
        limit: PageLimit,
    ) -> Result<Vec<KeyEpochRow>, StoreError> {
        self.range(&[], after.map(key_epoch_id), rows_of(limit))
    }

    fn group(
        &self,
        account: &AccountId,
        group: &UserGroupId,
    ) -> Result<Option<GroupRow>, StoreError> {
        self.one(&to_vec(&(*account, *group)))
    }

    fn groups_page(
        &self,
        account: &AccountId,
        after: Option<&UserGroupId>,
        limit: PageLimit,
    ) -> Result<Vec<GroupRow>, StoreError> {
        let after = after.map(|group| to_vec(&(*account, *group)));
        self.range(&to_vec(account), after, rows_of(limit))
    }

    fn group_member(
        &self,
        account: &AccountId,
        group: &UserGroupId,
        member: &MemberId,
    ) -> Result<Option<GroupMemberRow>, StoreError> {
        self.one(&to_vec(&(*account, (*group, *member))))
    }

    fn groups_of_member(
        &self,
        account: &AccountId,
        member: &MemberId,
    ) -> Result<Vec<GroupMemberRow>, StoreError> {
        let rows = self.listed(
            "select id, row from reg_group_member where account = ?1 and member = ?2 order by id limit ?3",
            params![to_vec(account), to_vec(member), one_more_than(GROUPS_OF_MEMBER_MAX)],
            |row: &GroupMemberRow| row.account == *account && row.member == *member,
        )?;
        if rows.len() > GROUPS_OF_MEMBER_MAX {
            return Err(StoreError::TooLarge("groups of a member"));
        }
        Ok(rows)
    }

    fn group_members_page(
        &self,
        account: &AccountId,
        after: Option<&GroupMemberKey>,
        limit: PageLimit,
    ) -> Result<Vec<GroupMemberRow>, StoreError> {
        let after = after.map(|key| to_vec(&(*account, (key.group, key.member))));
        self.range(&to_vec(account), after, rows_of(limit))
    }

    fn group_policy(
        &self,
        account: &AccountId,
        group: &UserGroupId,
    ) -> Result<Option<GroupPolicyRow>, StoreError> {
        self.one(&to_vec(&(*account, *group)))
    }

    fn group_policies_page(
        &self,
        account: &AccountId,
        after: Option<&UserGroupId>,
        limit: PageLimit,
    ) -> Result<Vec<GroupPolicyRow>, StoreError> {
        let after = after.map(|group| to_vec(&(*account, *group)));
        self.range(&to_vec(account), after, rows_of(limit))
    }

    fn log_entry(
        &self,
        account: &AccountId,
        key: &EntryKey,
    ) -> Result<Option<EntryRow>, StoreError> {
        self.one(&entry_id(account, key))
    }

    fn log_end(&self, account: &AccountId, log: &LogOf) -> Result<Option<EntryRow>, StoreError> {
        self.newest_of(account, log)
    }

    fn entries_page(
        &self,
        account: &AccountId,
        from: &EntryKey,
        limit: EntriesLimit,
    ) -> Result<Vec<EntryRow>, StoreError> {
        let most = i64::try_from(limit.get()).unwrap_or(i64::MAX);
        let to = [to_vec(account).as_slice(), &PAST_EVERY_ID].concat();
        self.listed(
            "select id, row from reg_log_entry where id >= ?1 and id < ?2 order by id limit ?3",
            params![entry_id(account, from), to, most],
            |row: &EntryRow| row.account == *account,
        )
    }

    fn log_mark(&self, account: &AccountId, log: &LogOf) -> Result<Option<LogMark>, StoreError> {
        self.one(&to_vec(&(*account, *log)))
    }

    fn logs_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<(AccountId, LogOf)>, StoreError> {
        self.due(
            "select id from reg_log_mark where due <= ?1 order by due, id limit ?2",
            to_vec(&now),
            limit,
            LogMark::TABLE,
        )
    }

    fn space_row(
        &self,
        account: &AccountId,
        key: &SpaceRowKey,
    ) -> Result<Option<SpaceRowOf>, StoreError> {
        self.part(account, key)
    }

    fn space_rows_page(
        &self,
        account: &AccountId,
        from: &SpaceRowKey,
        limit: EntriesLimit,
    ) -> Result<Vec<SpaceRowOf>, StoreError> {
        self.parts_from(account, Bound::Included(from), limit)
    }

    fn space_owner(&self, space: &SpaceId) -> Result<Option<AccountId>, StoreError> {
        self.owner_of_space(space)
    }

    fn team_row(
        &self,
        account: &AccountId,
        key: &TeamRowKey,
    ) -> Result<Option<TeamRowOf>, StoreError> {
        self.part(account, key)
    }

    fn team_rows_page(
        &self,
        account: &AccountId,
        from: &TeamRowKey,
        limit: EntriesLimit,
    ) -> Result<Vec<TeamRowOf>, StoreError> {
        self.parts_from(account, Bound::Included(from), limit)
    }

    fn share_row(
        &self,
        account: &AccountId,
        key: &ShareRowKey,
    ) -> Result<Option<ShareRowOf>, StoreError> {
        self.part(account, key)
    }

    fn share_rows_page(
        &self,
        account: &AccountId,
        from: Bound<&ShareRowKey>,
        limit: EntriesLimit,
    ) -> Result<Vec<ShareRowOf>, StoreError> {
        self.parts_from(account, from, limit)
    }

    fn share_owner(&self, id: &SharedId) -> Result<Option<AccountId>, StoreError> {
        self.owner_of_share(id)
    }

    fn sync_row(
        &self,
        account: &AccountId,
        key: &SyncRowKey,
    ) -> Result<Option<SyncRow>, StoreError> {
        self.sync_row_of(account, key)
    }

    fn sync_rows_page(
        &self,
        account: &AccountId,
        from: &SyncRowKey,
        limit: PageLimit,
    ) -> Result<Vec<SyncRow>, StoreError> {
        self.sync_rows_from(account, from, limit)
    }

    fn sync_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<(AccountId, SyncRowKey)>, StoreError> {
        self.sync_rows_due(now, limit)
    }

    fn object(&self, at: &ObjectAt) -> Result<Option<ObjectFact>, StoreError> {
        self.object_of(at)
    }

    fn devices_hold_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<DeviceId>, StoreError> {
        self.due(
            "select id from reg_device where hold_due <= ?1 order by hold_due, id limit ?2",
            to_vec(&now),
            limit,
            DeviceRow::TABLE,
        )
    }

    fn devices_unapproved_before(
        &self,
        day: DayStart,
        limit: PageLimit,
    ) -> Result<Vec<DeviceId>, StoreError> {
        self.due(
            "select id from reg_device where unapproved < ?1 order by unapproved, id limit ?2",
            to_vec(&day),
            limit,
            DeviceRow::TABLE,
        )
    }

    fn accounts_step_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<AccountId>, StoreError> {
        self.due(
            "select id from reg_account where step_due <= ?1 order by step_due, id limit ?2",
            to_vec(&now),
            limit,
            AccountRow::TABLE,
        )
    }

    fn families_idle_before(
        &self,
        day: DayStart,
        limit: PageLimit,
    ) -> Result<Vec<FamilyId>, StoreError> {
        self.due(
            "select id from reg_family where idle_since < ?1 order by idle_since, id limit ?2",
            to_vec(&day),
            limit,
            FamilyRow::TABLE,
        )
    }

    fn revocations_prunable(
        &self,
        day: DayStart,
        limit: PageLimit,
    ) -> Result<Vec<RevocationSubject>, StoreError> {
        self.due(
            "select id from reg_revocation where prune_after <= ?1 order by prune_after, id limit ?2",
            to_vec(&day),
            limit,
            RevocationRow::TABLE,
        )
    }

    fn invitations_over(&self, day: DayStart, limit: PageLimit) -> Result<Vec<Hash48>, StoreError> {
        self.due(
            "select id from reg_invitation where over_from <= ?1 order by over_from, id limit ?2",
            to_vec(&day),
            limit,
            InvitationRow::TABLE,
        )
    }
}
