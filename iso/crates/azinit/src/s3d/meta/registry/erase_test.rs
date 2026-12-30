//! The deletion of an account in SQLite and in memory: after each step both hold the same rows.

use std::collections::BTreeSet;

use azlin_content::{PackId, PackName};
use azlin_erasure::{Erasing, OncePart, Stage, Table, Went};
use azlin_proto::raft::{ChunkRef, ObjectMeta};
use azlin_proto::units::ByteSize;
use azlin_regbase::{
    AccountKind, AccountRole, DayStart, DeviceId, DropId, LeaderTime, MemberId, RepositoryName,
    RequestId, SmallText, UserGroupId,
};
use azlin_registry::dispatch::team_log::RecentTeams;
use azlin_registry::entries::{EntryRow, LogMark};
use azlin_registry::erase::{apply, EraseCmd, EraseReply};
use azlin_registry::erase_rows::{EraseDrop, Owner, NOT_BEING_ERASED};
use azlin_registry::rows::{
    DeviceState, GroupKind, GroupRow, GroupState, LogAction, LogLine, MemberState,
};
use azlin_registry::space_rows::SpaceFact;
use azlin_registry::sync_rows::{ObjectSeen, SpaceSync, SyncFact, SyncRow};
use azlin_registry::testkit::Fixture;
use azlin_registry::{registry_digest, Change, MemRegistry, RegistryRead, RegistryStore};
use azlin_seams::{ByteCount, Hash48};
use azlin_spaces::{GrantState, Grantee, HistoryDays, HistoryMode, LockRule, SpaceKind, SpaceRow};

use super::super::super::db::{insert_object, MetaDb};
use super::super::as_guest::tests::grant;
use super::super::SCHEMA;
use super::*;
use crate::s3d::native::mark::{Holds, Mark};
use crate::s3d::native::names::Place;

const ANNA: AccountId = AccountId::from_bytes([0xa0; 16]);
const BOB: AccountId = AccountId::from_bytes([0xb0; 16]);

fn at(day: u64) -> LeaderTime {
    LeaderTime::from_secs(1_800_057_600 + day * 86_400)
}

/// The space of an account. The number of a space is taken once in the whole group.
fn space_of(account: AccountId) -> SpaceId {
    let mut id = *account.as_bytes();
    id[0] ^= 4;
    SpaceId::from_bytes(id)
}

fn pack(id: u8) -> ObjectName {
    ObjectName::Pack {
        id: PackId::from_bytes([id; 16]),
    }
}

/// Two packs, two parts of the repository and a file that came in, in the order of their names.
fn names() -> Vec<ObjectName> {
    let part = |name| ObjectName::Repository {
        name: RepositoryName::parse(name).unwrap(),
    };
    vec![
        pack(1),
        pack(2),
        part("config"),
        part("keys"),
        ObjectName::Drop {
            request: RequestId::from_bytes([1; 16]),
            drop: DropId::from_bytes([2; 16]),
        },
    ]
}

fn fact(created: LeaderTime) -> ObjectFact {
    ObjectFact {
        hash: PackName::from_bytes([7; 32]),
        length: ByteCount::new(100),
        created,
        seen: ObjectSeen::There,
    }
}

/// An object as its commit writes it into the tables of the objects.
fn insert(db: &MetaDb, account: AccountId, name: &ObjectName, deleted_at: Option<i64>) {
    let lies = Place::object(&account, &space_of(account), name);
    let fact = fact(at(0));
    let mark = Mark {
        holds: Holds::Files,
        hash: fact.hash,
    };
    let object = ObjectMeta {
        version: 1,
        size: ByteSize::new(fact.length.get()),
        etag: mark.to_string(),
        content_type: None,
        user_meta: Vec::new(),
        created_at: i64::try_from(fact.created.as_secs()).unwrap(),
        chunks: vec![ChunkRef::placed([9; 16], 100, [1; 32], 1)],
        cache_control: None,
        content_disposition: None,
        content_encoding: None,
        deleted_at,
    };
    insert_object(&db.conn, 1, lies.bucket().as_str(), lies.key(), &object).unwrap();
}

