//! A folder that one device leaves out (selective sync, the ignore file) and takes in again: nothing is
//! deleted, on the drive or on another device, and nothing is there twice.

use std::{fs, time::Duration};

use super::{
    fake_s3::S3Bucket,
    sync::{index_of, Device},
    sync_engine::Unreachable,
};
use crate::sync::{local::hash_bytes, sync_folder, LocalRoot, SyncReport};

/// `device` with `photos/` left out.
fn without_photos(device: &Device) -> LocalRoot {
    let mut root = device.root();
    root.rules.add("photos/", "left out on this device (selective sync)");
    root
}

fn pass(store: &S3Bucket, device: &Device, root: &LocalRoot) -> SyncReport {
    sync_folder(store, root, &device.index(), &device.opts()).unwrap()
}

/// Two devices with six photos and a text, both up to date.
fn two_devices() -> (S3Bucket, Device, Device) {
    let store = S3Bucket::new();
    let (a, b) = (Device::new("dev-a"), Device::new("dev-b"));
    for n in 0..6 {
        a.write(&format!("photos/{n}.jpg"), format!("photo {n}").as_bytes());
    }
    a.write("docs/top.txt", b"top");
    a.sync(&store);
    b.sync(&store);
    (store, a, b)
}

fn on_drive(store: &S3Bucket, prefix: &str) -> Vec<String> {
    let index = index_of(store);
    index.files.keys().filter(|key| key.starts_with(prefix)).cloned().collect()
}

/// A folder was left out on one device (selective sync, or the ignore file), its copy there removed to
/// save space, and later taken in again. The pass took the missing files for deleted by the user, and
/// deleted them on the drive, for every device.
#[test]
fn a_folder_left_out_and_removed_here_comes_back_when_it_is_taken_in_again() {
    for selective in [false, true] {
        let store = S3Bucket::new();
        let (a, b) = (Device::new("dev-a"), Device::new("dev-b"));
        for n in 0..6 {
            a.write(&format!("photos/{n}.jpg"), format!("photo {n}").as_bytes());
        }
        fs::create_dir_all(a.path().join("photos/2027")).unwrap();
        a.write("top.txt", b"top");
        a.sync(&store);
        b.sync(&store);
        assert!(b.path().join("photos/2027").is_dir());

        let mut without = b.root();
        if selective {
            without.rules.add("photos/", "left out on this device (selective sync)");
        } else {
            without.rules.add_ignore_file("photos/\n");
        }
        let pass = || sync_folder(&store, &without, &b.index(), &b.opts()).unwrap();
        pass();
        fs::remove_dir_all(b.path().join("photos")).unwrap();
        pass();

        let back = b.sync(&store);
        assert_eq!(back.files_down, 6, "selective {selective}: {}", back.summary());
        for n in 0..6 {
            let key = format!("photos/{n}.jpg");
            let bytes = format!("photo {n}").into_bytes();
            assert!(index_of(&store).files.contains_key(&key), "{key} stays on the drive");
            assert_eq!(b.read(&key), Some(bytes.clone()), "{key} is here again");
            a.sync(&store);
            assert_eq!(a.read(&key), Some(bytes), "{key} stays on the other device");
        }
        assert!(b.path().join("photos/2027").is_dir(), "the empty folder, too");
        assert!(a.path().join("photos/2027").is_dir());

        // Synced again: a delete by the user is one.
        fs::remove_file(b.path().join("photos/0.jpg")).unwrap();
        b.sync(&store);
        assert!(!index_of(&store).files.contains_key("photos/0.jpg"));
    }
}

