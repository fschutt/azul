//! The database of the first server, made out of the copy of a storage that burnt down.

use std::path::PathBuf;

use azlin_chain::{RestoreRecord, RestoreSig, RestoreSigner};
use azlin_erasure::{Out, Who};
use azlin_proto::placement::fixture::{issuer, issuer_for, map_key, root_of, vouched};
use azlin_proto::placement::sign::{key_trust, MapKey};
use azlin_regbase::{AccountId, AccountKind, DayStart, DeviceId, MemberId, SpaceId};
use azlin_registry::entries::LogMark;
use azlin_registry::rows::{DeviceState, MemberState};
use azlin_registry::testkit::{first_entry, Fixture};
use azlin_registry::{Change, RegistryStore};
use azlin_seams::{AccountRole, Hash48};

use super::super::first_look::tests::{map_of_the_lost, map_of_today, says, SIGNED};
use super::*;

/// The day after the fire.
pub(in crate::s3d) const NOW: u64 = 1_800_400_000;

/// Two months before a restore, so that the number can be told from the time of an entry.
const EARLIER: i64 = 1_795_000_000;

/// A storage that burnt down. Anna had a laptop and a phone.
pub(in crate::s3d) struct Lost {
    dir: tempfile::TempDir,
    pub(in crate::s3d::restore) rows: MetaDb,
    pub anna: AccountId,
    pub laptop: DeviceId,
    pub phone: DeviceId,
}

impl Lost {
    pub fn new() -> Lost {
        let dir = tempfile::tempdir().unwrap();
        let rows = MetaDb::open(&dir.path().join("lost.db")).unwrap();
        let before = LeaderTime::from_secs(NOW - 10 * 86_400);
        let rows = first_look(rows, &says(&map_of_the_lost()), 1, before, 0).unwrap();
        let base = Fixture::new();
        let (anna, person) = (base.account, base.owner);
        let device = |id| Change::PutDevice(base.device_row(anna, person, id, DeviceState::Active));
        let [laptop, phone] = [7, 8].map(|n| DeviceId::from_bytes([n; 16]));
        let entry = first_entry(anna);
        let mark = LogMark::after(None, &entry, None);
        let owner = base.member_row(anna, person, AccountRole::Owner, MemberState::Active);
        SqlRegistry::new(&rows.conn)
            .commit(&[
                Change::PutAccount(base.account_row(anna, AccountKind::Personal)),
                Change::PutMember(owner),
                device(laptop),
                device(phone),
                Change::AddEntry(entry),
                Change::PutLogMark(mark),
            ])
            .unwrap();
        // three servers were in the group, and it had come to entry 900
        let last = Some(LogId::new(CommittedLeaderId::new(3, 2), 900));
        let three = BTreeSet::from([1, 2, 3]);
        let nodes: BTreeMap<u64, BasicNode> =
            three.iter().map(|id| (*id, BasicNode::default())).collect();
        let members = StoredMembership::new(last, Membership::new(vec![three], nodes));
        let put = |key: &str, value: &[u8]| rows.meta_set(key, value).unwrap();
        put("last_applied", &postcard::to_allocvec(&last).unwrap());
        put("membership", &postcard::to_allocvec(&members).unwrap());
        put("group", b"0a0b0c0d0e0f0a0b");
        put("leader_time", &EARLIER.to_be_bytes());
        rows.conn
            .execute(
                "insert into objects(bucket, key, version, size, etag, created_at, chunks)
                 values ('b', 'k', 900, 1, 'e', 1, x'00')",
                [],
            )
            .unwrap();
        Lost {
            dir,
            rows,
            anna,
            laptop,
            phone,
        }
    }

    fn has_a_second_account(&self) {
        let bob = AccountId::from_bytes([0xb0; 16]);
        let entry = first_entry(bob);
        let mark = LogMark::after(None, &entry, None);
        let row = Fixture::new().account_row(bob, AccountKind::Personal);
        let changes = [
            Change::PutAccount(row),
            Change::AddEntry(entry),
            Change::PutLogMark(mark),
        ];
        SqlRegistry::new(&self.rows.conn).commit(&changes).unwrap();
    }

