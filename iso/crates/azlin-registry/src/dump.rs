//! Moving an account out of a metadata group and into another (planning/architecture.md section 2.4: "an account moves to another group
//! whole").
//!
//! [`dump_account`] reads every row of one account and gives them with a hash over all of them. [`load_dump`] checks the hash, that every row
//! belongs to the account, that no signed log has a gap, and that the group has nothing of the account yet. Then it writes the rows in ONE
//! commit. A dump has one canonical byte form ([`AccountDump::to_bytes`] and the strict [`AccountDump::from_bytes`]), so a byte that was
//! changed anywhere is found.
//!
//! What a dump holds: each table that has rows of the account. These are its own row with the setup of the password login (section 5.3: "it
//! moves with the account"), its members and devices with their revocations, its log lines, its user groups, the signed entries of its team log
//! and of the member lists of its spaces with their marks, and the rows about its spaces, its team, its links and its files.
//!
//! What a dump does not hold: the tables of the objects themselves (they are a part of their own, with the bytes), and what belongs to the
//! group and not to an account, such as the keys of the group and the invitations that nobody has taken.
//!
//! *Example.* A company moves, and the entries of its team log stay behind. Every device that has seen the log would find an account without a
//! first entry in the new group, and would take it for a forged one. So the log travels with the members, or the account does not move.

use std::collections::BTreeSet;
use std::ops::Bound;

use azlin_erasure::Standing;
use azlin_regbase::{AccountId, SpaceId};
use azlin_seams::{hash48, Hash48};

use crate::canon::{Canon, Reader, Writer};
use crate::digest::collect_account;
use crate::entries::{EntriesLimit, EntryKey, EntryRow, LogMark, LogOf};
use crate::erase_rows::standing_of;
use crate::error::{CanonError, DumpError, StoreError};
use crate::rows::{
    AccountRow, DeviceRow, GroupMemberRow, GroupPolicyRow, GroupRow, LogLine, MemberRow,
    RevocationRow, RevocationSubject,
};
use crate::share_rows::{each_share_row, ShareFact, ShareRowOf};
use crate::space_rows::{each_space_row, Further, SpaceFact, SpaceRowKey, SpaceRowOf};
use crate::store::{Change, PageLimit, RegistryRead, RegistryStore};
use crate::sync_rows::{each_sync_row, GoOn, SyncRow, SyncRowKey};
use crate::team_rows::{each_team_row, TeamRowKey, TeamRowOf};

/// The first bytes of a dump's byte form: its format and version. There is one form, whatever the account has.
pub const DUMP_MAGIC: &str = "azlin-account-dump-v3";

/// What the hash over a dump begins with.
const DUMP_HASH_DOMAIN: &str = "azlin-account-dump-hash-v1";

/// The longest magic a reader accepts.
const MAGIC_MAX_LEN: usize = 64;

/// The most signed entries with which an account moves in one piece. An entry of a normal day has about 10 KB, so these are about 100 MB. An
/// account with more of them needs a move that copies page after page.
pub const DUMP_ENTRIES_MOST: usize = 10_000;

/// The most bytes of all rows of a dump. A single entry can have a megabyte, and a program that holds ten thousand of those is stopped by its
/// system before the account has moved.
pub const DUMP_BYTES_MOST: usize = 256 * 1024 * 1024;

/// Every row of one account and the hash over them.
///
/// Implements planning/architecture.md section 2.4 (the account move exports "the account's rows
/// ... with a hash of the exported state").
///
/// Caller: `dump_account`, `load_dump`; S34b (`RegistryPart`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountDump {
    /// The account's row.
    pub account: AccountRow,
    /// Its members, in member-id order.
    pub members: Vec<MemberRow>,
    /// Its devices, in device-id order.
    pub devices: Vec<DeviceRow>,
    /// The revocations tied to its devices and members, in subject order.
    pub revocations: Vec<RevocationRow>,
    /// Its log lines, oldest first.
    pub log: Vec<LogLine>,
    /// Its user groups, in group-id order.
    pub groups: Vec<GroupRow>,
    /// Its memberships in the user groups, in (group, member) order.
    pub group_members: Vec<GroupMemberRow>,
    /// Its policy patches of the user groups, in group-id order.
    pub group_policies: Vec<GroupPolicyRow>,
    /// The entries of its team log, then the ones of the member list of each space.
    pub entries: Vec<EntryRow>,
    /// How far the rows follow each of these logs, in the same order.
    pub marks: Vec<LogMark>,
    /// The rows about its spaces, in the order of their keys. The row that says what a space is comes before the others about it.
    pub space_rows: Vec<SpaceRowOf>,
    /// The rows beside its team log: wrapped keys, notes, ways back.
    pub team_rows: Vec<TeamRowOf>,
    /// The rows about its links and file requests. The row that says what one is comes before the others about it.
    pub share_rows: Vec<ShareRowOf>,
    /// The rows about its files, logs, locks and restores.
    pub sync_rows: Vec<SyncRow>,
    /// The hash over all of the above.
    pub digest: Hash48,
}

