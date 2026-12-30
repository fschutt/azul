//! The state digest of the registry (planning/architecture.md section 5.9 "the checkpoint's hash of
//! the registry state", section 2.4 "an account moves to another group whole" and the leader's
//! divergence check; build unit S9, lane W1-S9a).
//!
//! Two digests, both SHA-384 ([`Hash48Writer`]) over the canonical bytes of the rows ([`crate::canon`]) in a
//! fixed order, so equal states give equal digests whatever order the rows were written in:
//!
//! - [`account_digest`] (domain `azlin-account-state-v1`): ONE account: its row, its members
//!   and devices in key order, the revocations tied to them, and its log lines in order
//!   (their content, not their positions: a log keeps the newest lines and the position is the
//!   store's own count). After the log come the account's user groups, their memberships and their
//!   policy patches, each in key order, behind a marker and only when the account has one of them:
//!   an account without groups keeps the digest it had before the groups existed. It does not
//!   change when another account changes. A revocation is tied to an account through its subject:
//!   a device row of the account, or a member of it; a key epoch is tied to
//!   none (DRIFT X-DELTA-W1S9A-13: a revocation row of a device whose row was deleted is not part of
//!   its account's digest or dump).
//! - [`registry_digest`] (domain `azlin-registry-state-v1`): the whole registry: the digest of
//!   every account in id order, every revocation, the anchors, the voters, the key epochs and the
//!   invitations (with a marker, and only when there is one). The
//!   checkpoint's state hash and the divergence check of S40. Behind the digest of an account stands
//!   the one of its signed log entries ([`crate::entries::entries_digest`]) with a marker of its own,
//!   and only when it has any. The rows about its spaces follow in the same way
//!   ([`crate::space_rows::space_rows_digest`]), and behind them the wrapped keys, the notes and the ways
//!   back of its team ([`crate::team_rows::team_rows_digest`]), and then its links and its file requests
//!   ([`crate::share_rows::share_rows_digest`]). At the end stand the rows about erased accounts
//!   ([`crate::erase_rows::erase_rows_digest`]), and everything that is left of each account that has a line and no row
//!   any more, so two servers that kept different entries of it do not have the same digest.
//!
//! Two things are not in it. The mark of a log without an entry ([`crate::entries::entries_digest`] says when there is one). And the rows of
//! an account that has neither a row nor a line about its erasure: no order leaves one behind, and nobody can ask for such an account.
//!
//! What is hashed is the domain, and then one part after the other, each behind its length. A section is one part
//! for each row, `0x01` and the row, and then the part `0x00`. The format is pinned by a golden digest: a change of
//! any field's encoding fails it.

use std::collections::BTreeSet;

use azlin_regbase::AccountId;
use azlin_seams::{Hash48, Hash48Writer};

use crate::canon::{Canon, Writer};
use crate::entries::entries_digest;
use crate::erase_rows::{each_erase_row, erase_rows_digest, EraseRow, EraseRowKey};
use crate::error::StoreError;
use crate::rows::{
    AccountRow, DeviceRow, GroupMemberRow, GroupPolicyRow, GroupRow, LogLine, MemberRow,
    RevocationRow, RevocationSubject,
};
use crate::share_rows::share_rows_digest;
use crate::space_rows::{space_rows_digest, Further};
use crate::store::{GroupMemberKey, KeyEpochKey, LogSeq, PageLimit, RegistryRead, PAGE_MAX};
use crate::sync_rows::sync_rows_digest;
use crate::team_rows::team_rows_digest;

/// The domain of the whole-registry digest.
pub const REGISTRY_STATE_DOMAIN: &str = "azlin-registry-state-v1";

/// The domain of the one-account digest.
pub const ACCOUNT_STATE_DOMAIN: &str = "azlin-account-state-v1";

/// The most rows of one table of one account a read collects: a larger account is `TooLarge`,
/// never truncated (planning/architecture.md section 1.4 rule 4).
pub const COLLECT_ROWS_MAX: usize = 1_000_000;

/// A row follows in a section.
const ROW_FOLLOWS: u8 = 1;

/// The end of a section.
const END_OF_SECTION: u8 = 0;

/// The three tables of the user groups follow the log (only when the account has a row in one of them).
const GROUPS_FOLLOW: u8 = 2;

/// The digest of the signed log entries of the account before it follows (only when it has one).
const ENTRIES_FOLLOW: u8 = 3;

/// The digest of the rows about the spaces of the account before it follows (only when it has one).
const SPACE_ROWS_FOLLOW: u8 = 4;

