//! A server that dies over one entry leaves it alone after the third time, and goes on when the operator says so.

use std::collections::BTreeSet;
use std::path::Path;

use azlin_metasafety::guard::{Retry, Taken};
use azlin_metasafety::{EntryHash, LeftAlone, SignedSkip, SkipPlace, SkipRecord, Stuck};
use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::{key_trust, MapTrust};
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use azlin_regbase::{DayStart, LeaderTime, LogIndex, MetaGroupId, SmallText};
use openraft::{CommittedLeaderId, EntryPayload, LogId, Membership};

use super::super::trial::last_applied;
use super::{files, hash_of, passed_over, Entry, Halt, Stops};
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::util::panics::guard_sync;

/// Some time in 2026.
const NOW: LeaderTime = LeaderTime::from_secs(1_798_700_000);

fn place() -> SkipPlace {
    SkipPlace {
        cluster: fixture::issuer().cluster,
        group: MetaGroupId::FIRST,
    }
}

fn trust() -> MapTrust {
    let rows = [fixture::vouched(&fixture::map_key(1), 0)];
    key_trust(Some(&fixture::issuer()), &[], &rows)
}

fn open_as(dir: &Path, db: &MetaDb, release: &str) -> Result<Stops, Halt> {
    let release = SmallText::new(release).unwrap();
    Stops::open(dir, place(), &trust(), db, release)
}

/// A start of the program.
fn open(dir: &Path, db: &MetaDb) -> Stops {
    open_as(dir, db, "release-1").unwrap()
}

fn entry(index: u64) -> Entry {
    Entry {
        log_id: LogId::new(CommittedLeaderId::new(1, 1), index),
        payload: EntryPayload::Normal(RaftRequest::Put {
            bucket: "b".into(),
            key: format!("file-{index}"),
            meta: ObjectMeta::default(),
            if_match: None,
            if_none_match_any: false,
            quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
        }),
    }
}

/// Applies an entry as the state machine does: with its number, in one step.
fn applies(db: &MetaDb, entry: &Entry) -> Result<RaftResponse, MetaError> {
    let EntryPayload::Normal(request) = &entry.payload else {
        panic!("a request");
    };
    let tx = db.conn.unchecked_transaction()?;
    let answer = MetaDb::apply_logged(&tx, entry.log_id.index, None, request, &db.checker)?;
    tx.execute(
        "insert or replace into sm_meta(key, value) values('last_applied', ?1)",
        [postcard::to_allocvec(&Some(entry.log_id)).unwrap()],
    )?;
    tx.commit()?;
    Ok(answer)
}

/// The program dies while it applies `entry`.
fn dies(stops: &Stops, db: &MetaDb, entry: &Entry) {
    let died = guard_sync(|| stops.apply(db, entry, |_, _| panic!("this entry (test)")));
    assert!(died.is_err(), "the entry was not tried");
}

/// `entry` is left alone. That is said without a try.
fn left_alone(stops: &Stops, db: &MetaDb, entry: &Entry) {
    let answer = stops.apply(db, entry, |_, _| panic!("it was tried again"));
    let Err(Halt::LeftAlone(line)) = answer else {
        panic!("not left alone: {answer:?}");
    };
    assert_eq!(line.0, LeftAlone::Stops(at(entry)));
    assert_eq!(stops.stuck(), Some(line));
}

fn word_for(index: u64, entry: EntryHash) -> SignedSkip {
    let key = fixture::map_key(1);
    let record = SkipRecord {
        place: place(),
        index: LogIndex::new(index),
        entry,
        day: DayStart::of(NOW),
    }
    .to_bytes();
    SignedSkip {
        signature: key.sign_skip(&record).unwrap(),
        key: key.public().map_key_id(),
        record,
    }
}

/// The name of an entry.
fn at(entry: &Entry) -> Stuck {
    Stuck {
        index: LogIndex::new(entry.log_id.index),
        entry: hash_of(entry).unwrap(),
    }
}

/// Entry 2 kills the program. Three starts try it, the fourth does not, and entry 1 stays applied. The new release that can
/// apply it goes on by itself.
#[test]
fn an_entry_that_kills_the_server_three_times_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let db = MetaDb::open_memory().unwrap();
    let stops = open(dir.path(), &db);
    assert!(stops.apply(&db, &entry(1), applies).is_ok());
    for _ in 0..3 {
        let stops = open(dir.path(), &db);
        assert_eq!(stops.stuck(), None);
        dies(&stops, &db, &entry(2));
    }
    let stops = open(dir.path(), &db);
    left_alone(&stops, &db, &entry(2));
    assert_eq!(last_applied(&db).unwrap(), 1);

    let stops = open_as(dir.path(), &db, "release-2").unwrap();
    assert_eq!(stops.stuck(), None);
    assert!(stops.apply(&db, &entry(2), applies).is_ok());
    assert_eq!(last_applied(&db).unwrap(), 2);
}