impl AccountDump {
    /// Everything but the hash. The list of the tables has no `..`, so a table that is added later does not compile before it has a line here.
    fn put_rows(&self, w: &mut Writer) {
        let AccountDump {
            account,
            members,
            devices,
            revocations,
            log,
            groups,
            group_members,
            group_policies,
            entries,
            marks,
            space_rows,
            team_rows,
            share_rows,
            sync_rows,
            digest: _,
        } = self;
        w.blob(DUMP_MAGIC.as_bytes());
        account.put(w);
        members.put(w);
        devices.put(w);
        revocations.put(w);
        log.put(w);
        groups.put(w);
        group_members.put(w);
        group_policies.put(w);
        entries.put(w);
        marks.put(w);
        space_rows.put(w);
        team_rows.put(w);
        share_rows.put(w);
        sync_rows.put(w);
    }

    /// The hash over the rows of this dump (what `digest` must equal).
    #[must_use]
    pub fn rows_digest(&self) -> Hash48 {
        let mut w = Writer::new();
        self.put_rows(&mut w);
        hash48(DUMP_HASH_DOMAIN, &[w.as_bytes()])
    }

    /// The canonical byte form: the magic, the account row, the other tables, and the hash.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::new();
        self.put_rows(&mut w);
        w.raw(self.digest.as_bytes());
        w.into_bytes()
    }

    /// The dump of canonical bytes. Strict: all bytes are read, none is left, and every value is in
    /// its canonical form. It does NOT check the hash (that is [`load_dump`]'s).
    ///
    /// # Errors
    ///
    /// [`DumpError::Malformed`].
    pub fn from_bytes(bytes: &[u8]) -> Result<AccountDump, DumpError> {
        let mut r = Reader::new(bytes);
        if r.blob(MAGIC_MAX_LEN)? != DUMP_MAGIC.as_bytes() {
            return Err(DumpError::Malformed(CanonError::BadValue("dump magic")));
        }
        let dump = AccountDump {
            account: AccountRow::get(&mut r)?,
            members: Vec::get(&mut r)?,
            devices: Vec::get(&mut r)?,
            revocations: Vec::get(&mut r)?,
            log: Vec::get(&mut r)?,
            groups: Vec::get(&mut r)?,
            group_members: Vec::get(&mut r)?,
            group_policies: Vec::get(&mut r)?,
            entries: Vec::get(&mut r)?,
            marks: Vec::get(&mut r)?,
            space_rows: Vec::get(&mut r)?,
            team_rows: Vec::get(&mut r)?,
            share_rows: Vec::get(&mut r)?,
            sync_rows: Vec::get(&mut r)?,
            digest: Hash48::from_bytes(r.array::<48>()?),
        };
        r.finish()?;
        Ok(dump)
    }

    /// The changes that write the rows, in an order that a store takes: the first row of a space or of a link comes before the others about
    /// it, and the entries of a log come one after the other. It names every table, like [`AccountDump::put_rows`].
    pub(crate) fn changes(&self) -> Vec<Change> {
        let AccountDump {
            account,
            members,
            devices,
            revocations,
            log,
            groups,
            group_members,
            group_policies,
            entries,
            marks,
            space_rows,
            team_rows,
            share_rows,
            sync_rows,
            digest: _,
        } = self;
        let mut changes = vec![Change::PutAccount(account.clone())];
        changes.extend(members.iter().cloned().map(Change::PutMember));
        changes.extend(devices.iter().cloned().map(Change::PutDevice));
        changes.extend(revocations.iter().cloned().map(Change::PutRevocation));
        changes.extend(log.iter().cloned().map(Change::AppendLog));
        changes.extend(groups.iter().cloned().map(Change::PutGroup));
        changes.extend(group_members.iter().cloned().map(Change::PutGroupMember));
        changes.extend(group_policies.iter().cloned().map(Change::PutGroupPolicy));
        changes.extend(entries.iter().cloned().map(Change::AddEntry));
        changes.extend(marks.iter().cloned().map(Change::PutLogMark));
        changes.extend(space_rows.iter().cloned().map(Change::PutSpaceRow));
        changes.extend(team_rows.iter().cloned().map(Change::PutTeamRow));
        changes.extend(share_rows.iter().cloned().map(Change::PutShareRow));
        changes.extend(sync_rows.iter().cloned().map(Change::PutSyncRow));
        changes
    }

    /// Whether the rows are those of one whole account. The group that gives the account away asks this too: damage is found where the rows
    /// still are, and not in the other group.
    fn check(&self) -> Result<(), DumpError> {
        if self.entries.len() > DUMP_ENTRIES_MOST {
            return Err(DumpError::TooManyEntries {
                most: DUMP_ENTRIES_MOST,
            });
        }
        if !self.belongs_together() {
            return Err(DumpError::ForeignRow);
        }
        if !logs_are_whole(&self.entries, &self.marks) {
            return Err(DumpError::BrokenLog);
        }
        Ok(())
    }

    /// Whether each row names this account, and each row about a space one of the spaces of this dump.
    fn belongs_together(&self) -> bool {
        let id = self.account.account;
        let mut spaces: BTreeSet<SpaceId> = BTreeSet::new();
        for row in &self.space_rows {
            if let SpaceFact::Now(now) = &row.fact {
                if now.account != id {
                    return false;
                }
                spaces.insert(now.space);
            }
        }
        let has = |space: &SpaceId| spaces.contains(space);
        let has_log = |log: &LogOf| match log {
            LogOf::Team => true,
            LogOf::Space(space) => has(space),
        };
        self.members.iter().all(|row| row.account == id)
            && self.devices.iter().all(|row| row.account == id)
            && self.revocations.iter().all(|row| self.revokes_here(row))
            && self.log.iter().all(|row| row.account == id)
            && self.groups.iter().all(|row| row.account == id)
            && self.group_members.iter().all(|row| row.account == id)
            && self.group_policies.iter().all(|row| row.account == id)
            && self
                .entries
                .iter()
                .all(|row| row.account == id && has_log(&row.key.log))
            && self
                .marks
                .iter()
                .all(|mark| mark.account == id && has_log(&mark.log))
            && self
                .space_rows
                .iter()
                .all(|row| row.account == id && has(&space_of(&row.fact)))
            && self.team_rows.iter().all(|row| row.account == id)
            && self.share_rows.iter().all(|row| {
                row.account == id
                    && match &row.fact {
                        ShareFact::Link(link) => has(&link.space()),
                        ShareFact::Request(request) => has(&request.space),
                        // They name no space. A store takes them only behind the row of their link or request.
                        ShareFact::Used(..)
                        | ShareFact::Block(_)
                        | ShareFact::Replaced(_)
                        | ShareFact::Name(_)
                        | ShareFact::Here(_)
                        | ShareFact::Gone(_) => true,
                    }
            })
            && self.sync_rows.iter().all(|row| {
                row.account == id
                    && match row.key() {
                        SyncRowKey::Of(space, _) => has(&space),
                        SyncRowKey::Account
                        | SyncRowKey::Person(_)
                        | SyncRowKey::Restores
                        | SyncRowKey::Signed(_)
                        | SyncRowKey::OfTeam(_) => true,
                    }
            })
    }

    /// Whether a revocation row belongs to the dump's account: its subject is one of the dump's
    /// devices, or a member of the account.
    fn revokes_here(&self, row: &RevocationRow) -> bool {
        match row.subject {
            RevocationSubject::Device(id) => self.devices.iter().any(|device| device.device == id),
            RevocationSubject::Member(account, _) => account == self.account.account,
            RevocationSubject::KeyEpoch(..) => false,
        }
    }
}

