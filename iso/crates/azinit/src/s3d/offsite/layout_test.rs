use super::*;
use crate::s3d::offsite::{object_path, sidecar_path, snapshot_path, CURSOR};

/// RED when a name that the copier makes is not on the list: the copy would stand still.
#[test]
fn every_name_the_copier_makes_is_on_the_list() {
    let object = object_path("photos", "a/b c.jpg", 12_345_678);
    let snapshot = snapshot_path(u64::MAX);
    let journal = format!("journal/020817/{}.list", "0a".repeat(16));
    for (path, kind) in [
        (object.clone(), Kind::Object),
        (sidecar_path(&object), Kind::Sidecar),
        (snapshot.clone(), Kind::Snapshot),
        (sidecar_path(&snapshot), Kind::SnapshotInfo),
        (CURSOR.to_string(), Kind::Cursor),
        (journal, Kind::Journal),
    ] {
        let state = State::Whole;
        assert_eq!(file(&path), Some(File { kind, state }), "{path}");
        let state = State::Part;
        assert_eq!(file(&part_of(&path)), Some(File { kind, state }), "{path}");
        let dir = &path[..path.rfind('/').map_or(0, |at| at + 1)];
        assert!(is_dir(dir), "{dir}");
    }
    assert!(is_dir("objects/") && is_dir("groups/"));
    assert!(is_group("") && is_group(&GroupDir::named(1, "01ABCdef").dir));
}

/// RED when the store can say a name that is not one of the copy.
#[test]
fn a_name_that_is_not_one_of_the_copy_is_no_name() {
    let object = object_path("photos", "a", 7);
    let up = object.replace("objects/", "objects/../");
    let twice = part_of(&part_of(&object));
    let query = format!("{object}?a=b");
    let encoded = object.replace("objects/", "objects%2F");
    let (upper, short) = (object.to_uppercase(), object.replace("0000", "000"));
    for path in [
        "",
        "/",
        "cursor.json/",
        "/cursor.json",
        "../cursor.json",
        "backups/prod-2026-12-30.age",
        "meta/snap-1.db",
        "meta/snap-00000000000000000001.db/x",
        "meta/../cursor.json",
        "meta/",
        "journal/020817/x.list",
        "journal/20817/0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a.list",
        "journal/020817/../0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a.list",
        &up,
        &twice,
        &query,
        &encoded,
        &upper,
        &short,
    ] {
        assert_eq!(file(path), None, "{path}");
    }
    for dir in [
        "backups/",
        "objects",
        "objects//",
        "../",
        "objects/../",
        "objects/x/",
        "journal/x/",
        "journal/020817/020817/",
        "objects/0000000000000001/../",
        "/",
    ] {
        assert!(!is_dir(dir), "{dir}");
    }
    for dir in [
        "groups/",
        "groups/1-a/",
        "groups/000001-a",
        "groups/000001-/",
        "groups/000001-../",
        "groups/000001-a/b/",
        "groups/000001-a//",
        "groups/000000-a/",
        "backups/",
        "/",
    ] {
        assert!(!is_group(dir), "{dir}");
    }
}