/// The digest of the rows beside the team log of the account before it follows (only when it has one).
const TEAM_ROWS_FOLLOW: u8 = 5;

/// The digest of the rows about the links and the file requests of the account before it follows (only when it has one).
const SHARE_ROWS_FOLLOW: u8 = 6;

/// The digest of the rows about the files and logs of the account before it follows (only when it has one).
const SYNC_ROWS_FOLLOW: u8 = 7;

/// The root key of the cluster and the newest map follow (only when the registry has taken a map).
const CLUSTER_FOLLOWS: u8 = 8;

/// The invitations follow (only when there is one).
const INVITATIONS_FOLLOW: u8 = 9;
/// The digest of the rows about erased accounts follows, behind everything else (only when there is one).
const ERASED_FOLLOW: u8 = 10;
/// The map keys follow, behind the newest map (only when there is one).
const MAP_KEYS_FOLLOW: u8 = 11;

/// Where the parts of a digest go: into the hash, or into a list for a test that wants to read them.
pub(crate) trait Sink {
    /// Takes the next part.
    fn put(&mut self, part: &[u8]);
}

impl Sink for Hash48Writer {
    fn put(&mut self, part: &[u8]) {
        self.part(part);
    }
}

impl Sink for Vec<Vec<u8>> {
    fn put(&mut self, part: &[u8]) {
        self.push(part.to_vec());
    }
}

/// Every row of a table that pages by `key_of`, in key order: pages of the largest size until a
/// short page. A page that does not advance is damage; more than [`COLLECT_ROWS_MAX`] rows is
/// `TooLarge`.
pub(crate) fn collect_pages<K, V>(
    mut fetch: impl FnMut(Option<&K>, PageLimit) -> Result<Vec<V>, StoreError>,
    key_of: impl Fn(&V) -> K,
) -> Result<Vec<V>, StoreError>
where
    K: Ord + Clone,
{
    let mut out: Vec<V> = Vec::new();
    let mut cursor: Option<K> = None;
    loop {
        let page = fetch(cursor.as_ref(), PageLimit::MAX)?;
        let last = page.last().map(&key_of);
        if let (Some(previous), Some(next)) = (&cursor, &last) {
            if next <= previous {
                return Err(StoreError::Corrupt("a page did not advance"));
            }
        }
        let done = page.len() < PAGE_MAX;
        out.extend(page);
        if out.len() > COLLECT_ROWS_MAX {
            return Err(StoreError::TooLarge("rows of a table"));
        }
        if done {
            return Ok(out);
        }
        cursor = last;
    }
}

/// Every row of one account (the account row, if there is one), in canonical order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountRows {
    pub(crate) account: Option<AccountRow>,
    pub(crate) members: Vec<MemberRow>,
    pub(crate) devices: Vec<DeviceRow>,
    pub(crate) revocations: Vec<RevocationRow>,
    pub(crate) log: Vec<LogLine>,
    pub(crate) groups: Vec<GroupRow>,
    pub(crate) group_members: Vec<GroupMemberRow>,
    pub(crate) group_policies: Vec<GroupPolicyRow>,
}

impl AccountRows {
    /// Whether the account has a row in any of the three tables of the user groups.
    pub(crate) fn has_groups(&self) -> bool {
        !self.groups.is_empty() || !self.group_members.is_empty() || !self.group_policies.is_empty()
    }
}

