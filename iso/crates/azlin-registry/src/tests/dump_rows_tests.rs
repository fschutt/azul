//! What an account takes along when it moves to another group, table by table, and what keeps it from moving.

use azlin_chain::{ChainId, Head};
use azlin_erasure::Erased;
use azlin_keys::{ChainSeq, Epoch, KeyId, UnixTime};
use azlin_regbase::{
    AccountId, AccountKind, AccountRole, DayStart, DeviceId, MemberId, SmallText, SpaceId,
    UserGroupId,
};
use azlin_requests::Counted;
use azlin_seams::{ByteCount, Hash48, RestoreEpoch};
use azlin_spaces::{
    Deletes, Grant, GrantRole, GrantState, Grantee, HistoryDays, HistoryMode, LockDays, LockRule,
    Payer, Source, SpaceKind, SpaceRow,
};
use azlin_teamlog::EntitlementVersion;
use azlin_wire::values::{Envelope, SealedNote};
use azlin_wire::verbs::{Audience, KeyOf, LinkKind, WrapKind, WrappedKey};

use crate::damaged::Called;
use crate::digest::registry_digest;
use crate::dump::{dump_account, dump_within, load_dump, AccountDump, DUMP_ENTRIES_MOST};
use crate::entries::{EntryKey, EntryRow, LogMark, LogOf};
use crate::erase_rows::EraseRow;
use crate::error::{DumpError, StoreError};
use crate::policy::PolicyRest;
use crate::rows::{
    DeviceState, GroupKind, GroupMemberRow, GroupPolicyRow, GroupRole, GroupRow, GroupState,
    LogAction, LogLine, MemberState, RevocationRow, RevocationSubject, RevokeReason,
};
use crate::share_rows::{example, RequestNow, ShareFact, ShareRowOf};
use crate::space_rows::{KeyFor, KeyRow, SpaceFact, SpaceRowOf};
use crate::store::{Change, MemRegistry, RegistryStore};
use crate::sync_rows::{AccountUses, SignedRow, SpaceSync, SyncFact, SyncRow};
use crate::team_rows::{TeamFact, TeamRowOf};
use crate::testkit::{FaultyRead, Fixture};

const ANNA: AccountId = AccountId::from_bytes([0xa1; 16]);
const OWNER: MemberId = MemberId::from_bytes([0xa2; 16]);
const PHONE: DeviceId = DeviceId::from_bytes([0xa3; 16]);
const MALLORY: AccountId = AccountId::from_bytes([0xb1; 16]);
const SALES: UserGroupId = UserGroupId::from_bytes([0xa4; 16]);
/// The space of the link in `example`.
const PHOTOS: SpaceId = SpaceId::from_bytes([2; 16]);

closed_enum! {
    /// The tables with rows of an account.
    Table, "table of an account", {
        Account = 0 => "account",
        Member = 1 => "member",
        Device = 2 => "device",
        Revocation = 3 => "revocation",
        LogLine = 4 => "log line",
        Group = 5 => "group",
        GroupMember = 6 => "group member",
        GroupPolicy = 7 => "group policy",
        Entry = 8 => "entry",
        Mark = 9 => "mark",
        Space = 10 => "space row",
        Team = 11 => "team row",
        Share = 12 => "share row",
        Sync = 13 => "sync row",
    }
}

/// Where a row stays or goes when an account moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goes {
    /// It moves with the account, in the dump.
    Along(Table),
    /// It moves with the bytes of the objects, in a part of its own.
    WithTheObjects,
    /// It belongs to the group.
    Stays,
    /// It is no row. It takes one away.
    IsNoRow,
}

