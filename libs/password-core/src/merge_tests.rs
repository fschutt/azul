//! The merge of two copies of one vault: every rule, and that both sides get the same answer.

use crate::db::{EntryVersion, Setting, VaultData};
use crate::merge::merge;
use crate::model::{Item, Kind, Vault};

fn item(id: &str, title: &str, modified: u64) -> Item {
    let mut i = Item::new(Kind::Login, title, 10);
    i.id = id.to_string();
    i.modified = modified;
    i
}

fn data(items: Vec<Item>) -> VaultData {
    VaultData {
        vault: Vault {
            id: "v".to_string(),
            name: "Personal".to_string(),
            items,
            created: 10,
            modified: 10,
        },
        ..VaultData::default()
    }
}

fn titles(d: &VaultData) -> Vec<String> {
    d.vault.items.iter().map(|i| format!("{}:{}", i.id, i.title)).collect()
}

#[test]
fn the_same_vault_merges_to_itself() {
    let a = data(vec![item("1", "a", 20), item("2", "b", 20)]);
    let (m, r) = merge(a.clone(), a.clone());
    assert_eq!(titles(&m), titles(&a));
    assert_eq!((r.added, r.updated, r.deleted, r.conflicts), (0, 0, 0, 0));
    assert!(!r.changed());
}

#[test]
fn an_item_only_the_other_side_has_is_added_and_one_only_this_side_has_is_kept() {
    let local = data(vec![item("1", "mine", 20)]);
    let remote = data(vec![item("2", "theirs", 20)]);
    let (m, r) = merge(local, remote);
    assert_eq!(titles(&m), vec!["1:mine", "2:theirs"]);
    assert_eq!((r.added, r.kept), (1, 1));
}

#[test]
fn the_newer_edit_wins_and_the_older_one_is_kept_as_a_version() {
    let local = data(vec![item("1", "old title", 20)]);
    let remote = data(vec![item("1", "new title", 30)]);
    let (m, r) = merge(local.clone(), remote.clone());
    assert_eq!(titles(&m), vec!["1:new title"]);
    assert_eq!((r.updated, r.conflicts), (1, 1));
    assert_eq!(m.versions.len(), 1);
    assert!(m.versions[0].body.contains("old title"));
    // From the other side the answer is the same item, and the older one a version again.
    let (m2, r2) = merge(remote, local);
    assert_eq!(titles(&m2), titles(&m));
    assert_eq!((r2.updated, r2.kept), (0, 1));
    assert!(m2.versions[0].body.contains("old title"));
}

#[test]
fn a_tie_is_decided_the_same_way_on_both_sides() {
    let a = data(vec![item("1", "from A", 50)]);
    let b = data(vec![item("1", "from B", 50)]);
    let (m1, _) = merge(a.clone(), b.clone());
    let (m2, _) = merge(b, a);
    assert_eq!(titles(&m1), titles(&m2));
    assert_eq!(m1.versions.len(), 1);
    assert_eq!(m2.versions.len(), 1);
}

#[test]
fn a_deletion_after_the_last_edit_removes_the_item_and_an_edit_after_it_keeps_it() {
    let mut remote = data(vec![]);
    remote.deleted.insert("1".to_string(), 40);
    // Edited at 20, deleted at 40: gone.
    let (m, r) = merge(data(vec![item("1", "x", 20)]), remote.clone());
    assert!(m.vault.items.is_empty());
    assert_eq!(r.deleted, 1);
    assert_eq!(m.deleted.get("1"), Some(&40));
    // Edited at 60, after the deletion at 40: kept, and the tombstone goes.
    let (m, r) = merge(data(vec![item("1", "x", 60)]), remote.clone());
    assert_eq!(titles(&m), vec!["1:x"]);
    assert_eq!(r.deleted, 0);
    assert!(m.deleted.is_empty());
    // Deleted at the same second: the deletion wins.
    let (m, _) = merge(data(vec![item("1", "x", 40)]), remote);
    assert!(m.vault.items.is_empty());
}

#[test]
fn a_deletion_on_this_side_keeps_an_item_the_other_side_has_out() {
    let mut local = data(vec![]);
    local.deleted.insert("1".to_string(), 40);
    let remote = data(vec![item("1", "x", 20), item("2", "y", 20)]);
    let (m, r) = merge(local, remote);
    assert_eq!(titles(&m), vec!["2:y"]);
    assert_eq!(r.added, 1);
}

#[test]
fn tombstones_are_joined_with_the_later_time_and_versions_without_repeats() {
    let mut a = data(vec![]);
    a.deleted.insert("x".to_string(), 10);
    a.versions.push(EntryVersion { entry_id: "x".into(), modified: 5, body: "{}".into() });
    let mut b = data(vec![]);
    b.deleted.insert("x".to_string(), 30);
    b.deleted.insert("y".to_string(), 3);
    b.versions.push(EntryVersion { entry_id: "x".into(), modified: 5, body: "{}".into() });
    let (m, _) = merge(a, b);
    assert_eq!(m.deleted.get("x"), Some(&30));
    assert_eq!(m.deleted.get("y"), Some(&3));
    assert_eq!(m.versions.len(), 1);
}

#[test]
fn settings_and_the_name_follow_the_later_change() {
    let mut a = data(vec![]);
    a.vault.name = "Old name".to_string();
    a.vault.modified = 10;
    a.settings.insert("k".to_string(), Setting { value: "a".into(), modified: 5 });
    a.settings.insert("only-a".to_string(), Setting { value: "1".into(), modified: 5 });
    let mut b = data(vec![]);
    b.vault.name = "New name".to_string();
    b.vault.modified = 20;
    b.settings.insert("k".to_string(), Setting { value: "b".into(), modified: 9 });
    let (m, _) = merge(a.clone(), b.clone());
    assert_eq!(m.vault.name, "New name");
    assert_eq!(m.settings["k"].value, "b");
    assert_eq!(m.settings["only-a"].value, "1");
    let (m2, _) = merge(b, a);
    assert_eq!(m2.vault.name, "New name");
    assert_eq!(m2.vault.modified, 20);
    assert_eq!(m2.vault.created, 10);
}

#[test]
fn the_merge_is_the_same_whichever_side_is_local() {
    let a = data(vec![item("1", "a1", 20), item("2", "a2", 40), item("3", "a3", 5)]);
    let mut b = data(vec![item("1", "b1", 30), item("2", "b2", 10), item("4", "b4", 7)]);
    b.deleted.insert("3".to_string(), 6);
    let (m1, _) = merge(a.clone(), b.clone());
    let (m2, _) = merge(b, a);
    assert_eq!(titles(&m1), titles(&m2));
    assert_eq!(m1.deleted, m2.deleted);
    assert_eq!(titles(&m1), vec!["1:b1", "2:a2", "4:b4"]);
}

#[test]
fn a_version_of_the_item_that_is_current_is_not_kept() {
    let mut a = data(vec![item("1", "x", 20)]);
    let theirs = item("1", "x", 20);
    a.versions.push(EntryVersion {
        entry_id: "1".into(),
        modified: 20,
        body: serde_json::to_string(&theirs).unwrap_or_default(),
    });
    let (m, _) = merge(a, data(vec![theirs]));
    assert!(m.versions.is_empty());
}