/// What stayed here while it was left out keeps its history: an edit made meanwhile is sent as an edit,
/// without a conflict copy.
#[test]
fn an_edit_of_a_file_that_was_left_out_is_sent_when_it_is_taken_in_again() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("notes/a.txt", b"first");
    a.write("notes/b.txt", b"same");
    a.sync(&store);
    let mut without = a.root();
    without.rules.add_ignore_file("notes/\n");
    sync_folder(&store, &without, &a.index(), &a.opts()).unwrap();
    a.write("notes/a.txt", b"second, longer");
    sync_folder(&store, &without, &a.index(), &a.opts()).unwrap();
    let index = index_of(&store);
    assert_eq!(index.files["notes/a.txt"].hash, hash_bytes(b"first"), "left out: not sent");

    let back = a.sync(&store);
    let index = index_of(&store);
    assert_eq!(index.files["notes/a.txt"].hash, hash_bytes(b"second, longer"), "{}", back.summary());
    assert_eq!(index.files.len(), 2, "no conflict copy: {:?}", index.files.keys());
}

/// Locked by its program or still being written when it is taken in again: the pass cannot tell whether it
/// is here. Its entry was dropped, and the edit became a conflict copy.
#[test]
fn a_file_the_pass_cannot_read_yet_keeps_its_history() {
    let (store, _a, b) = two_devices();
    let without = without_photos(&b);
    pass(&store, &b, &without);
    b.write("photos/0.jpg", b"edited while it was left out");
    let mut opts = b.opts();
    opts.file_settle = Duration::from_secs(3600);
    sync_folder(&store, &b.root(), &b.index(), &opts).unwrap();
    b.sync(&store);
    let index = index_of(&store);
    assert_eq!(index.files["photos/0.jpg"].hash, hash_bytes(b"edited while it was left out"));
    assert_eq!(on_drive(&store, "photos/").len(), 6, "no conflict copy: {:?}", index.files.keys());
}

/// The left-out folder gets another name here and is taken in again before a pass ran: it is one folder
/// that was renamed, not a new one beside the old one.
#[test]
fn a_left_out_folder_renamed_here_is_renamed_and_not_doubled() {
    let (store, a, b) = two_devices();
    let without = without_photos(&b);
    pass(&store, &b, &without);
    b.rename_folder("photos", "pictures");
    b.sync(&store);
    b.sync(&store);
    a.sync(&store);
    assert_eq!(on_drive(&store, "photos/"), Vec::<String>::new());
    assert_eq!(on_drive(&store, "pictures/").len(), 6);
    for device in [&a, &b] {
        let photos = device.tree().keys().filter(|key| key.ends_with(".jpg")).count();
        assert_eq!(photos, 6, "{:?}", device.tree().keys());
    }
}

/// Another device renames the folder this one leaves out, to a name no rule here covers, and this device
/// renames a folder of its own: the old entries got the new name, and the files were deleted on the drive.
#[test]
fn a_left_out_folder_another_device_renamed_is_not_deleted() {
    let (store, a, b) = two_devices();
    let without = without_photos(&b);
    pass(&store, &b, &without);
    b.remove_folder("photos");
    a.rename_folder("photos", "pics");
    a.sync(&store);
    b.rename_folder("docs", "papers");
    pass(&store, &b, &without);
    pass(&store, &b, &without);
    assert_eq!(on_drive(&store, "pics/").len(), 6, "{:?}", index_of(&store).files.keys());
    a.sync(&store);
    for n in 0..6 {
        assert_eq!(a.read(&format!("pics/{n}.jpg")), Some(format!("photo {n}").into_bytes()));
    }
}

/// On a train: the folder is left out, removed and taken in again, and no pass gets through until the
/// connection is back.
#[test]
fn a_folder_left_out_while_offline_comes_back_too() {
    let (store, _a, b) = two_devices();
    let without = without_photos(&b);
    assert!(sync_folder(&Unreachable, &without, &b.index(), &b.opts()).is_err());
    b.remove_folder("photos");
    assert!(sync_folder(&Unreachable, &without, &b.index(), &b.opts()).is_err());
    let back = b.sync(&store);
    assert_eq!(on_drive(&store, "photos/").len(), 6, "{}", back.summary());
    assert_eq!(back.files_down, 6, "{}", back.summary());
}