/// Whoever adds a table comes by here, because this does not compile without the new change. When the rows are those of an account, the table
/// gets a name in [`Table`], and [`every_table_of_an_account_moves`] asks for it in a dump.
fn goes(change: &Change) -> Goes {
    match change {
        Change::PutAccount(_) => Goes::Along(Table::Account),
        Change::PutMember(_) => Goes::Along(Table::Member),
        Change::PutDevice(_) => Goes::Along(Table::Device),
        Change::PutRevocation(_) => Goes::Along(Table::Revocation),
        Change::AppendLog(_) => Goes::Along(Table::LogLine),
        Change::PutGroup(_) => Goes::Along(Table::Group),
        Change::PutGroupMember(_) => Goes::Along(Table::GroupMember),
        Change::PutGroupPolicy(_) => Goes::Along(Table::GroupPolicy),
        Change::AddEntry(_) => Goes::Along(Table::Entry),
        Change::PutLogMark(_) => Goes::Along(Table::Mark),
        Change::PutSpaceRow(_) => Goes::Along(Table::Space),
        Change::PutTeamRow(_) => Goes::Along(Table::Team),
        Change::PutShareRow(_) => Goes::Along(Table::Share),
        Change::PutSyncRow(_) => Goes::Along(Table::Sync),
        Change::ChangeObject(_) => Goes::WithTheObjects,
        // An invitation is found by its secret and by nobody's number. An account with a line in the journal does not move at all.
        Change::PutInvitation(_)
        | Change::PutEraseRow(_)
        | Change::PutAnchors(_)
        | Change::PutVoters(_)
        | Change::PutIssuer(_)
        | Change::PutTakenMap(_)
        | Change::AddMapKey(_)
        | Change::PutKeyEpoch(_) => Goes::Stays,
        Change::DeleteRevocation(_)
        | Change::DeleteInvitation(_)
        | Change::DeleteKeyEpoch(_)
        | Change::DeleteGroupMember { .. }
        | Change::DeleteGroupPolicy { .. }
        | Change::DropSpaceRow { .. }
        | Change::DropTeamRow { .. }
        | Change::DropShareRow { .. }
        | Change::DropSyncRow { .. }
        | Change::DropEraseRow { .. }
        | Change::TakeOut(_) => Goes::IsNoRow,
    }
}

// ---- an account with rows in every table ----

fn at(day: u64) -> UnixTime {
    UnixTime::from_secs(1_800_057_600 + day * 86_400)
}

fn today() -> DayStart {
    DayStart::of(at(0))
}

fn entry(log: LogOf, seq: u64) -> EntryRow {
    let byte = u8::try_from(seq % 251).unwrap();
    EntryRow {
        account: ANNA,
        key: EntryKey {
            log,
            seq: ChainSeq::new(seq),
        },
        time: UnixTime::from_secs(at(0).as_secs() + seq),
        hash: Hash48::from_bytes([byte; 48]),
        entry: vec![byte; 20],
    }
}

/// A log of `count` entries and its mark.
fn log_of(log: LogOf, count: u64) -> Vec<Change> {
    let mut mark = None;
    let mut changes = Vec::new();
    for seq in 0..count {
        let row = entry(log, seq);
        mark = Some(LogMark::after(mark.as_ref(), &row, None));
        changes.push(Change::AddEntry(row));
    }
    changes.extend(mark.map(Change::PutLogMark));
    changes
}

fn space_row(fact: SpaceFact) -> Change {
    Change::PutSpaceRow(SpaceRowOf {
        account: ANNA,
        fact,
    })
}

fn share_row(account: AccountId, fact: ShareFact) -> Change {
    Change::PutShareRow(ShareRowOf { account, fact })
}

fn sync_row(fact: SyncFact) -> Change {
    Change::PutSyncRow(SyncRow {
        account: ANNA,
        fact,
    })
}

fn photos_of(account: AccountId) -> SpaceRow {
    SpaceRow {
        space: PHOTOS,
        account,
        kind: SpaceKind::Shared,
        key_epoch: Epoch::FIRST,
        history: HistoryMode::Full,
        chain_head: Head {
            chain: ChainId::space(PHOTOS),
            seq: ChainSeq::new(39),
            hash: Hash48::from_bytes([39; 48]),
        },
        created_by: OWNER,
        archived_at: None,
        history_days: HistoryDays::new(90),
        new_objects: LockRule::Governance {
            days: LockDays::new(30).unwrap(),
        },
    }
}

fn link() -> ShareFact {
    ShareFact::Link(example::link(
        example::none_set(Audience::Anyone),
        LinkKind::File,
        example::parts(Vec::new()),
    ))
}

