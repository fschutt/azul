use serde_json::json;

use super::*;

const PHOTOS: &str = "0123456789abcdef0123456789abcdef";
const GONE: &str = "fedcba9876543210fedcba9876543210";

fn record() -> Value {
    json!({
        "format": FORMAT, "version": VERSION, "features": ["folders"], "generation": 7, "updated_at": 5, "updated_by": "laptop",
        "files": { "Photos/a.jpg": { "hash": "h", "mtime_ns": u64::MAX }, "Photos.txt": { "hash": "t" } },
        "deleted": { "Photos/old.jpg": { "hash": "o" }, "photos/a.jpg": { "hash": "x" } },
        "folders": { "Photos": { "id": PHOTOS, "gen": 3, "device": "laptop" }, "Photos 2": { "id": GONE, "gen": 3, "device": "laptop" } },
        "deleted_folders": { "Photos/empty": { "id": GONE, "gen": 4, "at": 9, "device": "laptop" }, "photos": { "id": GONE, "gen": 1, "at": 9, "device": "laptop" } },
    })
}

fn after(record: &Value, from: &str, to: &str, folders: &[&str]) -> Option<Value> {
    let folders = folders.iter().map(ToString::to_string).collect();
    match renamed(&serde_json::to_vec(record).unwrap(), from, to, &folders) {
        Renamed::Changed(bytes) => Some(serde_json::from_slice(&bytes).unwrap()),
        Renamed::NotOurs => None,
    }
}

#[test]
fn a_renamed_folder_keeps_its_id_and_what_the_record_says_of_its_files() {
    let new = after(&record(), "Photos", "photos", &["Photos", "Photos/june"]).unwrap();
    assert_eq!(new["files"], json!({ "photos/a.jpg": { "hash": "h", "mtime_ns": u64::MAX }, "Photos.txt": { "hash": "t" } }));
    assert_eq!(new["folders"]["photos"], record()["folders"]["Photos"]);
    assert_eq!(new["folders"]["Photos 2"], record()["folders"]["Photos 2"], "another folder");
    // Every computer knows this one by the id of its old name.
    assert_eq!(new["folders"]["photos/june"]["id"], json!(derived_folder_id("Photos/june")));
    assert_eq!(new["folders"].as_object().unwrap().len(), 3);
    assert_eq!(new["generation"], json!(8));
    assert_eq!((&new["updated_at"], &new["updated_by"]), (&json!(5), &json!("laptop")), "what this code does not know stays");
}

/// A computer that was off finds what was deleted in the folder by its new name, and one that lost its state by the old one.
#[test]
fn deletes_have_both_names_and_none_of_something_that_is_there() {
    let new = after(&record(), "Photos", "photos", &["Photos"]).unwrap();
    let names = |list: &str| new[list].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(names("deleted"), ["Photos/old.jpg", "photos/old.jpg"]);
    assert_eq!(names("deleted_folders"), ["Photos/empty", "photos/empty"]);
}

#[test]
fn a_record_that_this_version_does_not_know_stays_as_it_is() {
    for (field, value) in [("version", json!(VERSION + 1)), ("features", json!(["folders", "colours"])), ("format", json!("x")), ("files", json!([]))] {
        let mut newer = record();
        newer[field] = value;
        assert_eq!(after(&newer, "Photos", "photos", &["Photos"]), None, "{field}");
    }
    assert_eq!(renamed(b"{\"format\": ", "a", "b", &BTreeSet::new()), Renamed::NotOurs);
}

#[test]
fn the_records_that_name_a_folder_are_those_of_the_folders_that_both_names_are_in() {
    assert_eq!(above_both("Photos/", "photos/"), [""]);
    assert_eq!(above_both("team/a/Photos/", "team/a/photos/"), ["", "team/", "team/a/"]);
    assert_eq!(above_both("team/a/Photos/", "team/b/Photos/"), ["", "team/"]);
    assert_eq!(above_both("team/a/", "team/"), [""]);
    assert_eq!(above_both("Photos/", ".azdrive-trash/20261229/Photos/"), [""], "a deleted folder is a renamed one, and can come back");
    assert!(above_both("Photos/", ".azlin/x/").is_empty() && above_both(".azlin/x/", "Photos/").is_empty());
    assert_eq!(place("team/"), "team/.azlin/sync/record.json");
}

/// It is written in the state of every computer, so it stays the same for ever.
#[test]
fn the_id_of_a_folder_without_a_name_in_the_record_comes_from_its_name() {
    let id = derived_folder_id("Photos");
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
    assert_eq!(id, blake3_hex(b"azcloud folder\nPhotos")[..32]);
    assert_ne!(id, derived_folder_id("photos"));
}