/// A rule that breaks counts without a death. A full disk is not the fault of the entry: it is tried as often as it takes.
#[test]
fn a_full_disk_does_not_count_and_a_broken_rule_does() {
    let dir = tempfile::tempdir().unwrap();
    let db = MetaDb::open_memory().unwrap();
    let full = || {
        MetaError::Sql(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
            None,
        ))
    };
    for _ in 0..5 {
        let stops = open(dir.path(), &db);
        let answer = stops.apply(&db, &entry(1), |_, _| Err(full()));
        assert!(matches!(answer, Err(Halt::Failed(_))), "{answer:?}");
    }
    let stops = open(dir.path(), &db);
    for _ in 0..3 {
        let rule = |_: &MetaDb, _: &Entry| Err(MetaError::Encoding("a row (test)".into()));
        let answer = stops.apply(&db, &entry(1), rule);
        assert!(matches!(answer, Err(Halt::Failed(_))), "{answer:?}");
    }
    left_alone(&stops, &db, &entry(1));
}

/// The operator signs that entry 1 is passed over. It is not applied, meta.db says so, and entry 2 applies. After a restart
/// the server is behind both.
#[test]
fn the_operators_word_passes_an_entry_over() {
    let dir = tempfile::tempdir().unwrap();
    let db = MetaDb::open_memory().unwrap();
    for _ in 0..3 {
        dies(&open(dir.path(), &db), &db, &entry(1));
    }
    let stops = open(dir.path(), &db);
    left_alone(&stops, &db, &entry(1));
    let hash = hash_of(&entry(1)).unwrap();
    let taken = stops.take_skip(word_for(1, hash), &trust(), NOW);
    assert_eq!(taken.unwrap(), Taken::Waits);

    // the word lasts over a restart
    let stops = open(dir.path(), &db);
    let answer = stops.apply(&db, &entry(1), |_, _| panic!("it was tried again"));
    assert!(matches!(answer, Ok(RaftResponse::Error(_))), "{answer:?}");
    assert_eq!(stops.stuck(), None);
    assert_eq!(last_applied(&db).unwrap(), 1);
    assert!(db.object("b", "file-1", false).unwrap().is_none());
    assert_eq!(passed_over(&db.conn).unwrap(), [at(&entry(1))]);

    assert!(stops.apply(&db, &entry(2), applies).is_ok());
    let stops = open(dir.path(), &db);
    assert!(stops.apply(&db, &entry(3), applies).is_ok());
    assert!(db.object("b", "file-3", false).unwrap().is_some());
}

/// A word about another entry with the same number, for example from before a restore, does not count for this one.
#[test]
fn a_word_about_another_entry_does_not_count() {
    let dir = tempfile::tempdir().unwrap();
    let db = MetaDb::open_memory().unwrap();
    for _ in 0..3 {
        dies(&open(dir.path(), &db), &db, &entry(1));
    }
    let stops = open(dir.path(), &db);
    let other = hash_of(&entry(7)).unwrap();
    assert!(stops.take_skip(word_for(1, other), &trust(), NOW).is_ok());
    left_alone(&stops, &db, &entry(1));

    // and a word that somebody changed on its way is not taken
    let mut changed = word_for(1, hash_of(&entry(1)).unwrap());
    *changed.signature.last_mut().unwrap() ^= 1;
    assert!(stops.take_skip(changed, &trust(), NOW).is_err());
    left_alone(&stops, &db, &entry(1));
}

/// "Cannot be read" is not "there is none": this server might try an entry that the others have passed over.
#[test]
fn a_note_that_does_not_read_lets_no_entry_through() {
    let db = MetaDb::open_memory().unwrap();
    for n in 0..2 {
        let dir = tempfile::tempdir().unwrap();
        let file = files(dir.path())[n].clone();
        for bytes in [b"".as_slice(), b"half a no"] {
            std::fs::write(&file, bytes).unwrap();
            let opened = open_as(dir.path(), &db, "release-1");
            assert!(
                matches!(opened, Err(Halt::NotKnown(_))),
                "{} reads as {bytes:?}",
                file.display()
            );
        }
    }
}