/// Anna's account: her phone that was taken out, the group "sales", her photos with 40 entries in their member list, a link and a file request,
/// and the restore of her team log. The changes stand in an order that a store takes.
fn rows() -> Vec<Change> {
    let fixture = Fixture::new();
    let member = fixture.member_row(ANNA, OWNER, AccountRole::Owner, MemberState::Active);
    let grant = Grant {
        grantee: Grantee::Member(OWNER),
        role: GrantRole::Editor,
        cap_bytes: None,
        payer: Payer::Owner,
        deletes: Deletes::WithinTheLimits,
        source: Source::Chain(ChainSeq::new(2)),
        state: GrantState::Active,
        added_at: at(0),
        removed_at: None,
    };
    let key = KeyRow {
        to: KeyFor::Somebody(Grantee::Member(OWNER)),
        newest: Epoch::FIRST,
        called: Called::Never,
        key: WrappedKey {
            kind: WrapKind::SpaceKey,
            epoch: Epoch::FIRST,
            recipient: KeyId::from_bytes([9; 32]),
            of: KeyOf::Space { space: PHOTOS },
            envelope: Envelope::new(vec![0xe5; 200]).unwrap(),
        },
    };
    let request = RequestNow {
        space: PHOTOS,
        row: example::request_row(9_000),
        counted: Counted::default(),
        link: None,
    };
    let mut changes = vec![
        Change::PutAccount(fixture.account_row(ANNA, AccountKind::Team)),
        Change::PutMember(member),
        Change::PutDevice(fixture.device_row(ANNA, OWNER, PHONE, DeviceState::Revoked)),
        Change::PutRevocation(RevocationRow {
            subject: RevocationSubject::Device(PHONE),
            at: today(),
            reason: RevokeReason::DeviceRemoved,
            prune_after: None,
        }),
        Change::AppendLog(LogLine {
            account: ANNA,
            at: today(),
            action: LogAction::DeviceRemove,
            by: None,
            detail: SmallText::empty(),
        }),
        Change::PutGroup(GroupRow {
            account: ANNA,
            group: SALES,
            parent: None,
            kind: GroupKind::Department,
            state: GroupState::Active,
            ends_at: None,
            name_sealed: None,
            key_epoch: Epoch::FIRST,
            key: None,
            log_seq: 1,
        }),
        Change::PutGroupMember(GroupMemberRow {
            account: ANNA,
            group: SALES,
            member: OWNER,
            role: GroupRole::Member,
            added_by: OWNER,
            added_at: today(),
            expires_at: None,
            log_seq: 2,
        }),
        Change::PutGroupPolicy(GroupPolicyRow {
            account: ANNA,
            group: SALES,
            patch: PolicyRest::new(vec![1, 2]).unwrap(),
            log_seq: 3,
        }),
    ];
    changes.extend(log_of(LogOf::Team, 3));
    changes.extend(log_of(LogOf::Space(PHOTOS), 40));
    changes.extend([
        space_row(SpaceFact::Root(PHOTOS)),
        space_row(SpaceFact::Now(photos_of(ANNA))),
        space_row(SpaceFact::Grant(PHOTOS, grant)),
        space_row(SpaceFact::Key(PHOTOS, key)),
        Change::PutTeamRow(TeamRowOf {
            account: ANNA,
            fact: TeamFact::Note(PHONE, SealedNote::new(vec![1; 50]).unwrap()),
        }),
        share_row(ANNA, link()),
        share_row(ANNA, ShareFact::Request(request)),
        sync_row(SyncFact::Account(AccountUses {
            bytes: ByteCount::new(77),
            spaces: 1,
        })),
        sync_row(SyncFact::Now(PHOTOS, SpaceSync::EMPTY)),
        sync_row(SyncFact::OfTeam(SignedRow {
            number: RestoreEpoch::new(1),
            document: b"signed".to_vec(),
        })),
    ]);
    changes
}

fn group_with(changes: &[Change]) -> MemRegistry {
    let mut group = MemRegistry::new();
    group.commit(changes).unwrap();
    group
}

fn dump() -> AccountDump {
    dump_account(&group_with(&rows()), &ANNA).unwrap()
}

/// What a group says to a dump. A dump that was refused left nothing behind.
fn answer_of(mut group: MemRegistry, dump: &AccountDump) -> Result<(), DumpError> {
    let before = format!("{group:?}");
    let answer = load_dump(&mut group, dump);
    if answer.is_err() {
        assert_eq!(format!("{group:?}"), before, "{answer:?} wrote something");
    }
    answer
}

/// What an empty group says when these rows were changed by somebody who can also make the hash.
fn forged(change: impl FnOnce(&mut AccountDump)) -> Result<(), DumpError> {
    let mut dump = dump();
    change(&mut dump);
    dump.digest = dump.rows_digest();
    answer_of(MemRegistry::new(), &dump)
}

// ---- the whole account ----

/// Whatever belongs to Anna's account stands in the new group afterwards, and the old and the new group have the same hash over everything.
#[test]
fn every_table_of_an_account_moves() {
    let rows = rows();
    let old = group_with(&rows);
    let dump = dump_account(&old, &ANNA).unwrap();
    let writes = dump.changes();
    let mut seen = Vec::new();
    for row in &rows {
        let Goes::Along(table) = goes(row) else {
            panic!("no row of an account: {row:?}");
        };
        assert!(writes.contains(row), "left behind: {row:?}");
        seen.push(table);
    }
    for table in Table::VARIANTS {
        assert!(seen.contains(table), "Anna's account has no {table}");
    }
    assert_eq!(writes.len(), rows.len(), "a row that Anna does not have");

    let read = AccountDump::from_bytes(&dump.to_bytes()).unwrap();
    assert_eq!(read, dump);
    let mut new = MemRegistry::new();
    load_dump(&mut new, &read).unwrap();
    assert_eq!(registry_digest(&new), registry_digest(&old));
    assert_eq!(dump_account(&new, &ANNA), Ok(dump));
}