/// Reads every row of one account through the bounded pages of `r`.
pub(crate) fn collect_account(
    r: &impl RegistryRead,
    id: &AccountId,
) -> Result<AccountRows, StoreError> {
    let account = r.account(id)?;
    let members = collect_pages(
        |after, limit| r.members_page(id, after, limit),
        |row| row.member,
    )?;
    let devices = collect_pages(
        |after, limit| r.devices_page(id, after, limit),
        |row| row.device,
    )?;

    // the revocations tied to the account's devices and members
    let mut subjects: BTreeSet<RevocationSubject> = BTreeSet::new();
    for row in &devices {
        subjects.insert(RevocationSubject::Device(row.device));
    }
    for row in &members {
        subjects.insert(RevocationSubject::Member(*id, row.member));
    }
    let mut revocations = Vec::new();
    for subject in &subjects {
        if let Some(row) = r.revocation(subject)? {
            revocations.push(row);
        }
    }

    // the log, oldest first
    let mut log: Vec<LogLine> = Vec::new();
    let mut after: Option<LogSeq> = None;
    loop {
        let page = r.log_page(id, after, PageLimit::MAX)?;
        let last = page.last().map(|line| line.seq);
        if let (Some(previous), Some(next)) = (after, last) {
            if next <= previous {
                return Err(StoreError::Corrupt("a page did not advance"));
            }
        }
        let done = page.len() < PAGE_MAX;
        log.extend(page.into_iter().map(|line| line.line));
        if log.len() > COLLECT_ROWS_MAX {
            return Err(StoreError::TooLarge("log lines"));
        }
        if done {
            break;
        }
        after = last;
    }

    // the user groups, their memberships and their policy patches
    let groups = collect_pages(
        |after, limit| r.groups_page(id, after, limit),
        |row| row.group,
    )?;
    let group_members = collect_pages(
        |after, limit| r.group_members_page(id, after, limit),
        GroupMemberKey::of,
    )?;
    let group_policies = collect_pages(
        |after, limit| r.group_policies_page(id, after, limit),
        |row| row.group,
    )?;
    Ok(AccountRows {
        account,
        members,
        devices,
        revocations,
        log,
        groups,
        group_members,
        group_policies,
    })
}

/// A section: `0x01` and the row, for every row, then `0x00`.
fn section<T: Canon>(sink: &mut impl Sink, rows: &[T]) {
    let mut w = Writer::new();
    for row in rows {
        w.u8(ROW_FOLLOWS);
        row.put(&mut w);
        sink.put(w.as_bytes());
        w.clear();
    }
    sink.put(&[END_OF_SECTION]);
}

/// The parts of one account's digest.
pub(crate) fn write_account(sink: &mut impl Sink, id: &AccountId, rows: &AccountRows) {
    let mut w = Writer::new();
    id.put(&mut w);
    match &rows.account {
        Some(account) => {
            w.u8(ROW_FOLLOWS);
            account.put(&mut w);
        }
        None => w.u8(END_OF_SECTION),
    }
    sink.put(w.as_bytes());
    section(sink, &rows.members);
    section(sink, &rows.devices);
    section(sink, &rows.revocations);
    section(sink, &rows.log);
    if rows.has_groups() {
        sink.put(&[GROUPS_FOLLOW]);
        section(sink, &rows.groups);
        section(sink, &rows.group_members);
        section(sink, &rows.group_policies);
    }
}

/// The digest of an account's rows as collected.
pub(crate) fn digest_of_rows(id: &AccountId, rows: &AccountRows) -> Hash48 {
    let mut hash = Hash48Writer::new(ACCOUNT_STATE_DOMAIN);
    write_account(&mut hash, id, rows);
    hash.finish()
}

/// The digest of one account: its rows, the revocations tied to them and its log (see the module
/// documentation). An account that does not exist has a digest too (of nothing): it differs from
/// the digest of any account that does.
///
/// Implements planning/architecture.md section 2.4 (an account moves whole, and the receiving group
/// compares the digest of what it imported).
///
/// Caller: `dump_account`, `registry_digest`; S34b (`RegistryPart::digest`).
pub fn account_digest(r: &impl RegistryRead, id: &AccountId) -> Result<Hash48, StoreError> {
    let rows = collect_account(r, id)?;
    Ok(digest_of_rows(id, &rows))
}

/// The digests of the rows of an account that stand beside its own tables, each behind its marker.
fn write_rows_beside(
    r: &impl RegistryRead,
    sink: &mut impl Sink,
    account: &AccountId,
) -> Result<(), StoreError> {
    if let Some(entries) = entries_digest(r, account)? {
        sink.put(&[ENTRIES_FOLLOW]);
        sink.put(entries.as_bytes());
    }
    if let Some(rows) = space_rows_digest(r, account)? {
        sink.put(&[SPACE_ROWS_FOLLOW]);
        sink.put(rows.as_bytes());
    }
    if let Some(rows) = team_rows_digest(r, account)? {
        sink.put(&[TEAM_ROWS_FOLLOW]);
        sink.put(rows.as_bytes());
    }
    if let Some(rows) = share_rows_digest(r, account)? {
        sink.put(&[SHARE_ROWS_FOLLOW]);
        sink.put(rows.as_bytes());
    }
    if let Some(rows) = sync_rows_digest(r, account)? {
        sink.put(&[SYNC_ROWS_FOLLOW]);
        sink.put(rows.as_bytes());
    }
    Ok(())
}

