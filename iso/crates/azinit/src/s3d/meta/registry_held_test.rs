//! What the row of an account says it holds, after its files were deleted or came back in the real tables.

use azlin_content::{PackId, PackName};
use azlin_proto::control::ReadOnlyWhy;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use azlin_proto::units::ByteSize;
use azlin_regbase::{AccountKind, LeaderTime, LogIndex, SpaceId};
use azlin_registry::account::{files, note, Files};
use azlin_registry::rows::{AccountRow, AccountState, Holds as Held};
use azlin_registry::sync_rows::ObjectMove;
use azlin_registry::testkit::Fixture;
use azlin_registry::RegistryStore;
use azlin_wire::ids::RepositoryName;

use super::super::super::db::MetaDb;
use super::*;

const ANNA: AccountId = AccountId::from_bytes([0xa; 16]);
const HERS: SpaceId = SpaceId::from_bytes([4; 16]);
const NOW: u64 = 1_800_000_000;

/// The database of a server with Anna's account in it.
struct Server {
    db: MetaDb,
    entries: u64,
}

fn file(id: u8) -> ObjectName {
    ObjectName::Pack {
        id: PackId::from_bytes([id; 16]),
    }
}

/// A part of the index of her drive.
fn index(name: &str) -> ObjectName {
    ObjectName::Repository {
        name: RepositoryName::parse(name).unwrap(),
    }
}

fn at(name: &ObjectName) -> ObjectAt {
    ObjectAt {
        account: ANNA,
        space: HERS,
        name: name.clone(),
    }
}

impl Server {
    /// Anna pays for a plan of so many bytes.
    fn new(plan: u64) -> Server {
        let mut server = Server {
            db: MetaDb::open_memory().unwrap(),
            entries: 0,
        };
        let row = Fixture::new().account_row(ANNA, AccountKind::Personal);
        let quota = ByteCount::new(plan);
        server.commits(&[Change::PutAccount(AccountRow { quota, ..row })]);
        server
    }

    fn commits(&mut self, changes: &[Change]) {
        SqlRegistry::new(&self.db.conn).commit(changes).unwrap();
    }

    fn row(&self) -> AccountRow {
        let rows = SqlRegistry::new(&self.db.conn);
        rows.account(&ANNA).unwrap().unwrap()
    }

    fn stored(&self) -> ByteCount {
        SqlRegistry::new(&self.db.conn).stored(&ANNA).unwrap()
    }

    fn stores(&mut self, name: &ObjectName, bytes: u64) {
        self.takes(name, bytes, Holds::Files);
    }

    /// A pack with old messages. It has a name like a file, and only its mark says what it is.
    fn packs_messages(&mut self, name: &ObjectName, bytes: u64) {
        self.takes(name, bytes, Holds::Records);
    }

    /// The object comes in as an entry of its own, as every upload does.
    fn takes(&mut self, name: &ObjectName, bytes: u64, holds: Holds) {
        self.entries += 1;
        let place = Place::object(&ANNA, &HERS, name);
        let mark = Mark {
            holds,
            hash: PackName::from_bytes([1; 32]),
        };
        let put = RaftRequest::Put {
            bucket: place.bucket().as_str().to_string(),
            key: place.key().to_string(),
            meta: ObjectMeta {
                size: ByteSize::new(bytes),
                etag: mark.to_string(),
                created_at: NOW as i64,
                ..ObjectMeta::default()
            },
            if_match: None,
            if_none_match_any: true,
            quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
        };
        let tx = self.db.conn.transaction().unwrap();
        let said = MetaDb::apply(&tx, self.entries, &put).unwrap();
        assert!(matches!(said, RaftResponse::Written { .. }), "{said:?}");
        tx.commit().unwrap();
    }

    fn moves(&mut self, name: &ObjectName, to: ObjectMove) {
        let at = at(name);
        let was = SqlRegistry::new(&self.db.conn).object(&at).unwrap();
        let was = was.expect("the object");
        self.commits(&[Change::ChangeObject(ObjectChange { at, was, to })]);
    }

    fn deletes(&mut self, name: &ObjectName) {
        let since = LeaderTime::from_secs(NOW + 1);
        self.moves(name, ObjectMove::Hide { since });
    }

    fn brings_back(&mut self, name: &ObjectName) {
        self.entries += 1;
        let entry = LogIndex::new(self.entries);
        let time = LeaderTime::from_secs(NOW + 2);
        self.moves(name, ObjectMove::Show { entry, time });
    }

    /// Nobody pays any more, and what the account holds is written down in that step.
    fn is_unpaid(&mut self) {
        let row = AccountRow {
            state: AccountState::ReadOnly,
            holds: Held::empty().with(ReadOnlyWhy::Unpaid).unwrap(),
            ..self.row()
        };
        let row = note(row, self.stored());
        self.commits(&[Change::PutAccount(row)]);
    }
}