fn space_now(account: AccountId, space: SpaceId) -> SpaceRow {
    SpaceRow {
        space,
        account,
        kind: SpaceKind::Shared,
        key_epoch: azlin_keys::Epoch::FIRST,
        history: HistoryMode::Full,
        chain_head: azlin_chain::Head {
            chain: azlin_chain::ChainId::space(space),
            seq: azlin_keys::ChainSeq::new(3),
            hash: Hash48::from_bytes([7; 48]),
        },
        created_by: MemberId::from_bytes([1; 16]),
        archived_at: None,
        history_days: HistoryDays::new(90),
        new_objects: LockRule::None,
    }
}

/// An account with a member, two devices, a group, a space with a member list, and lines about it.
fn rows(account: AccountId) -> Vec<Change> {
    let fixture = Fixture::new();
    let own = |number: u8| {
        let mut id = *account.as_bytes();
        id[1] ^= number;
        id
    };
    let member = MemberId::from_bytes(own(1));
    let device = |number| {
        let id = DeviceId::from_bytes(own(number));
        Change::PutDevice(fixture.device_row(account, member, id, DeviceState::Active))
    };
    let space = space_of(account);
    let entry = |seq: u64| EntryRow {
        account,
        key: EntryKey {
            log: LogOf::Space(space),
            seq: azlin_keys::ChainSeq::new(seq),
        },
        time: at(1),
        hash: Hash48::from_bytes([1; 48]),
        entry: vec![1; 20],
    };
    let of_the_space = |fact| Change::PutSpaceRow(SpaceRowOf { account, fact });
    let mut changes = vec![
        Change::PutAccount(fixture.account_row(account, AccountKind::Business)),
        Change::PutMember(fixture.member_row(
            account,
            member,
            AccountRole::Owner,
            MemberState::Active,
        )),
        device(2),
        device(3),
        Change::AppendLog(LogLine {
            account,
            at: DayStart::of(at(1)),
            action: LogAction::DeviceRemove,
            by: None,
            detail: SmallText::empty(),
        }),
        Change::PutGroup(GroupRow {
            account,
            group: UserGroupId::from_bytes([1; 16]),
            parent: None,
            kind: GroupKind::Department,
            state: GroupState::Active,
            ends_at: None,
            name_sealed: None,
            key_epoch: azlin_keys::Epoch::FIRST,
            key: None,
            log_seq: 1,
        }),
        of_the_space(SpaceFact::Now(space_now(account, space))),
        of_the_space(SpaceFact::Root(space)),
        Change::PutSyncRow(SyncRow {
            account,
            fact: SyncFact::Now(space, SpaceSync::EMPTY),
        }),
        Change::PutLogMark(LogMark::after(None, &entry(0), None)),
    ];
    changes.extend((0..40).map(|seq| Change::AddEntry(entry(seq))));
    changes
}

fn under(account: AccountId) -> Change {
    Change::PutEraseRow(EraseRow::Under(Erasing {
        account,
        stage: Stage::Once(OncePart::FIRST),
    }))
}

fn line(account: AccountId) -> Change {
    Change::PutEraseRow(EraseRow::Line(azlin_erasure::Erased {
        account,
        paper: azlin_teamlog::EntitlementVersion(1),
        day: DayStart::of(at(16)),
    }))
}

fn database() -> MetaDb {
    let db = MetaDb::open_memory().unwrap();
    db.conn.execute_batch(SCHEMA).unwrap();
    db
}

/// Both stores with the same rows: Anna and Bob, each with five objects.
fn both(db: &MetaDb) -> (SqlRegistry<'_>, MemRegistry) {
    let mut sql = SqlRegistry::new(&db.conn);
    let mut mem = MemRegistry::new();
    for account in [ANNA, BOB] {
        sql.commit(&rows(account)).unwrap();
        mem.commit(&rows(account)).unwrap();
        for name in names() {
            insert(db, account, &name, None);
            let place = ObjectAt {
                account,
                space: space_of(account),
                name,
            };
            mem.put_object(place, fact(at(0)));
        }
    }
    (sql, mem)
}

