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
    assert_eq!(
        own_folder(disk.path(), me(), ROOT_MODE).unwrap(),
        Given::Now
    );
    let mode = std::fs::metadata(disk.path()).unwrap().mode();
    assert_eq!(mode & 0o7777, 0o1771);
    assert_eq!(
        own_folder(disk.path(), me(), ROOT_MODE).unwrap(),
        Given::Before
    );

    // the store of an earlier release had the root for itself
    std::fs::set_permissions(disk.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        own_folder(disk.path(), me(), ROOT_MODE).unwrap(),
        Given::Now
    );
    assert!(own_folder(&disk.path().join("none"), me(), ROOT_MODE).is_err());
}

/// Whoever was in the store before could have put something at the name of the ring. init shows the log
/// shipper only a folder of its own.
#[test]
fn only_a_folder_of_init_is_shown_as_the_ring() {
    let (uid, gid) = me();
    let outside = tempfile::tempdir().unwrap();

    let new = tempfile::tempdir().unwrap();
    let ring = ring_folder(new.path(), me()).unwrap();
    assert_eq!(ring.path(), new.path().join(".azlin-log"));
    assert_eq!(
        std::fs::metadata(ring.path()).unwrap().mode() & 0o777,
        0o750
    );
    // an earlier release let everybody read the log
    std::fs::set_permissions(ring.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let again = ring_folder(new.path(), me()).expect("it is there already");
    let mode = std::fs::metadata(again.path()).unwrap().mode();
    assert_eq!(mode & 0o777, 0o750);
    let Err(e) = ring_folder(new.path(), (uid + 1, gid)) else {
        panic!("a folder of another user was taken");
    };
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);

    let linked = tempfile::tempdir().unwrap();
    symlink(outside.path(), linked.path().join(".azlin-log")).unwrap();
    assert!(ring_folder(linked.path(), me()).is_err());

    let file = tempfile::tempdir().unwrap();
    std::fs::write(file.path().join(".azlin-log"), b"x").unwrap();
    assert!(ring_folder(file.path(), me()).is_err());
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

/// RED when the store can enter the folder in which the program with the keys writes which of them were revoked, or can put another one in
/// its place.
#[test]
fn the_program_with_the_keys_gets_a_folder_that_nobody_else_enters() {
    let (uid, gid) = me();
    let disk = tempfile::tempdir().unwrap();
    let mine = Users {
        top: me(),
        store: uid,
        keys: me(),
    };
    let folder = keys_folder(disk.path(), mine, 5).unwrap();
    assert_eq!(folder, disk.path().join(".azlin-keys-5"));
    let mode = |path: &Path| std::fs::metadata(path).unwrap().mode() & 0o7777;
    assert_eq!((mode(disk.path()), mode(&folder)), (0o1771, 0o700));
    // what lies in it stays, and rights that somebody changed come back
    std::fs::write(folder.join("group-keys.pins"), b"numbers").unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(keys_folder(disk.path(), mine, 5).unwrap(), folder);
    assert_eq!(mode(&folder), 0o700);
    assert!(folder.join("group-keys.pins").exists());

    if uid != 0 {
        let others = Users {
            store: uid + 2,
            keys: (uid + 1, gid),
            ..mine
        };
        let of_another = keys_folder(disk.path(), others, 5).unwrap_err();
        assert_eq!(of_another.kind(), io::ErrorKind::PermissionDenied);
        assert!(folder.join("group-keys.pins").exists());
    }
}

/// The operator puts a disk of server 3 into server 5. RED when server 5 goes by the files of server 3, which count for nobody else, and then opens
/// no key any more.
#[test]
fn a_disk_of_another_server_gets_a_second_folder() {
    let disk = tempfile::tempdir().unwrap();
    let names = [disk.path().display().to_string()];
    let of = |server| keys_folders(&names, RunAs::WhoStartsIt, server).remove(0);
    let theirs = of(3);
    std::fs::write(theirs.join("group-keys.pins"), b"numbers of server 3").unwrap();
    let ours = of(5);
    assert_ne!(ours, theirs);
    assert_eq!(std::fs::read_dir(&ours).unwrap().count(), 0);
    // the disk goes back
    assert!(of(3).join("group-keys.pins").exists());
}

/// The store has a new disk first. RED when a link or a file that it makes there keeps the program with the keys from this disk, or when init
/// touches what the link leads to.
#[test]
fn what_the_store_puts_in_the_place_of_the_folder_is_removed() {
    let (uid, gid) = me();
    let mine = Users {
        top: me(),
        store: uid,
        keys: me(),
    };
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("kept"), b"1").unwrap();
    let linked = tempfile::tempdir().unwrap();
    symlink(outside.path(), linked.path().join(".azlin-keys-5")).unwrap();
    let file = tempfile::tempdir().unwrap();
    std::fs::write(file.path().join(".azlin-keys-5"), b"a file").unwrap();
    for disk in [&linked, &file] {
        let folder = keys_folder(disk.path(), mine, 5).unwrap();
        assert!(std::fs::symlink_metadata(folder).unwrap().is_dir());
    }
    assert!(outside.path().join("kept").exists());

    // a folder of the store, with a file that it wants to be read as the numbers. Only root can then give the new one to its user
    let planted = tempfile::tempdir().unwrap();
    let folder = planted.path().join(".azlin-keys-5");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("group-keys.pins"), b"of last week").unwrap();
    let apart = Users {
        keys: (uid + 1, gid),
        ..mine
    };
    if uid != 0 {
        keys_folder(planted.path(), apart, 5).unwrap_err();
        assert!(!folder.join("group-keys.pins").exists());
    }
}

