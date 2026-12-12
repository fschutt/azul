//! The calls the app makes on a vault file: create, unlock, save, change the master password,
//! devices, a file that changed on disk, a file that is gone, attachments.

use crate::container::{fingerprint, Container};
use crate::crypto::{SecretKey, VaultError};
use crate::db;
use crate::file::{self, Unlock};
use crate::model::{Item, Kind};
use crate::testkit::{cheap, create_file, limits, sample_vault, unlock_password, ID, NOW};

#[test]
fn a_new_vault_file_unlocks_with_its_password_and_holds_the_items() {
    let (bytes, state) = create_file("master", &sample_vault());
    assert_eq!(state.id, ID);
    assert_eq!(state.baseline.len(), 3);
    let (opened, vault) = unlock_password(&bytes, "master");
    assert_eq!(vault.items.len(), 3);
    assert_eq!(vault.name, "Personal");
    assert_eq!(vault.id, ID);
    assert_eq!(opened.data_key, state.data_key);
    assert_eq!(opened.fingerprint, fingerprint(&bytes));
    let Err(e) = file::unlock(&bytes, Unlock::Password("Master"), &limits()) else {
        panic!("expected an error: wrong");
    };
    assert_eq!(e, VaultError::WrongPassword);
}

#[test]
fn the_plain_content_is_nowhere_in_the_file() {
    let (bytes, _) = create_file("master-pw-9", &sample_vault());
    let text = String::from_utf8_lossy(&bytes).to_string();
    for secret in ["q7#Rt!vW2m", "dev@example.org", "4242 4242", "CodeHost", "Recovery codes", "SQLite format"] {
        assert!(!text.contains(secret), "{secret} is in the file");
    }
    assert!(!bytes.windows(10).any(|w| w == b"master-pw-"));
}

#[test]
fn a_save_writes_the_change_and_the_next_unlock_reads_it() {
    let (bytes, state) = create_file("master", &sample_vault());
    let (state, mut vault) = {
        let (s, v) = unlock_password(&bytes, "master");
        assert_eq!(s.fingerprint, state.fingerprint);
        (s, v)
    };
    vault.items[0].title = "CodeHost (changed)".to_string();
    vault.items[0].modified = NOW + 10;
    vault.items.push(Item::new(Kind::Login, "Added", NOW + 10));
    let saved = file::save(Some(&bytes), &state, &vault, NOW + 10, &limits()).expect("saved");
    assert!(saved.merged.is_none(), "nothing changed on disk");
    assert_eq!((saved.stats.added, saved.stats.changed, saved.stats.unchanged), (1, 1, 2));
    assert_ne!(saved.bytes, bytes);
    let header = Container::peek(&saved.bytes, &limits()).expect("header");
    assert_eq!(header.revision.n, 1);
    let (_, again) = unlock_password(&saved.bytes, "master");
    assert_eq!(again.items.len(), 4);
    assert!(again.items.iter().any(|i| i.title == "CodeHost (changed)"));
    // A second save from the new state works the same way.
    let mut vault2 = again.clone();
    vault2.items.retain(|i| i.title != "Added");
    let saved2 = file::save(Some(&saved.bytes), &saved.state, &vault2, NOW + 20, &limits()).expect("saved");
    assert_eq!(saved2.stats.deleted, 1);
    let (_, last) = unlock_password(&saved2.bytes, "master");
    assert_eq!(last.items.len(), 3);
}

#[test]
fn a_save_needs_no_password_and_leaves_the_slots_alone() {
    let (bytes, state) = create_file("master", &sample_vault());
    let before = Container::peek(&bytes, &limits()).expect("header");
    let saved = file::save(Some(&bytes), &state, &sample_vault(), NOW + 1, &limits()).expect("saved");
    let after = Container::peek(&saved.bytes, &limits()).expect("header");
    assert_eq!(after.slots, before.slots);
}