/// Mallory's rows lie in the same tables, and none of them comes along.
#[test]
fn rows_of_somebody_else_stay() {
    let alone = dump();
    let mut group = group_with(&rows());
    let log = EntryRow {
        account: MALLORY,
        ..entry(LogOf::Team, 0)
    };
    let note = TeamFact::Note(PHONE, SealedNote::new(vec![2; 50]).unwrap());
    let restores = SyncFact::Account(AccountUses {
        bytes: ByteCount::new(5),
        spaces: 1,
    });
    group
        .commit(&[
            Change::PutLogMark(LogMark::after(None, &log, None)),
            Change::AddEntry(log),
            Change::PutTeamRow(TeamRowOf {
                account: MALLORY,
                fact: note,
            }),
            Change::PutSyncRow(SyncRow {
                account: MALLORY,
                fact: restores,
            }),
        ])
        .unwrap();
    assert_eq!(dump_account(&group, &ANNA), Ok(alone));
}

/// A read that fails is an error, whichever it is. A dump without the rows behind it would look like a smaller account.
#[test]
fn a_read_that_fails_gives_no_dump() {
    let group = group_with(&rows());
    let whole = dump_account(&group, &ANNA);
    let mut nth = 1;
    loop {
        let broken = FaultyRead::new(&group, nth);
        let said = dump_account(&broken, &ANNA);
        if broken.calls() < nth {
            assert_eq!(said, whole);
            break;
        }
        let unavailable = Err(DumpError::Store(StoreError::Unavailable));
        assert_eq!(said, unavailable, "read {nth}");
        nth += 1;
    }
}

// ---- what is refused ----

/// Entry 1 of the member list says that Mallory is out. Without it, or with another one in its place, the list is no list any more.
#[test]
fn a_signed_log_moves_whole_or_not_at_all() {
    let photos = 3;
    let broken = Err(DumpError::BrokenLog);
    let cases: [(&str, fn(&mut AccountDump)); 9] = [
        ("an entry is missing", |dump| drop(dump.entries.remove(4))),
        ("the first one is missing", |dump| {
            drop(dump.entries.remove(0));
        }),
        ("the last one is missing", |dump| drop(dump.entries.pop())),
        ("two are swapped", |dump| dump.entries.swap(4, 5)),
        ("another entry", |dump| dump.entries[4].hash = Hash48::ZERO),
        ("another time", |dump| dump.entries[4].time = at(9)),
        ("no mark", |dump| drop(dump.marks.pop())),
        ("a mark of nothing", |dump| {
            dump.entries.retain(|row| row.key.log == LogOf::Team);
        }),
        ("another mark", |dump| dump.marks[1].run = Hash48::ZERO),
    ];
    let first = &dump().entries[photos];
    assert_eq!(first.key, EntryKey::first_of(LogOf::Space(PHOTOS)));
    for (what, change) in cases {
        assert_eq!(forged(change), broken, "{what}");
    }

    // The group that has such a log does not give it away.
    let mut damaged = MemRegistry::new();
    let without = |row: &Change| !matches!(row, Change::AddEntry(row) if row.key.seq.get() == 1);
    let left: Vec<Change> = rows().into_iter().filter(without).collect();
    damaged.seed(&left);
    assert_eq!(dump_account(&damaged, &ANNA).map(drop), broken);
}