/// A log without such an entry leaves no note behind, and a snapshot moves this server on.
#[test]
fn a_sound_log_leaves_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let db = MetaDb::open_memory().unwrap();
    let stops = open(dir.path(), &db);
    for index in 1..5 {
        assert!(stops.apply(&db, &entry(index), applies).is_ok());
    }
    let [note, skips] = files(dir.path());
    assert!(!note.exists() && !skips.exists());
    // entry 9 after a snapshot that goes up to entry 8
    assert!(matches!(
        stops.apply(&db, &entry(9), applies),
        Err(Halt::NotKnown(_))
    ));
    stops.snapshot(8).unwrap();
    assert!(stops.apply(&db, &entry(9), applies).is_ok());
    assert!(!note.exists());
}

/// The disk under meta.db was the fault, and it is a new one now. The operator says "try it again", and the entry applies.
#[test]
fn an_entry_is_tried_again_when_the_operator_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let db = MetaDb::open_memory().unwrap();
    for _ in 0..3 {
        dies(&open(dir.path(), &db), &db, &entry(1));
    }
    let stops = open(dir.path(), &db);
    let none = LogIndex::new(0);
    // the word names another entry than the one that stopped this server
    let other = stops.retry(at(&entry(2))).unwrap();
    assert_eq!(other, Retry::NotStuck { applied: none });
    left_alone(&stops, &db, &entry(1));

    assert_eq!(stops.retry(at(&entry(1))).unwrap(), Retry::TriesAgain);
    assert_eq!(stops.stand().stuck, None);
    // and that lasts over a restart
    let stops = open(dir.path(), &db);
    assert!(stops.apply(&db, &entry(1), applies).is_ok());
    assert_eq!(last_applied(&db).unwrap(), 1);
}

/// The other servers have the word that entry 1 is passed over. If this one applied it, its state would be another one than theirs.
#[test]
fn an_entry_that_is_to_be_passed_over_is_not_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let db = MetaDb::open_memory().unwrap();
    for _ in 0..3 {
        dies(&open(dir.path(), &db), &db, &entry(1));
    }
    let stops = open(dir.path(), &db);
    let word = word_for(1, hash_of(&entry(1)).unwrap());
    stops.take_skip(word, &trust(), NOW).unwrap();
    assert_eq!(stops.stand().waiting, [at(&entry(1))]);
    assert_eq!(stops.retry(at(&entry(1))).unwrap(), Retry::SkipWaits);
    let answer = stops.apply(&db, &entry(1), |_, _| panic!("it was tried again"));
    assert!(matches!(answer, Ok(RaftResponse::Error(_))), "{answer:?}");
    assert!(stops.stand().waiting.is_empty());
}

/// A purge of a drive with a million files applies for seconds. The status page answers meanwhile.
#[test]
fn the_status_does_not_wait_for_an_entry() {
    let dir = tempfile::tempdir().unwrap();
    let db = MetaDb::open_memory().unwrap();
    let stops = open(dir.path(), &db);
    let answer = stops.apply(&db, &entry(1), |db, entry| {
        let other = std::thread::scope(|threads| threads.spawn(|| stops.stand()).join());
        assert_eq!(other.unwrap().applied.get(), 0);
        applies(db, entry)
    });
    assert!(answer.is_ok());
    assert_eq!(stops.stand().applied.get(), 1);
}

/// Entry 10 comes after entry 9, although its name sorts before. A row that does not read is not left out in silence.
#[test]
fn the_entries_that_were_passed_over_are_named_newest_first() {
    let db = MetaDb::open_memory().unwrap();
    for index in [9, 10, 2] {
        let hash = at(&entry(index)).entry.to_string();
        let name = format!("passed_over {index}");
        db.meta_set(&name, hash.as_bytes()).unwrap();
    }
    let named = passed_over(&db.conn).unwrap();
    assert_eq!(named, [at(&entry(10)), at(&entry(9)), at(&entry(2))]);
    db.meta_set("passed_over 11", b"no hash").unwrap();
    assert!(passed_over(&db.conn).is_err());
}

/// A new group begins with the list of its servers, and openraft gives that entry the number 0. It applies, and the entries behind it
/// are watched as in every other log.
#[test]
fn the_entry_that_a_group_begins_with_has_the_number_0() {
    let dir = tempfile::tempdir().unwrap();
    let db = MetaDb::open_memory().unwrap();
    let stops = open(dir.path(), &db);
    let servers = Membership::new(vec![BTreeSet::from([1])], None);
    let first = Entry {
        log_id: LogId::default(),
        payload: EntryPayload::Membership(servers),
    };
    let answer = stops.apply(&db, &first, |db, entry| {
        let number = postcard::to_allocvec(&Some(entry.log_id)).unwrap();
        db.meta_set("last_applied", &number)?;
        Ok(RaftResponse::Ok)
    });
    assert!(answer.is_ok(), "{answer:?}");
    assert!(stops.apply(&db, &entry(1), applies).is_ok());
    assert_eq!(stops.stand().applied.get(), 1);
}