/// All objects of an account, asked for in pages of this size.
fn objects(read: &impl RegistryRead, account: AccountId, most: usize) -> Vec<ObjectName> {
    let limit = PageLimit::new(most).unwrap();
    let mut found: Vec<ObjectName> = Vec::new();
    loop {
        let page = read
            .objects_page(&account, &space_of(account), found.last(), limit)
            .unwrap();
        assert!(page.len() <= most);
        if page.is_empty() {
            return found;
        }
        found.extend(page.into_iter().map(|(name, _)| name));
    }
}

/// Anna's account goes. Every step makes the same changes in both stores, and Bob keeps his rows and his objects.
#[test]
fn every_step_of_a_deletion_leaves_the_same_rows_in_both_stores() {
    let db = database();
    let (mut sql, mut mem) = both(&db);
    // one piece of news for the devices of each
    for (number, account) in [(1_u8, ANNA), (2, BOB)] {
        db.conn
            .execute(
                "insert into feed(scope, same, idx, account, whom, ended, is_out, news) \
                 values(?1, x'01', 1, ?2, x'01', 0, 0, x'01')",
                params![[number].as_slice(), account.as_bytes().as_slice()],
            )
            .unwrap();
    }
    // Dora of a third company is a guest of both
    let (company, dora) = (
        AccountId::from_bytes([0xc0; 16]),
        MemberId::from_bytes([0xd0; 16]),
    );
    let guest = Grantee::External {
        account: company,
        member: dora,
    };
    let let_in =
        [ANNA, BOB].map(|account| grant(account, space_of(account), guest, GrantState::Active));
    sql.commit(&let_in).unwrap();
    mem.commit(&let_in).unwrap();
    let begun = [line(ANNA), under(ANNA)];
    sql.commit(&begun).unwrap();
    mem.commit(&begun).unwrap();

    let teams = RecentTeams::new(1);
    let mut ctx = Fixture::new().ctx(1, 0);
    ctx.now = at(16);
    let order = EraseCmd::GoOn { account: ANNA };
    let mut steps = 0;
    loop {
        steps += 1;
        assert!(steps < 100, "it does not end");
        let of_sql = apply(&sql, &teams, &ctx, &order).unwrap();
        let of_mem = apply(&mem, &teams, &ctx, &order).unwrap();
        assert_eq!(of_sql.changes, of_mem.changes);
        assert_eq!(of_sql.reply, of_mem.reply);
        sql.commit(&of_sql.changes).unwrap();
        mem.commit(&of_mem.changes).unwrap();
        assert_eq!(registry_digest(&sql), registry_digest(&mem));
        if of_sql.reply == EraseReply::Went(Went::Gone) {
            break;
        }
    }
    assert_eq!(sql.account(&ANNA), Ok(None));
    assert_eq!(objects(&sql, ANNA, 10), []);
    assert_eq!(objects(&sql, BOB, 10), names());
    assert!(sql.account(&BOB).unwrap().is_some());
    let mut news = db.conn.prepare("select account from feed").unwrap();
    let whose = news.query_map([], |row| row.get(0)).unwrap();
    let whose: Vec<Vec<u8>> = whose.collect::<Result<_, _>>().unwrap();
    assert_eq!(whose, [BOB.as_bytes().to_vec()]);
    let hers = Ok(vec![space_of(BOB)]);
    assert_eq!(
        sql.spaces_as_guest(&company, &dora, None, PageLimit::MAX),
        hers
    );
    assert_eq!(
        mem.spaces_as_guest(&company, &dora, None, PageLimit::MAX),
        hers
    );
    // The number of her space stays taken, and it says no more whose it was.
    let gone = space_of(ANNA);
    assert_eq!(sql.space_owner(&gone), Ok(Some(Owner::Nobody)));
    assert_eq!(mem.space_owner(&gone), Ok(Some(Owner::Nobody)));
    let bobs = Ok(Some(Owner::Account(BOB)));
    assert_eq!(sql.space_owner(&space_of(BOB)), bobs);
    let again = SpaceRowOf {
        account: BOB,
        fact: SpaceFact::Now(space_now(BOB, gone)),
    };
    let taken = Err(StoreError::NotItsSpace);
    assert_eq!(sql.commit(&[Change::PutSpaceRow(again.clone())]), taken);
    assert_eq!(mem.commit(&[Change::PutSpaceRow(again)]), taken);
}