const fn space_of(fact: &SpaceFact) -> SpaceId {
    match fact {
        SpaceFact::Now(now) => now.space,
        SpaceFact::Root(space)
        | SpaceFact::Grant(space, _)
        | SpaceFact::Key(space, _)
        | SpaceFact::Took(space, _)
        | SpaceFact::Moved(space, _) => *space,
    }
}

/// Whether the entries of each log follow one another from the first one on, and end where the mark of the log says.
///
/// *Example.* Entry 7 of a member list says that Mallory is out. Without it the entries 1 to 6 and 8 still look like a log, and the rows
/// next to them still say that he is out. But the next server that reads the list from its start lets him in again.
fn logs_are_whole(entries: &[EntryRow], marks: &[LogMark]) -> bool {
    let mut marks = marks.iter();
    let whole = entries
        .chunk_by(|one, next| one.key.log == next.key.log)
        .all(|log| {
            let mut expected = log.first().map(|row| EntryKey::first_of(row.key.log));
            let mut end: Option<LogMark> = None;
            for row in log {
                if expected != Some(row.key) {
                    return false;
                }
                expected = row.key.next();
                end = Some(LogMark::after(end.as_ref(), row, None));
            }
            end.zip(marks.next())
                .is_some_and(|(end, mark)| end.log == mark.log && end.run == mark.run)
        });
    whole && marks.next().is_none()
}

