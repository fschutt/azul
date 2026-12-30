//! Whoever is full can still delete, and nobody stores a file with that.

use azlin_proto::contract4::native::Status;
use azlin_proto::control::{Bucket as Row, ReadOnlyWhy};
use azlin_proto::raft::{ObjectMeta, Proof, RaftResponse, Sure};
use azlin_regbase::LeaderTime;
use azlin_registry::dispatch::sync::{HeadDone, OrderDone, OrderSays, SyncReply};
use azlin_registry::sync_rows::HeadPlace;
use azlin_seams::Epoch;
use azlin_wire::bad::Bad;
use azlin_wire::head::Header;
use azlin_wire::ids::{Again, HeadHash, HeadNumber, ObjectName};
use azlin_wire::refuse::{QuotaExceeded, QuotaLine, Refusal};
use azlin_wire::values::{Amount, List};
use azlin_wire::verbs::{
    Deleted, Deletions, Expected, HeadSet, HeadSetAnswer, ObjectDelete, ObjectDeleteAnswer,
    PackCommitAnswer,
};

use super::super::between::Broke;
use super::super::names::Place;
use super::super::test_bed::{name_of, new_head, pack, part, record, row, Bed, ALICE, HERS, NOW};
use super::*;
use crate::s3d::meta::db::MetaDb;
use crate::s3d::placed::tests::{MemMeta, ROOMY};
use crate::s3d::{seal_entry, LeaderView};

const MIB: u64 = 1 << 20;
const PLAN: u64 = 1 << 30;
const MORE: u64 = PLAN + INDEX_ALLOWANCE;
/// What a node that lies would say.
const ANY: u64 = u64::MAX;

/// Why an account has no room for a file.
#[derive(Debug, Clone, Copy)]
enum Case {
    Full,
    /// Nobody paid for it, and when that began it was full.
    FullAndUnpaid,
    /// It went to a smaller plan than it needs, and then nobody paid for it.
    OverItsPlanAndUnpaid,
}

async fn deletes_and_goes_on(case: Case) {
    let bed = Bed::new();
    let alice = bed.laptop().await;
    let (old, new) = (pack(50_000), pack(40_000));
    let plan = |bytes| {
        let plan = ByteSize::new(bytes);
        bed.desk.change(&ALICE, |row| row.quota_bytes = plan);
    };
    let (file, _) = bed.store(&alice, HERS, &old).await;
    let full = old.len() as u64;
    match case {
        Case::Full => plan(full),
        Case::FullAndUnpaid => {
            plan(full);
            bed.desk.freeze(&ALICE);
        }
        Case::OverItsPlanAndUnpaid => {
            plan(1_000);
            bed.desk.freeze(&ALICE);
        }
    }
    let got = bed.ask(&alice, bed.put(HERS, &new), &new).await;
    assert_ne!(got.status(), Status::Ok, "{case:?}: a file");

    // the device writes down that the file is gone, and then its bytes go
    let entry = pack(500);
    let sent = bed.part(&alice, "log/1", &entry).await;
    sent.done::<PackCommitAnswer>();
    let head = HeadSet {
        space: HERS,
        expected: Expected::Never,
        key_epoch: Epoch::new(1).unwrap(),
    };
    let new_head = new_head(b"a head without the file", &part("log/1"), &entry);
    bed.desk.will_say(SyncReply::Head(HeadDone {
        again: Again::Now,
        at: HeadPlace {
            number: HeadNumber::new(1).unwrap(),
            hash: HeadHash::from_bytes([1; 48]),
            time: LeaderTime::from_secs(NOW),
        },
    }));
    let head = bed.ask(&alice, head, &new_head.encode().unwrap()).await;
    head.done::<HeadSetAnswer>();
    let outcomes = List::new(vec![Deleted::Gone]).unwrap();
    bed.desk.will_say(SyncReply::Ordered(OrderDone {
        again: Again::Now,
        says: OrderSays::Deleted(Deletions { outcomes }),
    }));
    let order = record().encode().unwrap();
    let gone = bed.ask(&alice, ObjectDelete { space: HERS }, &order).await;
    gone.done::<ObjectDeleteAnswer>();
    // that is what the registry of a real node does with the order
    bed.hide(&file);

    match case {
        Case::Full => {}
        Case::FullAndUnpaid | Case::OverItsPlanAndUnpaid => {
            // somebody pays again
            bed.desk.change(&ALICE, |row| row.read_only = false);
            plan(full);
        }
    }
    bed.store(&alice, HERS, &new).await;
}

