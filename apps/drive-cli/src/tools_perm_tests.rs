//! `perm::write_file`: a file that is written whole or not at all, and, without `replace`, by exactly one of the writers
//! that race for its name.

use std::{fs, sync::Barrier, thread};

use azul_storage::testing::TempDir;

use crate::tools::perm::write_file;

const WRITERS: usize = 8;
const NAMES: usize = 150;

#[test]
fn of_eight_threads_that_write_one_new_name_exactly_one_wins_and_the_file_holds_its_bytes() {
    let dir = TempDir::new("perm-race");
    let barrier = Barrier::new(WRITERS);
    let results: Vec<Vec<Result<(), String>>> = thread::scope(|scope| {
        let handles: Vec<_> = (0..WRITERS)
            .map(|writer| {
                let (dir, barrier) = (&dir, &barrier);
                scope.spawn(move || {
                    (0..NAMES)
                        .map(|name| {
                            barrier.wait();
                            let path = dir.path().join(format!("key-{name}"));
                            let own = format!("bytes of writer {writer} for name {name}");
                            write_file(&path, own.as_bytes(), 0o600, false).map_err(|failure| failure.code)
                        })
                        .collect()
                })
            })
            .collect();
        handles.into_iter().map(|handle| handle.join().unwrap()).collect()
    });
    for name in 0..NAMES {
        let winners: Vec<usize> = (0..WRITERS).filter(|writer| results[*writer][name].is_ok()).collect();
        assert_eq!(winners.len(), 1, "name {name}: {winners:?}");
        for writer in 0..WRITERS {
            if let Err(code) = &results[writer][name] {
                assert_eq!(code, "exists", "name {name} writer {writer}");
            }
        }
        let held = fs::read_to_string(dir.path().join(format!("key-{name}"))).unwrap();
        assert_eq!(held, format!("bytes of writer {} for name {name}", winners[0]));
    }
    let mut left: Vec<String> = fs::read_dir(dir.path()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    left.retain(|name| !name.starts_with("key-"));
    assert!(left.is_empty(), "no temporary file stays: {left:?}");
}

#[test]
fn a_file_that_is_there_is_not_replaced_without_the_word_and_is_with_it() {
    let dir = TempDir::new("perm-replace");
    let path = dir.path().join("secret.key");
    write_file(&path, b"first", 0o600, false).unwrap();
    let failure = write_file(&path, b"second", 0o600, false).unwrap_err();
    assert_eq!(failure.code, "exists");
    assert_eq!(fs::read(&path).unwrap(), b"first");
    write_file(&path, b"third", 0o600, true).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"third");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let names: Vec<String> = fs::read_dir(dir.path()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, ["secret.key"], "{names:?}");
}

#[cfg(unix)]
fn mode_of(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[cfg(unix)]
fn set_mode_of(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_private_folder_is_made_with_mode_0700_for_every_folder_that_is_new_and_not_only_the_last() {
    use crate::tools::perm::{make_dir, make_private_dir};
    let dir = TempDir::new("perm-private");
    set_mode_of(dir.path(), 0o755);
    let deep = dir.path().join("one/two/three");
    make_private_dir(&deep).unwrap();
    for name in ["one", "one/two", "one/two/three"] {
        assert_eq!(mode_of(&dir.path().join(name)), 0o700, "{name}");
    }
    assert_eq!(mode_of(dir.path()), 0o755, "a folder that was there is not changed");
    let public = dir.path().join("pub/key");
    make_dir(&public, 0o755).unwrap();
    assert_eq!((mode_of(&dir.path().join("pub")), mode_of(&public)), (0o755, 0o755));
    write_file(&dir.path().join("other/deeper/file"), b"x", 0o600, false).unwrap();
    assert_eq!((mode_of(&dir.path().join("other")), mode_of(&dir.path().join("other/deeper"))), (0o700, 0o700));
}

#[cfg(unix)]
#[test]
fn a_folder_that_every_user_can_write_to_is_refused_for_a_secret_unless_it_has_the_sticky_bit() {
    use crate::tools::perm::make_private_dir;
    let dir = TempDir::new("perm-open");
    let target = dir.path().join("shared");
    fs::create_dir(&target).unwrap();
    for ok in [0o700, 0o750, 0o755, 0o775, 0o1777] {
        set_mode_of(&target, ok);
        make_private_dir(&target).unwrap_or_else(|failure| panic!("{ok:o}: {}", failure.message));
    }
    set_mode_of(&target, 0o777);
    let failure = make_private_dir(&target).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (78, "dir-too-open"), "{}", failure.message);
    assert!(failure.message.contains("chmod o-w"), "{}", failure.message);
    let refused = write_file(&target.join("secret.key"), b"x", 0o600, false).unwrap_err();
    assert_eq!(refused.code, "dir-too-open");
    assert!(!target.join("secret.key").exists(), "the open folder stays as it was");
    set_mode_of(&target, 0o700);
}

/// Another user had made the folder, or the config file, before we came. They can put another key or another address into it at any time.
#[cfg(unix)]
#[test]
fn what_belongs_to_another_user_is_no_place_for_a_secret() {
    use crate::tools::perm::check_owner;
    let place = std::path::Path::new("/srv/keys");
    for (owner, me) in [(1000, 1000), (0, 1000), (1000, 0), (0, 0)] {
        check_owner(place, owner, me).unwrap_or_else(|failure| panic!("{owner} {me}: {}", failure.message));
    }
    let refused = check_owner(place, 1001, 1000).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (78, "other-owner"), "{}", refused.message);
}

