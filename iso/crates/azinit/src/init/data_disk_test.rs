use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

use super::*;

fn me() -> (u32, u32) {
    (
        rustix::process::getuid().as_raw(),
        rustix::process::getgid().as_raw(),
    )
}

#[test]
fn the_root_of_a_data_disk_gets_the_sticky_bit_once() {
    let disk = tempfile::tempdir().unwrap();
    assert_eq!(own_root(disk.path(), me()).unwrap(), Given::Now);
    let mode = std::fs::metadata(disk.path()).unwrap().mode();
    assert_eq!(mode & 0o7777, 0o1770);
    assert_eq!(own_root(disk.path(), me()).unwrap(), Given::Before);

    // the store of an earlier release had the root for itself
    std::fs::set_permissions(disk.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(own_root(disk.path(), me()).unwrap(), Given::Now);
    assert!(own_root(&disk.path().join("none"), me()).is_err());
}

/// Whoever was in the store before could have put something at the name of the ring. init shows the log
/// shipper only a folder of its own.
#[test]
fn only_a_folder_of_init_is_shown_as_the_ring() {
    let (uid, _) = me();
    let outside = tempfile::tempdir().unwrap();

    let new = tempfile::tempdir().unwrap();
    let ring = ring_folder(new.path(), uid).unwrap();
    assert_eq!(ring.path(), new.path().join(".azlin-log"));
    assert_eq!(
        std::fs::metadata(ring.path()).unwrap().mode() & 0o777,
        0o755
    );
    ring_folder(new.path(), uid).expect("it is there already");
    let Err(e) = ring_folder(new.path(), uid + 1) else {
        panic!("a folder of another user was taken");
    };
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);

    let linked = tempfile::tempdir().unwrap();
    symlink(outside.path(), linked.path().join(".azlin-log")).unwrap();
    assert!(ring_folder(linked.path(), uid).is_err());

    let file = tempfile::tempdir().unwrap();
    std::fs::write(file.path().join(".azlin-log"), b"x").unwrap();
    assert!(ring_folder(file.path(), uid).is_err());
}

#[test]
fn a_ring_is_shown_under_the_label_of_its_disk() {
    assert_eq!(
        ring_at("/data/azlin-data1").as_deref(),
        Some("/run/azlin/ring/azlin-data1")
    );
    assert_eq!(ring_at("/database/azlin-data1"), None);
    assert_eq!(ring_at("/mnt/x"), None);
}

#[test]
fn a_disk_holds_no_program_and_no_device() {
    for flag in [MountFlags::NOSUID, MountFlags::NODEV, MountFlags::NOEXEC] {
        assert!(FLAGS.contains(flag), "{flag:?}");
    }
}