    pub(in crate::s3d::restore) fn folder(&self) -> PathBuf {
        self.dir.path().join("restore")
    }

    /// The newest snapshot, as it came from the copy.
    fn snapshot(&self) -> PathBuf {
        let folder = self.folder();
        std::fs::create_dir_all(&folder).unwrap();
        let snapshot = folder.join("snapshot.db");
        self.rows.vacuum_into(&snapshot).unwrap();
        snapshot
    }

    fn plan(&self) -> Plan {
        let at = LeaderTime::from_secs(NOW);
        let number = RestoreEpoch::new(NOW);
        Plan::read(&SqlRegistry::new(&self.rows.conn), number, at).unwrap()
    }

    /// The order of the operator for this snapshot.
    fn order(&self, snapshot: &Path) -> Order {
        order(self.plan().record(), snapshot, &map_key(0))
    }

    /// The phone was thrown out after the snapshot.
    fn beside(&self) -> Journal {
        let mut beside = Journal::default();
        beside.add_out(Out {
            account: self.anna,
            who: Who::Device(self.phone),
            entry: Some(2),
            day: DayStart::of(LeaderTime::from_secs(NOW - 86_400)),
        });
        beside
    }

    /// Prepares `folder` as an order does.
    pub fn comes_back(&self, folder: &Path) -> Made {
        let (made, ready) = self.is_prepared(folder, here().place);
        ready.counts(folder).unwrap();
        made
    }

    /// The same for a server whose empty group is at `place`, up to the note.
    pub fn is_prepared(&self, folder: &Path, place: Place) -> (Made, Ready) {
        let here = Here { place, ..here() };
        let prepared = self.prepares(folder, &says(&map_of_today()), &here);
        assert!(!folder.join(READY).exists(), "it does not count yet");
        prepared.unwrap()
    }

    /// The operator has said this since the copy was made.
    pub(in crate::s3d::restore) fn prepares(
        &self,
        folder: &Path,
        says: &Says,
        here: &Here,
    ) -> Result<(Made, Ready), NotPrepared> {
        std::fs::create_dir_all(folder).unwrap();
        let snapshot = self.snapshot();
        let order = self.order(&snapshot);
        let beside = self.beside();
        prepare(folder, &snapshot, &beside, &order, says, here, &keys())
    }
}

/// `by` signs the record.
fn order(record: &RestoreRecord, snapshot: &Path, by: &MapKey) -> Order {
    let signature = RestoreSig {
        by: RestoreSigner::MapKey,
        key: Hash48::from_bytes(*by.public().map_key_id().bytes()),
        sig: by.sign_restore(&record.signed_bytes()).unwrap(),
    };
    let record = RestoreRecord {
        signatures: vec![signature],
        ..record.clone()
    };
    let notice = RestoreNotice {
        record,
        rows: Vec::new(),
    };
    Order {
        snapshot: began_with(),
        blake3: file_blake3(snapshot).unwrap(),
        record: SignedRestore::try_from(notice).unwrap(),
    }
}

fn began_with() -> BeganWith {
    BeganWith {
        directory: "groups/000001-0a0b0c0d0e0f0a0b/".into(),
        index: 900,
    }
}

fn keys() -> MapKeys {
    let trust = key_trust(Some(&issuer()), &[vouched(&map_key(0), SIGNED)], &[]);
    MapKeys::new(trust, LeaderTime::from_secs(NOW))
}

/// The first new server. It was in a group of its own for some minutes.
pub(in crate::s3d) fn here() -> Here {
    Here {
        me: 1,
        issuer: Some(issuer()),
        now: LeaderTime::from_secs(NOW),
        place: Place { term: 2, index: 40 },
    }
}

