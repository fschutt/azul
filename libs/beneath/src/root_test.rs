//! The parts of the walks that decide by a number or a table of the system, without a file.

use std::path::{Path, PathBuf};

use crate::root::{after_flagged, after_link, is_disk_in, mount_points, room_from_blocks, Fallback::{Fail, Next}};

/// AZ-W15 (Linux): btrfs gives every subvolume a device number of its own and mounts none of them, so
/// "another device" read as "another disk mounted here" and a synced folder with a subvolume in it
/// skipped it and listed it as a mount. The mount table says which: only a folder it lists is a disk.
#[test]
fn az_w15_a_folder_of_another_device_is_a_disk_only_when_the_mount_table_lists_it() {
    // A btrfs volume at /data with a subvolume /data/sub (no line of its own) and a disk mounted at
    // "/data/usb stick" (a space is written \040).
    let table = "\
36 29 0:30 / /data rw,relatime shared:1 - btrfs /dev/sda1 rw,subvolid=5
37 36 8:17 / /data/usb\\040stick rw,relatime shared:2 - vfat /dev/sdb1 rw
38 29 0:31 / /proc rw - proc proc rw
";
    assert_eq!(
        mount_points(table).collect::<Vec<_>>(),
        [
            PathBuf::from("/data"),
            PathBuf::from("/data/usb stick"),
            PathBuf::from("/proc")
        ]
    );
    let is_disk = |path: &str| is_disk_in(Some(table), Some(Path::new(path)));
    assert!(is_disk("/data/usb stick"), "a disk mounted here");
    assert!(!is_disk("/data/sub"), "a subvolume of the same file system");
    assert!(
        !is_disk("/data/usb"),
        "the beginning of a mount point is not one"
    );
    assert!(!is_disk("/data/usb stick/inner"));
    // A table that could not be read, or a folder that could not be resolved, says nothing: the
    // device number stands and the folder is kept out.
    assert!(is_disk_in(None, Some(Path::new("/data/sub"))));
    assert!(is_disk_in(Some(table), None));
}

/// X-DELTA-AZDRIVE-FILES-33: a file system that answers no blocks at all (a FUSE share) read as
/// "no room" - every download was refused. It says nothing: the probe cannot tell.
#[test]
fn x_delta_azdrive_files_33_a_file_system_with_no_blocks_cannot_tell_its_room() {
    assert!(room_from_blocks(0, 0, 4096).is_err());
    assert!(room_from_blocks(0, 100, 4096).is_err());
    assert_eq!(room_from_blocks(10, 5, 4096).unwrap(), 20_480);
    // A full disk is a disk that answers: it has room for nothing.
    assert_eq!(room_from_blocks(10, 0, 4096).unwrap(), 0);
}

/// X-DELTA-SYNC6-7: what the no-replace rename may fall back on, pinned. A volume that does not know the
/// rename flag falls to a hard link; one that makes no links falls to a look and a plain rename (the
/// step that is NOT atomic: a file put at the name between the look and the rename is replaced); every
/// other error - a taken name, a missing folder, a refused permission, a disk that is full - is the
/// answer and degrades nothing. A new errno in either list moves what the sync's "never over a file that
/// is there" can promise, and is a decision, not a side effect.
#[test]
fn x_delta_sync6_7_which_errors_let_the_no_replace_rename_fall_to_a_weaker_step_is_a_pinned_table() {
    let os = |code: i32| std::io::Error::from_raw_os_error(code);
    // The flagged rename: only "this file system does not know the flag" goes on.
    for (code, want) in [
        (libc::ENOSYS, Next),
        (libc::EINVAL, Next),
        (libc::ENOTSUP, Next),
        (libc::EOPNOTSUPP, Next),
        (libc::EEXIST, Fail),
        (libc::ENOENT, Fail),
        (libc::EACCES, Fail),
        (libc::ENOSPC, Fail),
        (libc::EXDEV, Fail),
        (libc::EPERM, Fail),
    ] {
        assert_eq!(after_flagged(&os(code)), want, "flagged rename, errno {code}");
    }
    // The hard link: a taken name stops it; "no links here" (and "no flag", on a platform with no
    // flagged step) goes on to the look; every other error is the answer.
    for (code, want) in [
        (libc::EEXIST, Fail),
        (libc::ENOENT, Fail),
        (libc::EACCES, Fail),
        (libc::ENOSPC, Fail),
        (libc::EXDEV, Fail),
        (libc::EPERM, Next),
        (libc::ENOTSUP, Next),
        (libc::EOPNOTSUPP, Next),
        (libc::EMLINK, Next),
        (libc::ENOSYS, Next),
        (libc::EINVAL, Next),
    ] {
        assert_eq!(after_link(&os(code)), want, "hard link, errno {code}");
    }
}