/// How many bytes the rows may still have while they are read.
struct Room {
    most: usize,
    left: usize,
    row: Writer,
}

impl Room {
    fn new(most: usize) -> Room {
        Room {
            most,
            left: most,
            row: Writer::new(),
        }
    }

    fn takes(&mut self, row: &impl Canon) -> Result<(), DumpError> {
        self.row.clear();
        row.put(&mut self.row);
        let left = self.left.checked_sub(self.row.as_bytes().len());
        self.left = left.ok_or(DumpError::TooLong { most: self.most })?;
        Ok(())
    }

    fn takes_all(&mut self, rows: &[impl Canon]) -> Result<(), DumpError> {
        rows.iter().try_for_each(|row| self.takes(row))
    }
}

/// The entries of all signed logs of an account, the team log first, and the mark of each log.
fn logs_of(
    r: &impl RegistryRead,
    id: &AccountId,
    room: &mut Room,
) -> Result<(Vec<EntryRow>, Vec<LogMark>), DumpError> {
    let mut entries: Vec<EntryRow> = Vec::new();
    let mut logs: BTreeSet<LogOf> = BTreeSet::new();
    let mut next = Some(EntryKey::first_of(LogOf::Team));
    while let Some(from) = next {
        let page = r.entries_page(id, &from, EntriesLimit::MAX)?;
        let full = page.len() == EntriesLimit::MAX.get();
        for row in page {
            let before = entries.last().map(|before| before.key);
            if row.key < from || before.is_some_and(|before| row.key <= before) {
                return Err(StoreError::Corrupt("a page of entries did not advance").into());
            }
            if entries.len() == DUMP_ENTRIES_MOST {
                return Err(DumpError::TooManyEntries {
                    most: DUMP_ENTRIES_MOST,
                });
            }
            room.takes(&row)?;
            logs.insert(row.key.log);
            entries.push(row);
        }
        next = if full {
            entries.last().and_then(|last| last.key.next())
        } else {
            None
        };
    }
    let mut marks = Vec::new();
    for log in &logs {
        marks.extend(r.log_mark(id, log)?);
    }
    Ok((entries, marks))
}

/// Every row of one account, with the hash over what was read. It is complete whatever the number of rows, or it is an error.
///
/// Implements planning/architecture.md section 2.4 ("exports the account's rows").
///
/// # Errors
///
/// [`DumpError::NotFound`] when there is no such account, [`DumpError::Erased`] when it was erased or its deletion is under way,
/// [`DumpError::TooManyEntries`] and [`DumpError::TooLong`] when it is too large to move in one piece, [`DumpError::ForeignRow`] and
/// [`DumpError::BrokenLog`] when its rows are damaged, and `Store` for a failed read.
///
/// Caller: S34b (the registry's part of an account move, `RegistryPart::export`).
pub fn dump_account(r: &impl RegistryRead, id: &AccountId) -> Result<AccountDump, DumpError> {
    dump_within(r, id, DUMP_BYTES_MOST)
}

