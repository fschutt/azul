//! The vault in its database: the schema, what is read back, what a write changes, tombstones,
//! versions, settings, attachments, and the image going in and out as bytes.

use crate::crypto::VaultError;
use crate::db::{
    self, attachment_delete, attachment_get, attachment_list, attachment_put, folder_id,
    item_digest, EntryVersion, Setting, VaultData, ATTACHMENT_MAX, VERSIONS_KEPT,
};
use crate::engine::{MemDb, SqlEngine};
use crate::model::{Item, Kind};
use crate::schema;
use crate::testkit::{sample_vault, NOW};

fn made() -> (MemDb, VaultData) {
    let database = MemDb::empty().expect("a database");
    let data = VaultData {
        vault: sample_vault(),
        ..VaultData::default()
    };
    db::create(&database, &data, NOW).expect("created");
    (database, data)
}

fn sorted(mut v: crate::model::Vault) -> crate::model::Vault {
    v.items.sort_by(|a, b| a.id.cmp(&b.id));
    v
}

#[test]
fn a_vault_is_read_back_as_it_was_written() {
    let (database, data) = made();
    let read = db::read(&database).expect("read");
    assert_eq!(sorted(read.vault), sorted(data.vault));
    assert!(read.deleted.is_empty() && read.versions.is_empty());
    assert_eq!(schema::version(&database), Ok(schema::SCHEMA_VERSION));
}

#[test]
fn the_database_goes_out_as_bytes_and_comes_back_the_same() {
    let (database, data) = made();
    let image = database.image().expect("an image");
    assert!(image.len() >= 4096 && image.len() & 4095 == 0, "{}", image.len());
    assert!(image.starts_with(b"SQLite format 3\0"), "a SQLite file");
    let again = MemDb::from_image(&image).expect("opens");
    let read = db::read(&again).expect("read");
    assert_eq!(sorted(read.vault), sorted(data.vault));
    // A second round trip is stable.
    let second = again.image().expect("an image");
    let third = MemDb::from_image(&second).expect("opens");
    assert_eq!(
        sorted(db::read(&third).expect("read").vault).items.len(),
        3
    );
}

#[test]
fn only_the_items_whose_digest_changed_are_written() {
    let (database, mut data) = made();
    let same = db::write(&database, &data, NOW + 1).expect("written");
    assert_eq!((same.added, same.changed, same.deleted, same.unchanged), (0, 0, 0, 3));
    data.vault.items[0].title = "CodeHost (renamed)".to_string();
    data.vault.items[0].modified = NOW + 2;
    let one = db::write(&database, &data, NOW + 2).expect("written");
    assert_eq!((one.added, one.changed, one.deleted, one.unchanged), (0, 1, 0, 2));
    let mut fresh = Item::new(Kind::Login, "New", NOW + 3);
    fresh.folder = "Work/Servers".to_string();
    data.vault.items.push(fresh);
    let added = db::write(&database, &data, NOW + 3).expect("written");
    assert_eq!((added.added, added.changed), (1, 0));
    let read = db::read(&database).expect("read");
    assert_eq!(read.vault.items.len(), 4);
    assert!(read.vault.items.iter().any(|i| i.title == "CodeHost (renamed)"));
}

#[test]
fn a_deleted_item_leaves_a_tombstone_and_a_returning_item_removes_it() {
    let (database, mut data) = made();
    let gone = data.vault.items.remove(1);
    let stats = db::write(&database, &data, NOW + 5).expect("written");
    assert_eq!(stats.deleted, 1);
    let read = db::read(&database).expect("read");
    assert_eq!(read.deleted.get(&gone.id), Some(&(NOW + 5)));
    assert!(read.vault.get(&gone.id).is_none());
    // It comes back (a merge kept it): the tombstone goes.
    let mut back = read;
    back.vault.items.push(gone.clone());
    db::write(&database, &back, NOW + 6).expect("written");
    let again = db::read(&database).expect("read");
    assert!(again.deleted.is_empty());
    assert!(again.vault.get(&gone.id).is_some());
}

#[test]
fn folders_are_groups_with_ids_that_follow_the_path() {
    let (database, data) = made();
    let rows = database
        .rows("SELECT id, parent_id, name FROM folders ORDER BY name", &[])
        .expect("rows");
    let names: Vec<String> = rows.iter().map(|r| r[2].text()).collect();
    assert_eq!(names, vec!["Servers", "Work"]);
    let work = folder_id(&data.vault.id, "Work");
    let servers = folder_id(&data.vault.id, "Work/Servers");
    assert_ne!(work, servers);
    assert_eq!(rows[0][0].text(), servers);
    assert_eq!(rows[0][1].text(), work, "Servers sits under Work");
    assert_eq!(work, folder_id(&data.vault.id, "Work"), "stable");
    assert_ne!(work, folder_id("another vault", "Work"));
}