/// Example: a faulty server writes that Bob's account goes, and nobody has ordered it. The store takes no part of that commit.
#[test]
fn a_store_takes_no_row_of_an_account_that_is_not_being_erased() {
    let db = database();
    let (mut sql, _) = both(&db);
    let before = registry_digest(&sql).unwrap();
    let out = |account| Change::TakeOut(TakeOut::in_a_test(account, Taken::Account));
    let over = Change::DropEraseRow {
        account: BOB,
        which: EraseDrop::Under,
    };
    for wrong in [
        vec![out(BOB)],
        // Anna's deletion says nothing about Bob.
        vec![under(ANNA), out(BOB)],
        vec![under(BOB), over, out(BOB)],
    ] {
        assert_eq!(sql.commit(&wrong), Err(NOT_BEING_ERASED));
        assert_eq!(registry_digest(&sql).unwrap(), before);
    }
    sql.commit(&[under(BOB), out(BOB)]).unwrap();
    assert_eq!(sql.account(&BOB), Ok(None));
    assert!(sql.account(&ANNA).unwrap().is_some());
}

/// The pages of the two stores are the same ones, however long a page is. One that nobody can bring back is in none of them.
#[test]
fn the_objects_of_a_space_come_page_by_page() {
    let db = database();
    let (sql, mem) = both(&db);
    insert(&db, ANNA, &pack(3), Some(GIVEN_UP));
    for most in 1..=6 {
        assert_eq!(objects(&sql, ANNA, most), names());
        assert_eq!(objects(&mem, ANNA, most), names());
    }
    // A hidden one can come back, so it is among them.
    insert(&db, ANNA, &pack(4), Some(1_800_000_000));
    assert!(objects(&sql, ANNA, 2).contains(&pack(4)));
}

/// A key that this program did not make: it is an error, and not a shorter list.
#[test]
fn an_object_without_a_name_stops_the_list() {
    let db = database();
    let (sql, _) = both(&db);
    let lies = Place::object(&ANNA, &space_of(ANNA), &pack(1));
    let odd = format!("{}x", lies.key());
    db.conn
        .execute(
            "update objects set key = ?1 where bucket = ?2 and key = ?3",
            params![odd, lies.bucket().as_str(), lies.key()],
        )
        .unwrap();
    let page = sql.objects_page(&ANNA, &space_of(ANNA), None, PageLimit::MAX);
    assert_eq!(page, Err(StoreError::Corrupt("the name of an object")));
}

/// A new table of the registry has rows of accounts or it has none. Its writer says which, here or in `azlin_erasure::Table`.
#[test]
fn every_table_of_the_registry_is_known_to_the_deletion() {
    // The keys, the trust and the voters of the group, who has which number, who is a guest where, which goes with the grant, and the
    // journal, which stays.
    let others = [
        "reg_key_epoch",
        "reg_map_key",
        "reg_state",
        "reg_space_owner",
        "reg_share_owner",
        "reg_as_guest",
        "reg_erase_row",
    ];
    let db = database();
    let mut ask = db
        .conn
        .prepare("select name from sqlite_master where type = 'table' and name like 'reg\\_%' escape '\\'")
        .unwrap();
    let names = ask.query_map([], |row| row.get(0)).unwrap();
    let found: BTreeSet<String> = names.collect::<Result<_, _>>().unwrap();
    let known = Table::ALL.iter().map(|table| table.name()).chain(others);
    assert_eq!(found, known.map(str::to_owned).collect());
}
