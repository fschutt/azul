//! The pages of a shelf, against the real tables of the metadata.

use azlin_regbase::{AccountId, SpaceId};
use azlin_wire::ids::ObjectClass;

use super::*;

const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);
const SPACE: SpaceId = SpaceId::from_bytes([4; 16]);

fn shelf(space: SpaceId, class: ObjectClass) -> Shelf {
    Shelf::of(&ACCOUNT, &space, class)
}

/// An object as the metadata has it. `deleted`: nothing for one that is there, the second in which it was deleted, or 0 for
/// one that was given up.
fn put(db: &MetaDb, shelf: &Shelf, name: &str, version: i64, deleted: Option<i64>) {
    let sql =
        "insert into objects(bucket, key, version, size, etag, created_at, chunks, deleted_at) \
               values(?1, ?2, ?3, 10, ?4, 1, x'', ?5)";
    let key = format!("{}{name}", shelf.prefix());
    let mark = format!("mark {name} {version}");
    let row = params![shelf.bucket().as_str(), key, version, mark, deleted];
    db.conn.execute(sql, row).unwrap();
}

/// The names and versions of one page.
fn names(db: &MetaDb, shelf: &Shelf, which: WhichObjects, after: Option<&str>) -> Vec<String> {
    let after = after.map(|name| format!("{}{name}", shelf.prefix()));
    let rows = page(db, shelf, which, after.as_deref()).unwrap();
    let rows = rows.into_iter().map(|row| {
        let name = row.key.strip_prefix(shelf.prefix()).unwrap();
        let mark = row.mark.strip_prefix("mark ").unwrap();
        assert!(mark.starts_with(name), "{mark} is the mark of {name}");
        mark.to_string()
    });
    rows.collect()
}

/// RED when a deleted file looks like one that is there, and when one that nobody can bring back is offered.
#[test]
fn what_is_there_and_what_was_deleted_are_two_lists() {
    let db = MetaDb::open_memory().unwrap();
    let packs = shelf(SPACE, ObjectClass::Pack);
    put(&db, &packs, "a", 1, None);
    put(&db, &packs, "b", 2, Some(50));
    // it was deleted twice, and the newer one comes back
    put(&db, &packs, "c", 3, Some(50));
    put(&db, &packs, "c", 5, Some(60));
    // there is one with this name again
    put(&db, &packs, "d", 4, Some(50));
    put(&db, &packs, "d", 6, None);
    // it was given up
    put(&db, &packs, "e", 7, Some(0));
    let list = |which, after| names(&db, &packs, which, after);
    assert_eq!(list(WhichObjects::There, None), ["a 1", "d 6"]);
    assert_eq!(list(WhichObjects::There, Some("a")), ["d 6"]);
    assert!(list(WhichObjects::There, Some("d")).is_empty());
    assert_eq!(list(WhichObjects::Hidden, None), ["b 2", "c 5"]);
    assert_eq!(list(WhichObjects::Hidden, Some("b")), ["c 5"]);
}

/// RED when the list of one space has a name out of another one: whoever reads in one of them would learn what the other has.
#[test]
fn a_shelf_ends_where_the_next_one_begins() {
    let db = MetaDb::open_memory().unwrap();
    let mut beside = *SPACE.as_bytes();
    beside[15] += 1;
    let mut before = *SPACE.as_bytes();
    before[15] -= 1;
    let classes = [
        ObjectClass::Pack,
        ObjectClass::Repository,
        ObjectClass::Drop,
    ];
    let spaces = [before, *SPACE.as_bytes(), beside].map(SpaceId::from_bytes);
    let shelves = spaces.map(|space| classes.map(|class| shelf(space, class)));
    for (version, shelf) in (1..).zip(shelves.iter().flatten()) {
        put(&db, shelf, "x", version, None);
    }
    for (version, shelf) in (1..).zip(shelves.iter().flatten()) {
        let there = names(&db, shelf, WhichObjects::There, None);
        assert_eq!(there, [format!("x {version}")]);
    }
    // the same space in the bucket of another account
    let other = Shelf::of(&AccountId::from_bytes([2; 16]), &SPACE, ObjectClass::Pack);
    assert!(names(&db, &other, WhichObjects::There, None).is_empty());
}

/// RED when one read brings a whole space, and when a name is missing where one page ends and the next one begins.
#[test]
fn a_long_shelf_comes_in_pages() {
    let db = MetaDb::open_memory().unwrap();
    let packs = shelf(SPACE, ObjectClass::Pack);
    let whole: Vec<String> = (0..2_500).map(|number| format!("{number:05}")).collect();
    db.conn.execute_batch("begin").unwrap();
    for (version, name) in (1..).zip(&whole) {
        put(&db, &packs, name, version, None);
    }
    db.conn.execute_batch("commit").unwrap();
    let mut read = Vec::new();
    let mut after: Option<String> = None;
    for wanted in [1_000, 1_000, 500, 0] {
        let rows = page(&db, &packs, WhichObjects::There, after.as_deref()).unwrap();
        assert_eq!(rows.len(), wanted);
        after = rows.last().map(|row| row.key.clone()).or(after);
        read.extend(rows.into_iter().map(|row| row.key));
    }
    let whole = whole.iter().map(|name| format!("{}{name}", packs.prefix()));
    assert_eq!(read, whole.collect::<Vec<_>>());
}

/// A space can have ten million files and three deleted ones. RED when a page reads more rows than it shows: such a list
/// holds up everybody else who reads.
#[test]
fn each_page_reads_only_its_own_rows() {
    let db = MetaDb::open_memory().unwrap();
    for (which, index) in [
        (WhichObjects::There, "objects_current"),
        (WhichObjects::Hidden, "objects_hidden"),
    ] {
        let ask = format!("explain query plan {}", question(which));
        let mut ask = db.conn.prepare(&ask).unwrap();
        let steps = ask.query_map(params!["b", "s/", "s0", 1_000], |row| row.get(3));
        let steps: rusqlite::Result<Vec<String>> = steps.unwrap().collect();
        let steps = steps.unwrap();
        let page = format!("USING INDEX {index} (bucket=? AND key>? AND key<?)");
        assert!(steps[0].contains(&page), "{steps:?}");
        // the rows come out of the index in their order, and each look for a newer one goes straight to its key
        assert!(!steps.iter().any(|step| step.contains("SCAN")), "{steps:?}");
        assert!(
            !steps.iter().any(|step| step.contains("B-TREE")),
            "{steps:?}"
        );
    }
}