#[test]
fn a_folder_nobody_uses_is_dropped_and_the_path_is_tidied() {
    let (database, mut data) = made();
    data.vault.items[0].folder = " A / B//C ".to_string();
    db::normalize(&mut data.vault);
    assert_eq!(data.vault.items[0].folder, "A/B/C");
    db::write(&database, &data, NOW + 1).expect("written");
    let rows = database.rows("SELECT name FROM folders", &[]).expect("rows");
    let mut names: Vec<String> = rows.iter().map(|r| r[0].text()).collect();
    names.sort();
    assert_eq!(names, vec!["A", "B", "C"], "Work and Servers are gone");
    assert_eq!(db::read(&database).expect("read").vault.items[0].folder, "A/B/C");
}

#[test]
fn versions_settings_and_tombstones_are_kept_with_their_limits() {
    let (database, mut data) = made();
    let id = data.vault.items[0].id.clone();
    for n in 0..(VERSIONS_KEPT as u64 + 5) {
        data.versions.push(EntryVersion {
            entry_id: id.clone(),
            modified: 1000 + n,
            body: format!("{{\"n\":{n}}}"),
        });
    }
    data.settings.insert(
        "generator.length".to_string(),
        Setting {
            value: "24".to_string(),
            modified: NOW,
        },
    );
    data.deleted.insert("some-old-item".to_string(), 77);
    db::write(&database, &data, NOW + 1).expect("written");
    let read = db::read(&database).expect("read");
    assert_eq!(read.versions.len(), VERSIONS_KEPT);
    assert_eq!(
        read.versions.iter().map(|v| v.modified).min(),
        Some(1005),
        "the newest are kept"
    );
    assert_eq!(read.settings, data.settings);
    assert_eq!(read.deleted.get("some-old-item"), Some(&77));
}

#[test]
fn the_digest_follows_the_content() {
    let (_, data) = made();
    let a = &data.vault.items[0];
    let mut b = a.clone();
    assert_eq!(item_digest(a), item_digest(&b));
    b.password.push('x');
    assert_ne!(item_digest(a), item_digest(&b));
    assert_eq!(item_digest(a).len(), 64);
}

#[test]
fn attachments_are_kept_with_their_item_and_go_with_it() {
    let (database, mut data) = made();
    let id = data.vault.items[0].id.clone();
    let bytes = vec![7u8; 5000];
    let a = attachment_put(&database, &id, "scan.pdf", "application/pdf", &bytes, NOW).expect("put");
    assert_eq!(attachment_get(&database, &a).expect("get"), Some(bytes.clone()));
    let list = attachment_list(&database, Some(&id)).expect("list");
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].name.as_str(), list[0].size), ("scan.pdf", 5000));
    assert_eq!(list[0].sha256.len(), 64);
    // A rewrite of the item keeps its attachment.
    data.vault.items[0].notes = "changed".to_string();
    db::write(&database, &data, NOW + 1).expect("written");
    assert_eq!(attachment_list(&database, None).expect("list").len(), 1);
    // An item that is not there takes none.
    assert!(attachment_put(&database, "nobody", "x", "x/y", b"x", NOW).is_err());
    // Deleting the item deletes its attachment.
    data.vault.items.remove(0);
    db::write(&database, &data, NOW + 2).expect("written");
    assert!(attachment_list(&database, None).expect("list").is_empty());
    assert_eq!(attachment_get(&database, &a).expect("get"), None);
}

#[test]
fn an_attachment_past_the_limit_is_refused_and_one_can_be_deleted() {
    let (database, data) = made();
    let id = data.vault.items[0].id.clone();
    let big = vec![0u8; ATTACHMENT_MAX + 1];
    let e = attachment_put(&database, &id, "big", "x/y", &big, NOW).expect_err("too big");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("limit")), "{e}");
    let a = attachment_put(&database, &id, "n", "x/y", b"abc", NOW).expect("put");
    attachment_delete(&database, &a).expect("deleted");
    assert!(attachment_list(&database, None).expect("list").is_empty());
}

#[test]
fn a_database_that_is_no_vault_or_needs_a_newer_build_is_refused() {
    let empty = MemDb::empty().expect("a database");
    assert!(matches!(schema::version(&empty), Err(VaultError::Corrupt(_))));
    let (database, _) = made();
    schema::set_meta(&database, "min_reader_schema", "99").expect("set");
    let e = schema::version(&database).expect_err("newer");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("newer")), "{e}");
    assert!(schema::upgrade(&database, 99).is_err());
    assert!(schema::upgrade(&database, 0).is_err());
    assert!(schema::upgrade(&database, 1).is_ok());
}

#[test]
fn values_with_odd_characters_survive_the_database() {
    let (database, mut data) = made();
    let mut odd = Item::new(Kind::Note, "Quotes \" ' ; -- % _ \\ \u{1F512} ünï", NOW);
    odd.notes = "line one\r\nline two\ttabbed\n\n".to_string();
    odd.password = "p'a\"s;s--w%o_rd".to_string();
    data.vault.items.push(odd.clone());
    db::write(&database, &data, NOW + 1).expect("written");
    let read = db::read(&database).expect("read");
    assert_eq!(read.vault.get(&odd.id), Some(&odd));
}