/// A file and a folder of the user who runs the tests, looked at by another one. (Root gives them to somebody else first, because root may use every
/// place, and everybody may use one of root.)
#[cfg(unix)]
#[test]
fn a_file_and_a_folder_of_another_user_are_refused_and_no_key_is_left_there() {
    use crate::tools::{
        keys::write_pair,
        perm::{check_mode, make_private_dir_of, Others},
    };
    use std::os::unix::fs::{chown, MetadataExt};
    let dir = TempDir::new("perm-owner");
    let (folder, file) = (dir.path().join("keys"), dir.path().join("config"));
    fs::create_dir(&folder).unwrap();
    fs::write(&file, b"x").unwrap();
    set_mode_of(&folder, 0o700);
    set_mode_of(&file, 0o600);
    if fs::metadata(&file).unwrap().uid() == 0 {
        for path in [&folder, &file] {
            chown(path, Some(1001), None).unwrap();
        }
    }
    let owner = fs::metadata(&file).unwrap().uid();
    for others in [Others::Read, Others::Write] {
        assert!(check_mode(&file, fs::metadata(&file), owner, others, |_| String::new()).is_ok());
        assert_eq!(check_mode(&file, fs::metadata(&file), owner + 1, others, |_| String::new()).unwrap_err().code, "other-owner");
    }
    assert!(make_private_dir_of(&folder, owner).is_ok());
    assert_eq!(make_private_dir_of(&folder, owner + 1).unwrap_err().code, "other-owner");
    // A public key that was written before this answer has no secret one, and backups that it seals can never be opened.
    let (public, secret) = (folder.join("k.pub"), folder.join("k.key"));
    let refused = write_pair(&folder, owner + 1, (public.as_path(), "public"), (secret.as_path(), "secret"), false).unwrap_err();
    assert_eq!(refused.code, "other-owner");
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0, "neither of the two keys");
}

/// A folder above the file lets nobody look: the mode of the file is not known, and that was taken for a good one.
#[cfg(unix)]
#[test]
fn a_file_whose_mode_cannot_be_read_is_not_taken_for_a_private_one() {
    use crate::tools::perm::{check_not_writable, check_private};
    let dir = TempDir::new("perm-closed");
    let file = dir.path().join("closed");
    fs::write(&file, b"x").unwrap();
    // a file in the place of a folder gives every user this error, and a closed folder none to root
    let below = file.join("secret.key");
    assert_eq!(check_private(&below, "x").unwrap_err().exit, 74);
    assert_eq!(check_not_writable(&below, "x").unwrap_err().exit, 74);
    assert!(check_private(&dir.path().join("none"), "x").is_ok(), "who reads it next says that it is not there");
}

#[test]
fn a_folder_is_written_out_after_a_file_was_renamed_into_it() {
    use crate::tools::perm::sync_dir;
    let dir = TempDir::new("perm-sync");
    write_file(&dir.path().join("seen.txt"), b"one", 0o600, true).unwrap();
    write_file(&dir.path().join("seen.txt"), b"two", 0o600, true).unwrap();
    assert_eq!(fs::read(dir.path().join("seen.txt")).unwrap(), b"two");
    #[cfg(unix)]
    assert!(sync_dir(dir.path()).is_ok());
    assert!(sync_dir(&dir.path().join("not-there")).is_err());
    let names: Vec<String> = fs::read_dir(dir.path()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, ["seen.txt"], "{names:?}");
}