#[test]
fn a_new_master_password_copies_the_body_and_the_old_one_stops_working() {
    let (bytes, state) = create_file("old master", &sample_vault());
    let (changed, next) =
        file::change_password(&bytes, &state, "new master", cheap(), NOW + 1, &limits())
            .expect("changed");
    let before = Container::parse(&bytes, &limits()).expect("parses");
    let after = Container::parse(&changed, &limits()).expect("parses");
    assert_eq!(after.body, before.body, "nothing is re-encrypted");
    assert!(file::unlock(&changed, Unlock::Password("old master"), &limits()).is_err());
    let (_, vault) = unlock_password(&changed, "new master");
    assert_eq!(vault.items.len(), 3);
    assert_eq!(next.fingerprint, fingerprint(&changed), "the file was the one this device knew");
    // A wrong data key is refused before a slot is sealed that opens nothing.
    let mut wrong = state.clone();
    wrong.data_key = SecretKey::random().expect("random");
    assert!(file::change_password(&bytes, &wrong, "x", cheap(), NOW, &limits()).is_err());
}

#[test]
fn a_save_after_a_password_change_on_another_device_keeps_that_change() {
    let (bytes, a) = create_file("old", &sample_vault());
    // Device B changes the master password and writes the file.
    let (b_bytes, _) =
        file::change_password(&bytes, &a, "new", cheap(), NOW + 5, &limits()).expect("changed");
    // Device A saves an edit from its own state (it never saw B's change).
    let mut vault = sample_vault();
    vault.items[1].notes = "edited on A".to_string();
    vault.items[1].modified = NOW + 6;
    let saved = file::save(Some(&b_bytes), &a, &vault, NOW + 6, &limits()).expect("saved");
    assert!(file::unlock(&saved.bytes, Unlock::Password("old"), &limits()).is_err(), "B's change stands");
    let (_, read) = unlock_password(&saved.bytes, "new");
    assert!(read.items.iter().any(|i| i.notes == "edited on A"));
}

#[test]
fn two_devices_that_saved_from_one_file_end_with_both_changes() {
    let (bytes, a) = create_file("master", &sample_vault());
    let (_, mut va) = unlock_password(&bytes, "master");
    let (b, mut vb) = unlock_password(&bytes, "master");
    // A edits an item, B adds one and deletes another; A saves first.
    va.items[0].notes = "A was here".to_string();
    va.items[0].modified = NOW + 10;
    let saved_a = file::save(Some(&bytes), &a, &va, NOW + 10, &limits()).expect("A saved");
    vb.items.push(Item::new(Kind::Login, "From B", NOW + 11));
    let deleted_id = vb.items.remove(2).id;
    // B saves onto the file A wrote: it merges.
    let saved_b = file::save(Some(&saved_a.bytes), &b, &vb, NOW + 12, &limits()).expect("B saved");
    let merged = saved_b.merged.clone().expect("the merge changed B's vault");
    assert!(merged.items.iter().any(|i| i.notes == "A was here"));
    assert!(merged.items.iter().any(|i| i.title == "From B"));
    assert!(merged.get(&deleted_id).is_none());
    assert_eq!(saved_b.report.updated, 1);
    let (_, final_vault) = unlock_password(&saved_b.bytes, "master");
    assert_eq!(final_vault.items.len(), 3);
    // A looks again: its next save merges B's work.
    let saved_a2 = file::save(Some(&saved_b.bytes), &saved_a.state, &merged, NOW + 13, &limits()).expect("A again");
    assert!(saved_a2.merged.is_none(), "A already has everything");
    let (_, again) = unlock_password(&saved_a2.bytes, "master");
    assert_eq!(again.items.len(), 3);
}