/// RED when a disk without room for the folder leaves the program with none, although other disks have some.
#[test]
fn the_folders_lie_on_the_first_disks_that_take_one() {
    let disks: Vec<tempfile::TempDir> = (0..6).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut names: Vec<String> = disks
        .iter()
        .map(|disk| disk.path().display().to_string())
        .collect();
    names[1] = "/nonexistent/disk".into();
    let folders = keys_folders(&names, RunAs::WhoStartsIt, 5);
    let on = |number: usize| disks[number].path().join(".azlin-keys-5");
    assert_eq!(folders, [on(0), on(2), on(3), on(4)]);
    assert!(!on(5).exists());
    assert!(keys_folders(&["/nonexistent/disk".into()], RunAs::WhoStartsIt, 5).is_empty());
}

/// S0674: init moves the clock by more than two days only on a server that never joined. RED when a disk of a server that did says "not yet", in whatever state
/// its files are.
#[test]
fn a_disk_says_whether_its_server_has_joined_before() {
    use azlin_proto::keys::Seed;

    use crate::s3d::keyholder::{Before, Pins};
    let disk = tempfile::tempdir().unwrap();
    let says = |server| named_on(disk.path(), server).unwrap();
    assert_eq!(says(5), Named::NotYet, "a new disk");
    let names = [disk.path().display().to_string()];
    let ours = keys_folders(&names, RunAs::WhoStartsIt, 5).remove(0);
    assert_eq!(says(5), Named::NotYet, "init made the folder just now");
    drop(Pins::open(
        &[ours.clone()],
        Seed::generate(),
        5,
        Before::New,
    ));
    assert!(ours.join(pins::FILE).exists());
    assert_eq!(says(5), Named::NotYet, "it ran, and no map came");

    let put = |name: &str, bytes: &[u8]| std::fs::write(ours.join(name), bytes).unwrap();
    put(pins::FILE, b"what cannot be read");
    assert_eq!(says(5), Named::Yes);
    put(pins::FILE, &[0; 2_000]);
    assert_eq!(says(5), Named::Yes, "too long to be read");
    assert_eq!(
        says(3),
        Named::NotYet,
        "the files are not those of server 3"
    );
    // only a copy that others replaced is left
    std::fs::remove_file(ours.join(pins::FILE)).unwrap();
    put(pins::OUTDATED, b"");
    assert_eq!(says(5), Named::Yes);
    assert!(named_on(Path::new("/nonexistent/disk"), 5).is_err());
}

#[test]
fn one_disk_is_enough_for_a_yes_and_one_that_is_silent_against_a_not_yet() {
    use Joined::{NotKnown, NotYet, Yes};
    let cases: [(&[Joined], Joined); 5] = [
        (&[], NotKnown),
        (&[NotYet, NotYet], NotYet),
        (&[NotYet, NotKnown], NotKnown),
        (&[NotKnown, NotYet, Yes], Yes),
        (&[Yes, NotKnown], Yes),
    ];
    for (disks, all) in cases {
        assert_eq!(together(disks.iter().copied()), all, "{disks:?}");
    }
}