fn holds(bytes: u64) -> Option<ByteCount> {
    Some(ByteCount::new(bytes))
}

/// RED when the row keeps its old number: the entries of an unpaid drive then fill the room again that its owner has made.
#[test]
fn whoever_has_not_paid_holds_less_after_a_delete() {
    let mut server = Server::new(1_000);
    server.stores(&file(1), 250);
    server.stores(&file(2), 150);
    server.is_unpaid();
    assert_eq!(server.row().held, holds(400));
    server.deletes(&file(1));
    assert_eq!(server.row().held, holds(150));
    // entries have come since, and they do not lift the line
    server.stores(&index("log/1"), 60);
    let stopped = Files::Stopped {
        held: ByteCount::new(150),
    };
    assert_eq!(files(&server.row(), server.stored()), stopped);
}

/// Anna has deleted the wrong half. RED when only deletes count: her files are there again, and there is no room any more for the
/// entry of her next delete.
#[test]
fn what_comes_back_brings_its_bytes_with_it() {
    let mut server = Server::new(1_000);
    server.stores(&file(1), 250);
    server.stores(&file(2), 150);
    server.is_unpaid();
    for _ in 0..3 {
        server.deletes(&file(1));
        // whoever does this again and again wins nothing with it
        server.brings_back(&file(1));
        assert_eq!(server.row().held, holds(400));
    }
    server.stores(&index("log/1"), 60);
    server.deletes(&file(1));
    server.brings_back(&file(1));
    assert_eq!(server.row().held, holds(400));
}

/// A plan is full, half of it was deleted and filled again, and then the first half comes back. RED when the line stays at the
/// plan: the account is far above it, so it could never write the entry of a delete again.
#[test]
fn whoever_gets_more_back_than_his_plan_can_still_delete() {
    let mut server = Server::new(400);
    server.stores(&file(1), 250);
    server.stores(&file(2), 150);
    server.deletes(&file(1));
    assert_eq!(server.row().held, None);
    server.stores(&file(3), 250);
    server.brings_back(&file(1));
    assert_eq!(server.stored(), ByteCount::new(650));
    assert_eq!(server.row().held, holds(650));
    server.deletes(&file(3));
    // it fits into the plan again, so the account takes files, and nothing is held
    assert_eq!(server.row().held, None);
    let fits = Files::Fit(ByteCount::ZERO);
    assert_eq!(files(&server.row(), server.stored()), fits);
}

/// A drive replaces the parts of its index all the time. RED when an old part counts like a file: the account would hold a little
/// less after each tidying up, until its owner cannot delete any more.
#[test]
fn an_old_part_of_the_index_takes_nothing_from_what_is_held() {
    let mut server = Server::new(1_000);
    server.stores(&file(1), 400);
    server.is_unpaid();
    for number in 1..=20 {
        let part = |number: u32| index(&format!("log/{number}"));
        server.stores(&part(number), 60);
        if number > 1 {
            server.deletes(&part(number - 1));
        }
    }
    assert_eq!(server.stored(), ByteCount::new(460));
    assert_eq!(server.row().held, holds(400));
}

/// Anna has 100 in a plan of 50, and goes on writing messages. Each time a longer pack with the old ones takes the place of the last
/// one. RED when the pack that goes counts like a file: she holds a little less each time, and in the end she can write no entry any
/// more, so also no delete.
#[test]
fn an_old_pack_of_messages_takes_nothing_from_what_is_held() {
    let mut server = Server::new(1_000);
    server.stores(&file(200), 100);
    let row = AccountRow {
        quota: ByteCount::new(50),
        ..server.row()
    };
    server.commits(&[Change::PutAccount(note(row, server.stored()))]);
    assert_eq!(server.row().held, holds(100));
    for number in 1..=30 {
        server.packs_messages(&file(number), 3);
        if number > 1 {
            server.deletes(&file(number - 1));
        }
    }
    assert_eq!(server.stored(), ByteCount::new(103));
    assert_eq!(server.row().held, holds(100));
}

/// An unpaid account holds nothing, and fills its little more with packs of messages. It deletes them all and brings them back. RED
/// when they come back as files: it holds them then and gets the little more a second time, and with each round once more.
#[test]
fn messages_that_come_back_give_no_room() {
    let mut server = Server::new(1_000);
    server.is_unpaid();
    assert_eq!(server.row().held, holds(0));
    let packs = 1..=16;
    for number in packs.clone() {
        server.packs_messages(&file(number), 4);
    }
    for _ in 0..3 {
        for number in packs.clone() {
            server.deletes(&file(number));
        }
        for number in packs.clone() {
            server.brings_back(&file(number));
        }
        assert_eq!(server.stored(), ByteCount::new(64));
        assert_eq!(server.row().held, holds(0));
    }
}