#[test]
fn the_same_item_edited_on_two_devices_keeps_the_newer_and_the_older_as_a_version() {
    let (bytes, a) = create_file("master", &sample_vault());
    let (b, mut vb) = unlock_password(&bytes, "master");
    let mut va = sample_vault();
    va.items[0].notes = "from A".to_string();
    va.items[0].modified = NOW + 10;
    let saved_a = file::save(Some(&bytes), &a, &va, NOW + 10, &limits()).expect("A saved");
    vb.items[0].notes = "from B".to_string();
    vb.items[0].modified = NOW + 20;
    let saved_b = file::save(Some(&saved_a.bytes), &b, &vb, NOW + 20, &limits()).expect("B saved");
    assert_eq!(saved_b.report.conflicts, 1);
    let (state, vault) = unlock_password(&saved_b.bytes, "master");
    assert_eq!(vault.items[0].notes, "from B");
    let (_, _, versions) = file::edit_database(&saved_b.bytes, &state, NOW + 30, &limits(), |database| {
        db::read(database).map(|d| d.versions)
    })
    .expect("read");
    assert_eq!(versions.len(), 1);
    assert!(versions[0].body.contains("from A"), "no edit is lost");
}

#[test]
fn a_file_that_is_gone_is_made_again_from_what_the_device_knows() {
    let (bytes, _) = create_file("master", &sample_vault());
    let (state, vault) = {
        let (s, v) = unlock_password(&bytes, "master");
        (s, v)
    };
    let saved = file::save(None, &state, &vault, NOW + 1, &limits()).expect("saved");
    let (_, again) = unlock_password(&saved.bytes, "master");
    assert_eq!(again.items.len(), 3);
}

#[test]
fn a_file_that_is_another_vault_is_not_overwritten() {
    let (bytes, state) = create_file("master", &sample_vault());
    let mut other = sample_vault();
    other.id = "another".to_string();
    let (other_bytes, _) = crate::file::create(
        file::CreateSpec {
            id: "another",
            name: "Other",
            password: "pw",
            kdf: cheap(),
            now: NOW,
        },
        &other,
        &limits(),
    )
    .expect("created");
    let Err(e) = file::save(Some(&other_bytes), &state, &sample_vault(), NOW, &limits()) else {
        panic!("expected an error: refused");
    };
    assert!(matches!(e, VaultError::Unsupported(_)), "{e}");
    let _ = bytes;
}

#[test]
fn a_device_key_opens_the_vault_and_survives_a_password_change() {
    let (bytes, state) = create_file("master", &sample_vault());
    let (with_device, state, device) =
        file::add_device(&bytes, &state, "Pixel 8", NOW + 1, &limits()).expect("device");
    let (_, vault) = file::unlock(&with_device, Unlock::Device(&device.key), &limits()).expect("device key");
    assert_eq!(vault.items.len(), 3);
    let (changed, _) =
        file::change_password(&with_device, &state, "other master", cheap(), NOW + 2, &limits())
            .expect("changed");
    assert!(file::unlock(&changed, Unlock::Device(&device.key), &limits()).is_ok(), "the device unlock survives");
    let (removed, _) =
        file::remove_device(&changed, &state, &device.slot_id, &limits()).expect("removed");
    let Err(e) = file::unlock(&removed, Unlock::Device(&device.key), &limits()) else {
        panic!("expected an error: closed");
    };
    assert_eq!(e, VaultError::WrongKey);
    assert!(file::unlock(&removed, Unlock::Password("other master"), &limits()).is_ok());
}

#[test]
fn the_data_key_alone_opens_the_vault_and_a_wrong_one_is_a_wrong_key() {
    let (bytes, state) = create_file("master", &sample_vault());
    assert!(file::unlock(&bytes, Unlock::DataKey(&state.data_key), &limits()).is_ok());
    let other = SecretKey::random().expect("random");
    let Err(e) = file::unlock(&bytes, Unlock::DataKey(&other), &limits()) else {
        panic!("expected an error: wrong");
    };
    assert_eq!(e, VaultError::WrongKey);
}