/// RED without the little more: the entry is refused, and the account stays full for good.
#[tokio::test]
async fn a_full_account_records_a_deletion_and_then_takes_a_file_again() {
    deletes_and_goes_on(Case::Full).await;
}

#[tokio::test]
async fn an_account_that_was_full_when_it_was_frozen_records_a_deletion() {
    deletes_and_goes_on(Case::FullAndUnpaid).await;
}

/// RED when the line of a read-only account is never more than its plan.
#[tokio::test]
async fn an_account_over_a_smaller_plan_records_a_deletion() {
    deletes_and_goes_on(Case::OverItsPlanAndUnpaid).await;
}

/// The pack is small enough for an entry, and the client says that it is a file. RED when the size decides: up to 64
/// MiB are then sent and thrown away, and take the room meanwhile that the head needs. The body breaks off at once,
/// so whoever reads it says that instead. The number in the refusal is what somebody pays for.
#[tokio::test]
async fn a_file_pack_of_a_full_account_is_refused_before_its_body() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let old = pack(5_000);
    bed.store(&alice, HERS, &old).await;
    let full = old.len() as u64;
    bed.desk
        .change(&ALICE, |row| row.quota_bytes = ByteSize::new(full));
    let entries = bed.desk.entries();
    let new = pack(1_000);
    let breaks = Some(Broke::Wrong(Bad::CutOff));
    let ask = bed.put(HERS, &new);
    let (got, _) = bed.ask_after(&alice, ask, b"", breaks).await;
    let refusal: Refusal = QuotaExceeded {
        line: QuotaLine::Storage,
        used: Amount::of(full),
        limit: Amount::of(full),
    }
    .into();
    assert_eq!(got.refused(), refusal);
    assert_eq!(bed.desk.entries(), entries);
}

fn paid() -> Row {
    Row {
        quota_bytes: ByteSize::new(PLAN),
        ..row(&ALICE)
    }
}

fn unpaid() -> Row {
    Row {
        read_only: true,
        read_only_reason: ReadOnlyWhy::Unpaid,
        ..paid()
    }
}

/// The line with which the leader logs an entry that another node proposed.
fn logged(db: &MetaDb, row: &Row, held: Option<u64>, entry: RaftRequest) -> (RaftRequest, u64) {
    let rows = ControlSnapshot {
        buckets: vec![row.clone()],
        ..ControlSnapshot::default()
    };
    let frozen_bytes = held.map(|held| (row.name.clone(), held));
    let leader = LeaderView {
        db,
        snap: &rows,
        frozen_bytes: &frozen_bytes.into_iter().collect(),
        now: 1_000,
        sure: Sure::Agreed,
        me: 1,
        group_speaks_6: false,
    };
    let mut entry = seal_entry(&leader, entry, 2, None).unwrap();
    let line = match entry.quota_mut() {
        Some((_, QuotaCheck::Enforce(StoredBytes(line)))) => *line,
        other => panic!("{other:?}"),
    };
    (entry, line)
}

fn line_of(row: &Row, held: Option<u64>, entry: RaftRequest) -> u64 {
    let db = MetaDb::open_memory().unwrap();
    logged(&db, row, held, entry).1
}