/// RED when somebody adds a table and does not say whether it begins empty: the rows of the lost disks would come back with the accounts, or
/// something about the accounts would be thrown away.
#[test]
fn every_table_begins_empty_or_comes_back() {
    let db = MetaDb::open_memory().unwrap();
    let ask = "select name from sqlite_master where type = 'table' and name not like 'sqlite_%'";
    let mut names = db.conn.prepare(ask).unwrap();
    let names = names.query_map([], |row| row.get::<_, String>(0)).unwrap();
    let names: BTreeSet<String> = names.map(Result::unwrap).collect();
    for name in &names {
        let empty = EMPTIED.contains(&name.as_str());
        let comes_back = name.starts_with("reg_") || name == "sm_meta";
        assert!(empty != comes_back, "{name}");
    }
    for name in EMPTIED {
        assert!(names.contains(name), "there is no table {name}");
    }
}

/// RED when the accounts are not there, when a thrown out phone is back, or when the first new server does not lead the group alone.
#[test]
fn the_first_server_gets_the_accounts_and_a_group_of_its_own() {
    let lost = Lost::new();
    let folder = lost.folder();
    let made = lost.comes_back(&folder);
    let number = RestoreEpoch::new(NOW);
    let expected = Made {
        number,
        accounts: 1,
        spaces: 0,
        left_out: 0,
        stay_out: 1,
    };
    assert_eq!(made, expected);

    let prepared = folder.join(PREPARED);
    let note = std::fs::read(folder.join(READY)).unwrap();
    let ready: Ready = serde_json::from_slice(&note).unwrap();
    assert_eq!((ready.server, ready.number, ready.term), (1, NOW, NOW));
    assert_eq!(ready.blake3, file_blake3(&prepared).unwrap());
    assert!(!folder.join("snapshot.db").exists());

    let db = MetaDb::open(&prepared).unwrap();
    let rows = SqlRegistry::new(&db.conn);
    let newest = azlin_registry::restore::newest_of_storage(&rows).unwrap();
    assert_eq!(newest, number);
    let state = |device| rows.device(device).unwrap().map(|row| row.state);
    assert_eq!(state(&lost.laptop), Some(DeviceState::Active));
    assert_eq!(state(&lost.phone), Some(DeviceState::Revoked));
    for table in EMPTIED {
        let count = format!("select count(*) from {table}");
        let count = db.conn.query_row(&count, [], |row| row.get::<_, i64>(0));
        assert_eq!(count.unwrap(), 0, "{table}");
    }

    let last = db.meta_get("last_applied").unwrap().unwrap();
    let last: Option<LogId<u64>> = postcard::from_bytes(&last).unwrap();
    let last = last.unwrap();
    assert_eq!((last.leader_id.term, last.leader_id.node_id), (NOW, 1));
    assert!(last.index > 900 + INDEX_STEP - 1);
    let members = db.meta_get("membership").unwrap().unwrap();
    let members: StoredMembership<u64, BasicNode> = postcard::from_bytes(&members).unwrap();
    assert_eq!(members.voter_ids().collect::<Vec<u64>>(), [1]);
    assert_eq!(db.leader_time().unwrap(), i64::try_from(NOW).unwrap());
    let group = db.meta_get("group").unwrap().unwrap();
    assert_ne!(group, b"0a0b0c0d0e0f0a0b");
    assert_eq!(BeganWith::of(&db).unwrap(), Some(began_with()));
    assert_eq!(BeganWith::of(&lost.rows).unwrap(), None);
}

/// Two restores of one copy are two groups: a device or a copy that knows the first one must not take the second for it.
#[test]
fn every_restore_makes_a_group_with_another_name() {
    let lost = Lost::new();
    let names = ["one", "two"].map(|name| {
        let folder = lost.dir.path().join(name);
        lost.comes_back(&folder);
        let db = MetaDb::open(&folder.join(PREPARED)).unwrap();
        db.meta_get("group").unwrap().unwrap()
    });
    assert_ne!(names[0], names[1]);
}

/// A server that stood in a group with a high term begins above it. A lower term would be refused by its own log.
#[test]
fn the_term_is_above_every_one_that_this_server_has_heard() {
    let lost = Lost::new();
    let place = Place {
        term: NOW + 5,
        index: 5_000,
    };
    let (_, ready) = lost.is_prepared(&lost.folder(), place);
    assert_eq!(ready.term, NOW + 6);
}