#[test]
fn a_new_data_key_closes_the_old_one_and_every_device() {
    let (bytes, state) = create_file("master", &sample_vault());
    let (bytes, state, device) = file::add_device(&bytes, &state, "lost", NOW, &limits()).expect("device");
    let (renewed, new_state) =
        file::rekey(&bytes, &state, "master 2", cheap(), NOW + 1, &limits()).expect("rekeyed");
    assert_ne!(new_state.data_key, state.data_key);
    assert!(file::unlock(&renewed, Unlock::DataKey(&state.data_key), &limits()).is_err());
    assert!(file::unlock(&renewed, Unlock::Device(&device.key), &limits()).is_err());
    let (_, vault) = unlock_password(&renewed, "master 2");
    assert_eq!(vault.items.len(), 3);
}

#[test]
fn a_copy_a_sync_left_next_to_the_file_is_merged_into_it() {
    let (bytes, a) = create_file("master", &sample_vault());
    // Device B's file (same vault, same data key) with one more item; device A's file with an edit.
    let (b, mut vb) = unlock_password(&bytes, "master");
    vb.items.push(Item::new(Kind::Login, "Only on B", NOW + 5));
    let copy = file::save(Some(&bytes), &b, &vb, NOW + 5, &limits()).expect("B").bytes;
    let mut va = sample_vault();
    va.items[2].notes = "Only on A".to_string();
    va.items[2].modified = NOW + 6;
    let main = file::save(Some(&bytes), &a, &va, NOW + 6, &limits()).expect("A").bytes;
    let (_, state_main) = {
        let (s, v) = unlock_password(&main, "master");
        (v, s)
    };
    let (merged_bytes, _, report, vault) =
        file::merge_copy(&main, &copy, &state_main, NOW + 7, &limits()).expect("merged");
    assert_eq!(report.added, 1);
    assert_eq!(vault.items.len(), 4);
    let (_, read) = unlock_password(&merged_bytes, "master");
    assert!(read.items.iter().any(|i| i.title == "Only on B"));
    assert!(read.items.iter().any(|i| i.notes == "Only on A"));
    // Another vault's file is no copy.
    let (other, _) = file::create(
        file::CreateSpec { id: "other", name: "O", password: "x", kdf: cheap(), now: NOW },
        &sample_vault(),
        &limits(),
    )
    .expect("created");
    assert!(matches!(
        file::merge_copy(&main, &other, &state_main, NOW, &limits()),
        Err(VaultError::Unsupported(_))
    ));
}

#[test]
fn attachments_go_into_the_database_and_come_back_after_a_save() {
    let (bytes, state) = create_file("master", &sample_vault());
    let id = sample_vault().items[0].id.clone();
    let _ = id;
    let (state_vault, vault) = unlock_password(&bytes, "master");
    let item_id = vault.items[0].id.clone();
    let (with_file, state2, attachment) =
        file::edit_database(&bytes, &state_vault, NOW + 1, &limits(), |database| {
            db::attachment_put(database, &item_id, "id.png", "image/png", &[1, 2, 3, 4], NOW + 1)
        })
        .expect("attached");
    // A save of the same vault keeps the attachment.
    let saved = file::save(Some(&with_file), &state2, &vault, NOW + 2, &limits()).expect("saved");
    let (_, _, bytes_back) = file::edit_database(&saved.bytes, &saved.state, NOW + 3, &limits(), |database| {
        db::attachment_get(database, &attachment)
    })
    .expect("read");
    assert_eq!(bytes_back, Some(vec![1, 2, 3, 4]));
    let _ = state;
}

#[test]
fn a_save_refuses_a_file_it_cannot_open_with_a_sentence() {
    let (bytes, state) = create_file("master", &sample_vault());
    let mut damaged = bytes.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 0xff;
    let Err(e) = file::save(Some(&damaged), &state, &sample_vault(), NOW, &limits()) else {
        panic!("expected an error: refused");
    };
    assert!(matches!(&e, VaultError::Corrupt(m) if m.contains("not saved")), "{e}");
}