fn commit(bucket: &str, key: &str, size: u64) -> RaftRequest {
    RaftRequest::Commit {
        bucket: bucket.to_string(),
        key: key.to_string(),
        meta: ObjectMeta {
            size: ByteSize::new(size),
            ..ObjectMeta::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::Enforce(StoredBytes(ANY)),
        proof: Proof::default(),
    }
}

/// Room for a body without a name.
fn open(bucket: &str, session: u8, reserved: u64, proposed: u64) -> RaftRequest {
    RaftRequest::SessionOpen {
        bucket: bucket.to_string(),
        session: [session; 16],
        nonce: [session; 32],
        reserved,
        chunk_limit: 1,
        ttl_secs: 60,
        at: 0,
        quota: QuotaCheck::Enforce(StoredBytes(proposed)),
        replaces: None,
    }
}

fn key(name: &ObjectName) -> String {
    Place::object(&ALICE, &HERS, name).key().to_string()
}

/// The leader reads from the key what it is. RED when it believes the node: one that lies then stores 64 MiB of
/// files in every account that is full.
#[test]
fn a_file_gets_no_allowance_whatever_the_node_says() {
    let alice = ALICE.to_string();
    let entry = key(&part("log/1"));
    assert_eq!(line_of(&paid(), None, commit(&alice, &entry, 1)), MORE);
    let most = commit(&alice, &entry, INDEX_OBJECT_MAX);
    assert_eq!(line_of(&paid(), None, most), MORE);

    let file = key(&name_of(&pack(10)));
    let drop = format!("s/{HERS}/.azlin/drop/{0}/{0}", "d1".repeat(16));
    let no_name = format!("s/{HERS}/.azlin/meta/Log");
    for key in [
        ".azlin/meta/log/1",
        "s/x/.azlin/head",
        &file,
        &drop,
        &no_name,
    ] {
        let line = line_of(&paid(), None, commit(&alice, key, 1));
        assert_eq!(line, PLAN, "{key}");
        // an unpaid account has its old line for these: the lower of its plan and of what it held and 64 MiB
        let line = line_of(&unpaid(), Some(10), commit(&alice, key, 1));
        assert_eq!(line, 10 + INDEX_ALLOWANCE, "{key}");
        let line = line_of(&unpaid(), Some(2 * PLAN), commit(&alice, key, 1));
        assert_eq!(line, PLAN, "{key}");
    }
    // Old messages that were packed go out of the metadata, so a full account may do that. Their pack has the name of a
    // pack, and its mark says what it is.
    let marked = |mark: &str| {
        let mut entry = commit(&alice, &file, 1);
        if let RaftRequest::Commit { meta, .. } = &mut entry {
            meta.etag = format!("{mark}-{}", "ab".repeat(32));
        }
        line_of(&paid(), None, entry)
    };
    assert_eq!((marked("records"), marked("pack")), (MORE, PLAN));
    let too_long = commit(&alice, &entry, INDEX_OBJECT_MAX + 1);
    assert_eq!(line_of(&paid(), None, too_long), PLAN);
    // the same key in a bucket of the old door
    let old = Row {
        name: "d-a".to_string(),
        ..paid()
    };
    assert_eq!(line_of(&old, None, commit("d-a", &entry, 1)), PLAN);
    assert_eq!(line_of(&old, None, open("d-a", 1, 1, ANY)), PLAN);

    // Without a name there is only the word of the node. It wins room for one entry, and no more than that.
    assert_eq!(line_of(&paid(), None, open(&alice, 1, 1, ANY)), MORE);
    assert_eq!(line_of(&paid(), None, open(&alice, 1, 1, PLAN)), PLAN);
    assert_eq!(line_of(&paid(), None, open(&alice, 1, 1, 7)), PLAN);
    let long = open(&alice, 1, INDEX_OBJECT_MAX + 1, ANY);
    assert_eq!(line_of(&paid(), None, long), PLAN);
}

/// What an unpaid account held counts, and not its plan. As long as nobody has written that down, there is no line
/// from which the little more could begin.
#[test]
fn an_unpaid_account_has_the_line_of_the_day_it_was_frozen() {
    let alice = ALICE.to_string();
    let entry = || commit(&alice, &key(&part("log/1")), 1);
    for held in [0, PLAN, 2 * PLAN] {
        let line = held + INDEX_ALLOWANCE;
        assert_eq!(line_of(&unpaid(), Some(held), entry()), line);
        let session = open(&alice, 1, 1, ANY);
        assert_eq!(line_of(&unpaid(), Some(held), session), line);
        assert_eq!(line_of(&unpaid(), Some(held), open(&alice, 1, 1, 7)), 7);
    }
    assert_eq!(line_of(&unpaid(), None, entry()), PLAN);
    // in this state it takes no entries at all, so it gets nothing for them
    let moving = Row {
        read_only_reason: ReadOnlyWhy::Moving,
        ..unpaid()
    };
    assert_eq!(line_of(&moving, Some(PLAN), entry()), PLAN);
    // and an account without a plan stores nothing
    let none = Row {
        quota_bytes: ByteSize::new(0),
        ..paid()
    };
    assert_eq!(line_of(&none, None, entry()), 0);
    assert_eq!(line_of(&none, None, open(&alice, 1, 1, ANY)), 0);
}

/// A guest has a limit of his own, and it is the one that counts for him.
#[test]
fn a_guest_gets_no_allowance() {
    let alice = ALICE.to_string();
    let rows = ControlSnapshot {
        buckets: vec![paid()],
        ..ControlSnapshot::default()
    };
    let entry = commit(&alice, &key(&part("log/1")), 1);
    assert_eq!(
        of_entry(&entry, &rows, 0, None),
        Some(StoredBytes(MORE)),
        "of the owner"
    );
    let charged = RaftRequest::Charged {
        share: "s_1".to_string(),
        cap_bytes: 5,
        inner: Box::new(entry),
    };
    assert_eq!(of_entry(&charged, &rows, 0, None), None);
}

/// Forty entries of 2 MiB come at the same time to an account that is full. Each fits alone. RED when the node
/// counts and the group does not: all forty are then there.
#[test]
fn the_allowance_is_given_once() {
    let alice = ALICE.to_string();
    let fits = (INDEX_ALLOWANCE / (2 * MIB)) as usize;
    let filled = || {
        let group = MemMeta::new();
        let file = RaftRequest::Put {
            bucket: alice.clone(),
            key: key(&name_of(&pack(10))),
            meta: ObjectMeta {
                size: ByteSize::new(PLAN),
                ..ObjectMeta::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: ROOMY,
        };
        assert!(matches!(group.apply(&file), RaftResponse::Written { .. }));
        group
    };
    // before they are sent
    let group = filled();
    let mut taken = 0;
    for session in 0..40 {
        let ask = open(&alice, session, 2 * MIB, ANY);
        let ask = group.with_db(|db| logged(db, &paid(), None, ask).0);
        match group.apply(&ask) {
            RaftResponse::Ok => taken += 1,
            said => assert_eq!(said, RaftResponse::QuotaExceeded),
        }
    }
    assert_eq!(taken, fits);
    // and when they get their names
    let group = filled();
    let entries: Vec<RaftRequest> = (0..40)
        .map(|n| {
            let entry = RaftRequest::Put {
                bucket: alice.clone(),
                key: key(&part(&format!("log/{n}"))),
                meta: ObjectMeta {
                    size: ByteSize::new(2 * MIB),
                    ..ObjectMeta::default()
                },
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            };
            group.with_db(|db| logged(db, &paid(), None, entry).0)
        })
        .collect();
    let said = entries.iter().map(|entry| group.apply(entry));
    let written = said.filter(|said| matches!(said, RaftResponse::Written { .. }));
    assert_eq!(written.count(), fits);
}

/// The node asks before the body comes and the leader for the entry, and both ask here. RED when what guests left
/// behind is taken off in another way at one of them: the node then refuses what the leader would take.
#[test]
fn what_counts_beside_is_taken_off_the_plan_and_not_the_allowance() {
    let plan = ByteSize::new(100 * MIB);
    let held = ByteSize::new(300 * MIB);
    let rooms = [
        (Room::Plan { plan }, 100, 70, 0),
        (Room::PlanAndMore { plan }, 164, 134, 64),
        (Room::HeldAndMore { held, plan }, 364, 364, 364),
    ];
    for (room, nothing, some, more_than_all) in rooms {
        for (beside, line) in [(0, nothing), (30, some), (500, more_than_all)] {
            let (beside, line) = (beside * MIB, line * MIB);
            assert_eq!(room.line(beside), line, "{room:?} {beside}");
            let used = |own| Used { own, beside };
            let (whole, more) = (ByteSize::new(line), ByteSize::new(line + 1));
            assert!(room.takes(used(0), whole), "{room:?} {beside}");
            assert!(!room.takes(used(0), more), "{room:?} {beside}");
            assert!(!room.takes(used(1), whole), "{room:?} {beside}");
        }
        assert_eq!(room.plan(), plan);
    }
}

/// Somebody with a big plan has a big index, and tidies it up when he is full. RED with 64 MiB for everybody.
#[test]
fn a_big_account_gets_more_room_for_its_index() {
    const TB: u64 = 1_000_000_000_000;
    let small = Room::PlanAndMore {
        plan: ByteSize::new(PLAN),
    };
    assert_eq!(small.line(0), PLAN + 64 * MIB);
    let big = ByteSize::new(20 * TB);
    // the index of its packs has about 1/32,000 of the bytes, and it writes a new one beside the old one
    let index = big.get() / 32_000;
    let left = |room: Room, held: u64| room.line(0) - held;
    assert!(left(Room::PlanAndMore { plan: big }, big.get()) > 2 * index);
    // he went to a small plan, and still has the index of all that he held
    let smaller = Room::HeldAndMore {
        held: big,
        plan: ByteSize::new(PLAN),
    };
    assert!(left(smaller, big.get()) > 2 * index);
    // a file gets none of it
    assert_eq!(Room::Plan { plan: big }.line(0), big.get());
    // and an account without a plan has nothing that it could delete
    let none = Room::PlanAndMore {
        plan: ByteSize::new(0),
    };
    assert_eq!(none.line(0), 0);
}
