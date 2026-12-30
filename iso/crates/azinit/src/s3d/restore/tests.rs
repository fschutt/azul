//! What a server says to the order to begin with a copy, before anything is prepared.

use azlin_erasure::{Journal, Out, Who};
use azlin_regbase::{AccountId, DayStart, DeviceId};

use super::*;
use crate::s3d::offsite::journal::tests::has_list;
use crate::s3d::offsite::journal::{name_of, tests as list};
use crate::s3d::offsite::tests::{beside, dav_server, has_snapshot};
use crate::s3d::offsite::GroupDir;

/// Noon of the day of the snapshot.
const TAKEN: i64 = 20_000 * 86_400 + 43_200;

fn asked() -> RestoreBeginRequest {
    RestoreBeginRequest {
        group: String::new(),
        snapshot: 900,
        blake3: String::new(),
        journal: String::new(),
        record: String::new(),
    }
}

#[test]
fn what_is_no_record_is_no_order() {
    for record in ["", "zz", "00", "a0"] {
        let asked = RestoreBeginRequest {
            record: record.into(),
            ..asked()
        };
        let why = read(&asked).map(drop).unwrap_err();
        assert_eq!(why.code(), 400, "{record}: {why}");
    }
}

/// RED when a server that has files or accounts takes a copy: what people have written there since would be gone.
#[test]
fn only_an_empty_server_begins_with_a_copy() {
    let db = MetaDb::open_memory().unwrap();
    assert_eq!(has_of_its_own(&db).unwrap(), None);
    let one = |statement: &str| db.conn.execute(statement, []).unwrap();
    one("insert into objects(bucket, key, version, size, etag, created_at, chunks) values ('b', 'k', 1, 1, 'e', 1, x'00')");
    assert_eq!(has_of_its_own(&db).unwrap(), Some("files"));
    one("insert into reg_account(id, row) values (x'01', x'00')");
    assert_eq!(has_of_its_own(&db).unwrap(), Some("accounts"));
    for why in [Refused::NotEmpty("files"), Refused::WrittenSince("files")] {
        assert_eq!(why.code(), 409);
    }
}

/// RED when a second order goes over a database that waits for the next start.
#[test]
fn what_is_prepared_already_stays() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join(FOLDER);
    anew(&folder).unwrap();
    std::fs::write(folder.join("snapshot.db"), b"half of it").unwrap();
    anew(&folder).unwrap();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    std::fs::write(folder.join(start::READY), b"{}").unwrap();
    assert!(anew(&folder).is_err());
    assert!(folder.join(start::READY).exists());
}

/// The operator reads the copy at noon, and names what he has read. RED when the server begins with something else, or without the list of the
/// removed devices.
#[tokio::test]
async fn the_server_begins_with_what_the_operator_has_read() {
    let (url, _dav) = dav_server().await;
    let root = beside(&url, Some([7; 32]), 0);
    let group = GroupDir::named(1, "0a1b2c3d4e5f6071");
    let dir = tempfile::tempdir().unwrap();
    let [file, to] = ["snap.db", "fetched.db"].map(|name| dir.path().join(name));
    MetaDb::open_memory().unwrap().vacuum_into(&file).unwrap();
    let in_group = root.at(&group.dir);
    in_group.ready().await.unwrap();
    has_snapshot(&in_group, &file, 900, TAKEN).await;

    let mut all = Journal::default();
    let mut asked = RestoreBeginRequest {
        group: group.dir.clone(),
        journal: name_of(&all),
        ..asked()
    };
    // nobody kept a list on that day
    let why = fetch(&root, &asked, &to).await.unwrap_err();
    assert_eq!(why.code(), 503, "{why}");

    has_list(&in_group, &all, list::SNAPSHOT).await;
    assert_eq!(fetch(&root, &asked, &to).await.unwrap().lines, all);
    assert_eq!(
        std::fs::read(&to).unwrap(),
        std::fs::read(&file).unwrap(),
        "the same snapshot"
    );

    // an old server still runs somewhere, and somebody throws a phone out there
    all.add_out(Out {
        account: AccountId::from_bytes([1; 16]),
        who: Who::Device(DeviceId::from_bytes([2; 16])),
        entry: Some(3),
        day: DayStart::of(LeaderTime::from_secs(u64::try_from(TAKEN).unwrap())),
    });
    has_list(&in_group, &all, list::SNAPSHOT).await;
    let why = fetch(&root, &asked, &to).await.unwrap_err();
    assert_eq!(why.code(), 400, "{why}");
    asked.journal = name_of(&all);
    assert_eq!(fetch(&root, &asked, &to).await.unwrap().lines, all);

    let another = RestoreBeginRequest {
        group: "groups/000009-ffff/".into(),
        ..asked.clone()
    };
    let why = fetch(&root, &another, &to).await.unwrap_err();
    assert_eq!(why.code(), 400, "{why}");
    let older = RestoreBeginRequest {
        snapshot: 899,
        ..asked
    };
    let why = fetch(&root, &older, &to).await.unwrap_err();
    assert_eq!(why.code(), 503, "{why}");
}