/// One account in the digest of the whole registry: the digest of its own tables, and those of the rows beside them.
fn write_whole_account(
    r: &impl RegistryRead,
    sink: &mut impl Sink,
    account: &AccountId,
) -> Result<(), StoreError> {
    let digest = account_digest(r, account)?;
    sink.put(&[ROW_FOLLOWS]);
    sink.put(account.as_bytes());
    sink.put(digest.as_bytes());
    write_rows_beside(r, sink, account)
}

/// The rows about erased accounts, and what is left of an account that is gone, such as the entries of its team log. It has no row of its own
/// any more, so the accounts before do not cover it. Its people, devices and groups should be gone too: the digest reads them all the same, so
/// a server on which one of them stayed is found.
fn write_erased(r: &impl RegistryRead, sink: &mut impl Sink) -> Result<(), StoreError> {
    let Some(rows) = erase_rows_digest(r)? else {
        return Ok(());
    };
    sink.put(&[ERASED_FOLLOW]);
    sink.put(rows.as_bytes());
    each_erase_row(r, EraseRowKey::FIRST, |row| {
        let EraseRow::Line(line) = row else {
            return Ok(Further::Enough);
        };
        if r.account(&line.account)?.is_none() {
            write_whole_account(r, sink, &line.account)?;
        }
        Ok::<Further, StoreError>(Further::Yes)
    })?;
    sink.put(&[END_OF_SECTION]);
    Ok(())
}

/// The parts of the whole registry's digest.
fn write_registry(r: &impl RegistryRead, sink: &mut impl Sink) -> Result<(), StoreError> {
    // the accounts, one digest each, in id order
    let mut after: Option<AccountId> = None;
    loop {
        let page = r.accounts_page(after.as_ref(), PageLimit::MAX)?;
        let last = page.last().map(|row| row.account);
        if let (Some(previous), Some(next)) = (after, last) {
            if next <= previous {
                return Err(StoreError::Corrupt("a page did not advance"));
            }
        }
        let done = page.len() < PAGE_MAX;
        for row in &page {
            write_whole_account(r, sink, &row.account)?;
        }
        if done {
            break;
        }
        after = last;
    }
    sink.put(&[END_OF_SECTION]);

    // every revocation, in subject order
    let revocations = collect_pages(
        |after, limit| r.revocations_page(after, limit),
        |row| row.subject,
    )?;
    section(sink, &revocations);

    // the replicated key state: anchors and voters, then the key epochs
    let mut w = Writer::new();
    r.anchors()?.put(&mut w);
    r.voters()?.put(&mut w);
    if let Some(issuer) = r.issuer()? {
        w.u8(CLUSTER_FOLLOWS);
        issuer.put(&mut w);
        r.taken_map()?.put(&mut w);
    }
    let map_keys = r.map_keys()?;
    if !map_keys.is_empty() {
        w.u8(MAP_KEYS_FOLLOW);
        map_keys.put(&mut w);
    }
    sink.put(w.as_bytes());
    let keys = collect_pages(
        |after, limit| r.key_epochs_page(after, limit),
        KeyEpochKey::of,
    )?;
    section(sink, &keys);

    let invitations = collect_pages(
        |after, limit| r.invitations_page(after, limit),
        |row| row.secret_hash,
    )?;
    if !invitations.is_empty() {
        sink.put(&[INVITATIONS_FOLLOW]);
        section(sink, &invitations);
    }
    write_erased(r, sink)
}

/// The digest of the whole registry state: every account's digest in id order, every revocation,
/// the anchors, the voters, the key epochs and the invitations, under the domain `azlin-registry-state-v1`.
///
/// Implements planning/architecture.md section 5.9 (the checkpoint's "hash of the registry
/// state") and section 2.4 (S40's divergence check between voters).
///
/// Caller: the checkpoint writer and the divergence check (S40a, S9i), `Fixture` and the tests of
/// every registry lane (determinism of an apply).
pub fn registry_digest(r: &impl RegistryRead) -> Result<Hash48, StoreError> {
    let mut hash = Hash48Writer::new(REGISTRY_STATE_DOMAIN);
    write_registry(r, &mut hash)?;
    Ok(hash.finish())
}

/// The parts that [`registry_digest`] hashes, for a test that reads them.
///
/// Seam: the test of the digest format (S9A-08) and `Fixture`.
#[cfg(any(test, feature = "testkit"))]
pub fn registry_parts(r: &impl RegistryRead) -> Result<Vec<Vec<u8>>, StoreError> {
    let mut parts: Vec<Vec<u8>> = Vec::new();
    write_registry(r, &mut parts)?;
    Ok(parts)
}