/// A row of Mallory in Anna's dump, or a row about a space that the dump does not have. The hash fits each time.
#[test]
fn a_row_that_is_not_of_this_account_is_refused() {
    let elsewhere = SpaceId::from_bytes([0x66; 16]);
    let cases: [(&str, fn(&mut AccountDump)); 9] = [
        ("an entry", |dump| dump.entries[0].account = MALLORY),
        ("a mark", |dump| dump.marks[0].account = MALLORY),
        ("a space row", |dump| dump.space_rows[0].account = MALLORY),
        ("a team row", |dump| dump.team_rows[0].account = MALLORY),
        ("a share row", |dump| dump.share_rows[0].account = MALLORY),
        ("a sync row", |dump| dump.sync_rows[0].account = MALLORY),
        ("a space that is Mallory's by what it says", |dump| {
            let now = SpaceFact::Now(photos_of(MALLORY));
            let row = dump
                .space_rows
                .iter_mut()
                .find(|row| row.key() == now.key());
            row.unwrap().fact = now;
        }),
        ("rows about a space without the space", |dump| {
            dump.space_rows.clear();
        }),
        ("a grant in a space without the space", |dump| {
            let now = SpaceFact::Now(photos_of(ANNA)).key();
            dump.space_rows.retain(|row| row.key() != now);
            dump.entries.retain(|row| row.key.log == LogOf::Team);
            dump.marks.truncate(1);
            dump.share_rows.clear();
            dump.sync_rows.clear();
        }),
    ];
    for (what, change) in cases {
        assert_eq!(forged(change), Err(DumpError::ForeignRow), "{what}");
    }
    let of_another_space = forged(|dump| {
        dump.sync_rows.push(SyncRow {
            account: ANNA,
            fact: SyncFact::Now(elsewhere, SpaceSync::EMPTY),
        });
    });
    assert_eq!(of_another_space, Err(DumpError::ForeignRow));
}

/// One row of the account is there already, in whichever table: nothing is written over it.
#[test]
fn a_group_that_has_a_row_of_the_account_takes_no_dump() {
    let dump = dump();
    for row in rows() {
        let mut group = MemRegistry::new();
        group.seed(std::slice::from_ref(&row));
        assert_eq!(answer_of(group, &dump), Err(DumpError::Exists), "{row:?}");
    }
    assert_eq!(answer_of(MemRegistry::new(), &dump), Ok(()));
}

/// Mallory has a space or a link with the same number in the new group. It stays his.
#[test]
fn a_space_or_a_link_of_somebody_else_is_not_taken_over() {
    let his_space = Change::PutSpaceRow(SpaceRowOf {
        account: MALLORY,
        fact: SpaceFact::Now(photos_of(MALLORY)),
    });
    let his_link = share_row(MALLORY, link());
    for (his, refused) in [
        (his_space, StoreError::NotItsSpace),
        (his_link, StoreError::NotItsShare),
    ] {
        let group = group_with(&[his]);
        assert_eq!(answer_of(group, &dump()), Err(DumpError::Store(refused)));
    }
}

/// Anna had her account erased. A group that still has her rows does not give them away, and the group with the line in its journal does not take
/// them back.
#[test]
fn an_erased_account_does_not_come_back_with_a_move() {
    let line = Change::PutEraseRow(EraseRow::Line(Erased {
        account: ANNA,
        paper: EntitlementVersion(7),
        day: today(),
    }));
    let erased = Err(DumpError::Erased);
    let mut old = group_with(&rows());
    old.commit(std::slice::from_ref(&line)).unwrap();
    assert_eq!(dump_account(&old, &ANNA).map(drop), erased);

    let new = group_with(&[line]);
    assert_eq!(dump_account(&new, &ANNA).map(drop), erased);
    assert_eq!(answer_of(new, &dump()), erased);
}

// ---- how large ----

/// An account that is too large does not move. It never moves without the rows that were too many.
#[test]
fn an_account_that_is_too_large_does_not_move_in_part() {
    let most = u64::try_from(DUMP_ENTRIES_MOST).unwrap();
    let account = Change::PutAccount(Fixture::new().account_row(ANNA, AccountKind::Team));
    let with = |entries: u64| {
        let mut rows = vec![account.clone()];
        rows.extend(log_of(LogOf::Team, entries));
        dump_account(&group_with(&rows), &ANNA)
    };
    let mut dump = with(most).unwrap();
    assert_eq!(dump.entries.len(), DUMP_ENTRIES_MOST);
    let too_many = Err(DumpError::TooManyEntries {
        most: DUMP_ENTRIES_MOST,
    });
    assert_eq!(with(most + 1).map(drop), too_many);

    // A group that does not count them itself sends them all the same.
    let one_more = entry(LogOf::Team, most);
    dump.marks = vec![LogMark::after(dump.marks.first(), &one_more, None)];
    dump.entries.push(one_more);
    dump.digest = dump.rows_digest();
    assert_eq!(answer_of(MemRegistry::new(), &dump), too_many);

    let group = group_with(&rows());
    let whole = dump_account(&group, &ANNA).unwrap();
    let length = whole.to_bytes().len();
    assert_eq!(dump_within(&group, &ANNA, length), Ok(whole));
    for most in [0, 100, length / 2] {
        let said = dump_within(&group, &ANNA, most).map(drop);
        assert_eq!(said, Err(DumpError::TooLong { most }));
    }
}
