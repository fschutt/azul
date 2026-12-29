//! A folder goes with everything in it, whatever the program that owns it put there.

use std::{
    fs,
    io::Write,
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use azul_testroom::Room as TempDir;

use super::{Cleared, AT_ONCE};
use crate::theirs::{Folder, Refused};

/// The folder `own/goes` of a program, and the folder `other` with a file of somebody else.
fn world(what: &str) -> TempDir {
    let dir = TempDir::new(what);
    fs::create_dir_all(dir.path().join("own/goes")).unwrap();
    fs::create_dir(dir.path().join("other")).unwrap();
    fs::write(dir.path().join("other/a"), "other").unwrap();
    dir
}

fn own(dir: &TempDir) -> Folder {
    Folder::open(&dir.path().join("own")).unwrap()
}

fn is_empty(folder: &Path) -> bool {
    fs::read_dir(folder).unwrap().next().is_none()
}

fn other_is_whole(dir: &TempDir) -> bool {
    fs::read_to_string(dir.path().join("other/a")).unwrap() == "other"
}

/// Makes `deep` folders in each other, with a file in every hundredth. The handles go one by one, so the test needs no more than two.
fn deep_below(top: Folder, name: &str, deep: usize) {
    let mut at = top;
    for level in 0..deep {
        if level % 100 == 0 {
            at.new_file("file", 0o640).unwrap().write_all(b"x").unwrap();
        }
        at = at.folder_made(name, 0o750).unwrap();
    }
}

#[test]
fn a_folder_goes_with_its_files_links_and_folders() {
    let dir = world("clear-all");
    let goes = dir.path().join("own/goes");
    fs::create_dir_all(goes.join("a/b/c")).unwrap();
    fs::create_dir_all(goes.join("empty")).unwrap();
    fs::write(goes.join("a/b/file"), "x").unwrap();
    symlink(dir.path().join("other"), goes.join("folder")).unwrap();
    symlink(dir.path().join("other/a"), goes.join("a/b/c/file")).unwrap();
    symlink("nowhere", goes.join("a/broken")).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(goes.join("a/pipe")).status().unwrap().success());
    fs::write(dir.path().join("own/stays"), "x").unwrap();
    assert_eq!(own(&dir).clear("goes", usize::MAX).unwrap(), Cleared::All);
    assert_eq!(fs::read_dir(dir.path().join("own")).unwrap().count(), 1, "what is beside it stays");
    assert!(other_is_whole(&dir));
}

#[test]
fn a_folder_is_emptied_and_stays() {
    let dir = world("clear-empty");
    fs::create_dir_all(dir.path().join("own/goes/a/b")).unwrap();
    fs::create_dir_all(dir.path().join("own/.git/hooks")).unwrap();
    symlink(dir.path().join("other"), dir.path().join("own/link")).unwrap();
    let own = own(&dir);
    assert_eq!(own.empty(2).unwrap(), Cleared::Rest);
    assert_eq!(own.empty(usize::MAX).unwrap(), Cleared::All);
    assert_eq!(own.empty(0).unwrap(), Cleared::All, "an empty folder needs no step");
    assert!(is_empty(&dir.path().join("own")) && other_is_whole(&dir));
}

#[test]
fn a_file_or_a_link_goes_and_a_missing_name_is_told() {
    let dir = world("clear-one");
    fs::write(dir.path().join("own/file"), "x").unwrap();
    symlink(dir.path().join("other"), dir.path().join("own/link")).unwrap();
    let own = own(&dir);
    for name in ["file", "link", "goes"] {
        assert_eq!(own.clear(name, 1).unwrap(), Cleared::All, "{name}");
        assert!(matches!(own.clear(name, 1), Err(Refused::Missing)), "{name}");
    }
    assert!(other_is_whole(&dir) && matches!(own.clear("a/b", 9), Err(Refused::NoName)));
}

/// 20,000 folders in each other: a removal that calls itself needs more stack than a thread has, and one that keeps them open more handles than a
/// process gets.
#[test]
fn it_does_not_matter_how_deep_the_folders_lie() {
    let dir = world("clear-deep");
    let own = own(&dir);
    deep_below(own.folder("goes").unwrap(), "d", 20_000);
    assert_eq!(own.clear("goes", usize::MAX).unwrap(), Cleared::All);
    // longer than a path may be
    let long = "n".repeat(200);
    deep_below(own.folder_made("goes", 0o750).unwrap(), &long, 60);
    assert_eq!(own.clear("goes", usize::MAX).unwrap(), Cleared::All);
    assert!(is_empty(&dir.path().join("own")));
}