/// Whatever is wrong with an order or with the copy: the server goes on as before. RED when there is a note, because the next start would take it.
#[test]
fn what_does_not_fit_together_does_not_come_back() {
    type Spoil = fn(&Lost, &mut Order, &mut Here);
    type IsWhy = fn(&NotPrepared) -> bool;
    let cases: [(&str, Spoil, IsWhy); 8] = [
        (
            "the server follows another root key",
            |_, _, here| here.issuer = Some(issuer_for(&root_of(9), "eu1")),
            |why| matches!(why, NotPrepared::OtherCluster),
        ),
        (
            "the server follows none",
            |_, _, here| here.issuer = None,
            |why| matches!(why, NotPrepared::OtherCluster),
        ),
        (
            "the operator has read the snapshot of the day before",
            |_, order, _| order.blake3 = "0".repeat(64),
            |why| matches!(why, NotPrepared::OtherSnapshot),
        ),
        (
            "the clock of one of the two computers is an hour off",
            |_, _, here| here.now = LeaderTime::from_secs(NOW - 3_600),
            |why| matches!(why, NotPrepared::Clock { .. }),
        ),
        (
            "a key that the root key does not know has signed",
            |lost, asked, _| {
                let snapshot = lost.folder().join("snapshot.db");
                *asked = order(lost.plan().record(), &snapshot, &map_key(1));
            },
            |why| matches!(why, NotPrepared::Record(_)),
        ),
        (
            "the record is that of one space",
            |lost, asked, _| {
                let record = RestoreRecord {
                    of: RestoreOf::Space {
                        space: SpaceId::from_bytes([1; 16]),
                    },
                    ..lost.plan().record().clone()
                };
                *asked = order(&record, &lost.folder().join("snapshot.db"), &map_key(0));
            },
            |why| matches!(why, NotPrepared::OfOneSpace),
        ),
        (
            "the operator has signed another table",
            |lost, asked, _| {
                let another = Lost::new();
                another.has_a_second_account();
                let snapshot = lost.folder().join("snapshot.db");
                *asked = order(another.plan().record(), &snapshot, &map_key(0));
            },
            |why| matches!(why, NotPrepared::OtherTable),
        ),
        (
            "the snapshot is damaged",
            |lost, asked, _| {
                let snapshot = lost.folder().join("snapshot.db");
                let whole = std::fs::read(&snapshot).unwrap();
                std::fs::write(&snapshot, &whole[..whole.len() / 2]).unwrap();
                asked.blake3 = file_blake3(&snapshot).unwrap();
            },
            |why| matches!(why, NotPrepared::Damaged(_)),
        ),
    ];
    for (what, spoil, is_why) in cases {
        let lost = Lost::new();
        let snapshot = lost.snapshot();
        let (mut order, mut here) = (lost.order(&snapshot), here());
        spoil(&lost, &mut order, &mut here);
        let folder = lost.folder();
        let (beside, today) = (lost.beside(), says(&map_of_today()));
        let made = prepare(&folder, &snapshot, &beside, &order, &today, &here, &keys());
        let why = made.expect_err(what);
        assert!(is_why(&why), "{what}: {why}");
        assert!(!folder.join(READY).exists(), "{what}");
    }
}

/// A person who was thrown out after the snapshot has no device any more, and the list can name a device that the copy does not know.
#[test]
fn a_list_with_unknown_names_is_no_fault() {
    let lost = Lost::new();
    let snapshot = lost.snapshot();
    let order = lost.order(&snapshot);
    let mut beside = lost.beside();
    let day = DayStart::of(LeaderTime::from_secs(NOW));
    let line = |who| Out {
        account: lost.anna,
        who,
        entry: None,
        day,
    };
    beside.add_out(line(Who::Device(DeviceId::from_bytes([99; 16]))));
    beside.add_out(line(Who::Member(MemberId::from_bytes([99; 16]))));
    let folder = lost.folder();
    let today = says(&map_of_today());
    let prepared = prepare(
        &folder,
        &snapshot,
        &beside,
        &order,
        &today,
        &here(),
        &keys(),
    );
    let (made, _) = prepared.unwrap();
    assert_eq!(made.stay_out, 3);
}