/// [`dump_account`] with another number of bytes.
pub(crate) fn dump_within(
    r: &impl RegistryRead,
    id: &AccountId,
    most: usize,
) -> Result<AccountDump, DumpError> {
    not_erased(r, id)?;
    let rows = collect_account(r, id)?;
    let account = rows.account.ok_or(DumpError::NotFound)?;
    let mut room = Room::new(most);
    room.takes(&account)?;
    room.takes_all(&rows.members)?;
    room.takes_all(&rows.devices)?;
    room.takes_all(&rows.revocations)?;
    room.takes_all(&rows.log)?;
    room.takes_all(&rows.groups)?;
    room.takes_all(&rows.group_members)?;
    room.takes_all(&rows.group_policies)?;
    let (entries, marks) = logs_of(r, id, &mut room)?;

    let mut space_rows = Vec::new();
    each_space_row(r, id, SpaceRowKey::Root, |row| {
        room.takes(&row)?;
        space_rows.push(row);
        Ok::<Further, DumpError>(Further::Yes)
    })?;
    let mut team_rows = Vec::new();
    each_team_row(r, id, TeamRowKey::FIRST, |row| {
        room.takes(&row)?;
        team_rows.push(row);
        Ok::<Further, DumpError>(Further::Yes)
    })?;
    let mut share_rows = Vec::new();
    each_share_row(r, id, Bound::Unbounded, |row| {
        room.takes(&row)?;
        share_rows.push(row);
        Ok::<Further, DumpError>(Further::Yes)
    })?;
    let mut sync_rows = Vec::new();
    each_sync_row(r, id, SyncRowKey::Account, |row| {
        room.takes(&row)?;
        sync_rows.push(row);
        Ok::<GoOn, DumpError>(GoOn::Yes)
    })?;

    let mut dump = AccountDump {
        account,
        members: rows.members,
        devices: rows.devices,
        revocations: rows.revocations,
        log: rows.log,
        groups: rows.groups,
        group_members: rows.group_members,
        group_policies: rows.group_policies,
        entries,
        marks,
        space_rows,
        team_rows,
        share_rows,
        sync_rows,
        digest: Hash48::ZERO,
    };
    dump.check()?;
    dump.digest = dump.rows_digest();
    Ok(dump)
}

/// An account with a line in the journal does not move: in a group without that line it would be there again.
fn not_erased(r: &impl RegistryRead, id: &AccountId) -> Result<(), DumpError> {
    match standing_of(r, *id)? {
        Standing::NotErased => Ok(()),
        Standing::Erasing | Standing::SetAside | Standing::Gone => Err(DumpError::Erased),
    }
}

/// Whether the store has anything of the account already, or one of its devices under another account.
fn is_there(r: &impl RegistryRead, dump: &AccountDump) -> Result<bool, StoreError> {
    let id = &dump.account.account;
    let entry = EntriesLimit::new(1)?;
    let of_the_account = [
        r.account(id)?.is_some(),
        !r.members_page(id, None, PageLimit::ONE)?.is_empty(),
        !r.devices_page(id, None, PageLimit::ONE)?.is_empty(),
        !r.log_page(id, None, PageLimit::ONE)?.is_empty(),
        !r.groups_page(id, None, PageLimit::ONE)?.is_empty(),
        !r.group_members_page(id, None, PageLimit::ONE)?.is_empty(),
        !r.group_policies_page(id, None, PageLimit::ONE)?.is_empty(),
        !r.entries_page(id, &EntryKey::first_of(LogOf::Team), entry)?
            .is_empty(),
        !r.space_rows_page(id, &SpaceRowKey::Root, entry)?.is_empty(),
        !r.team_rows_page(id, &TeamRowKey::FIRST, entry)?.is_empty(),
        !r.share_rows_page(id, Bound::Unbounded, entry)?.is_empty(),
        !r.sync_rows_page(id, &SyncRowKey::Account, PageLimit::ONE)?
            .is_empty(),
    ];
    if of_the_account.contains(&true) {
        return Ok(true);
    }
    for mark in &dump.marks {
        if r.log_mark(id, &mark.log)?.is_some() {
            return Ok(true);
        }
    }
    for row in &dump.devices {
        if r.device(&row.device)?.is_some() {
            return Ok(true);
        }
    }
    for row in &dump.revocations {
        if r.revocation(&row.subject)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Writes a dump into a store, all rows in ONE commit. When it is refused, nothing was written: no row that stands is ever replaced.
///
/// Implements planning/architecture.md section 2.4 (the receiving group recomputes the digest and
/// refuses any difference).
///
/// # Errors
///
/// [`DumpError::DigestMismatch`] when the rows were changed on their way, [`DumpError::ForeignRow`] for a row of another account,
/// [`DumpError::BrokenLog`] for a signed log with a gap or another end than its mark, [`DumpError::TooManyEntries`],
/// [`DumpError::Erased`] when this group erased the account, and [`DumpError::Exists`] when it has anything of the account. The commit
/// itself refuses a space or a link that another account has, or had before it was erased ([`StoreError::NotItsSpace`],
/// [`StoreError::NotItsShare`]).
///
/// Caller: S34b (the registry's part of an account move, `RegistryPart::import`).
pub fn load_dump(w: &mut impl RegistryStore, dump: &AccountDump) -> Result<(), DumpError> {
    if dump.rows_digest() != dump.digest {
        return Err(DumpError::DigestMismatch);
    }
    dump.check()?;
    not_erased(&*w, &dump.account.account)?;
    if is_there(&*w, dump)? {
        return Err(DumpError::Exists);
    }
    w.commit(&dump.changes())?;
    Ok(())
}