#[test]
fn more_names_than_are_read_at_once() {
    let dir = world("clear-wide");
    for number in 0..AT_ONCE + 10 {
        fs::write(dir.path().join("own/goes").join(number.to_string()), "").unwrap();
    }
    assert_eq!(own(&dir).clear("goes", usize::MAX).unwrap(), Cleared::All);
    assert!(is_empty(&dir.path().join("own")));
}

#[test]
fn a_folder_that_nobody_may_read_goes_too() {
    let dir = world("clear-closed");
    let goes = dir.path().join("own/goes");
    fs::create_dir_all(goes.join("a/b/c")).unwrap();
    fs::write(goes.join("a/b/file"), "x").unwrap();
    // from the inside to the outside, as the program would have to do it
    for (folder, mode) in [("a/b/c", 0o000), ("a/b", 0o500), ("a", 0o000), ("", 0o400)] {
        fs::set_permissions(goes.join(folder), fs::Permissions::from_mode(mode)).unwrap();
    }
    assert_eq!(own(&dir).clear("goes", usize::MAX).unwrap(), Cleared::All);
    assert!(is_empty(&dir.path().join("own")));
}

#[test]
fn the_steps_are_counted_and_the_next_call_goes_on() {
    let dir = world("clear-steps");
    let own = own(&dir);
    let goes = dir.path().join("own/goes");
    deep_below(own.folder("goes").unwrap(), "d", 50);
    for number in 0..30 {
        fs::write(goes.join(number.to_string()), "").unwrap();
    }
    assert_eq!(own.clear("goes", 0).unwrap(), Cleared::Rest);
    assert_eq!(fs::read_dir(&goes).unwrap().count(), 32, "without a step nothing goes");
    let mut calls = 1;
    while own.clear("goes", 20).unwrap() == Cleared::Rest {
        calls += 1;
        assert!(goes.is_dir() && calls < 100, "{calls}");
    }
    assert!(calls > 3 && is_empty(&dir.path().join("own")), "{calls}");
}

/// While the folder goes, the program puts a link to the folder of somebody else in the place of one of its folders, and back.
#[test]
fn a_link_that_comes_meanwhile_leads_nowhere_else() {
    let dir = world("clear-swap");
    let (own, stop) = (own(&dir), AtomicBool::new(false));
    let at = |name: &str| dir.path().join("own").join(name);
    thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                // each of these can come too late, and then it fails
                let _ = fs::create_dir_all(at("goes/sub/deep"));
                let _ = fs::write(at("goes/sub/deep/a"), "own");
                let _ = fs::rename(at("goes/sub"), at("aside"));
                let _ = symlink(dir.path().join("other"), at("goes/sub"));
                let _ = fs::remove_file(at("goes/sub"));
                let _ = fs::rename(at("aside"), at("goes/sub"));
            }
        });
        let mut wrong = Vec::new();
        for _ in 0..3_000 {
            match own.clear("goes", 50) {
                Ok(Cleared::All | Cleared::Rest) | Err(Refused::Missing | Refused::Another) => {}
                Err(refused) => wrong.push(refused.to_string()),
            }
        }
        stop.store(true, Ordering::Relaxed);
        assert!(wrong.is_empty(), "{wrong:?}");
    });
    assert!(other_is_whole(&dir));
}

/// A program that makes files faster than they go holds the removal no longer than the steps that were given.
#[test]
fn a_program_that_goes_on_writing_does_not_hold_it() {
    let dir = world("clear-race");
    let (own, stop) = (own(&dir), AtomicBool::new(false));
    let goes = dir.path().join("own/goes");
    thread::scope(|scope| {
        for writer in 0..3 {
            let (goes, stop) = (&goes, &stop);
            scope.spawn(move || {
                let mut number = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    let _ = fs::create_dir_all(goes.join(format!("{writer}-{number}/x/y")));
                    number += 1;
                }
            });
        }
        let ended: Vec<bool> = (0..20).map(|_| matches!(own.clear("goes", 500), Ok(Cleared::All | Cleared::Rest) | Err(Refused::Missing | Refused::Another))).collect();
        stop.store(true, Ordering::Relaxed);
        assert!(ended.iter().all(|ended| *ended), "{ended:?}");
    });
    while matches!(own.clear("goes", 1_000), Ok(Cleared::Rest)) {}
    assert!(is_empty(&dir.path().join("own")));
}
