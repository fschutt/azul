//! A service works in the folder of a program that it does not trust, and the program changes the folder meanwhile.

use std::{
    ffi::OsStr,
    fs,
    io::{Read, Write},
    os::unix::{ffi::OsStrExt, fs::symlink},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use azul_testroom::Room as TempDir;

use super::{Folder, Refused, Stands, Step, DEEPEST};
use crate::Kind;

/// The folder `own` with the folder `sub` in it, and the folder `other`. Each has a file `a` that says whose it is.
fn two(what: &str) -> TempDir {
    let dir = TempDir::new(what);
    for (at, text) in [("own/sub", "own"), ("other", "other")] {
        fs::create_dir_all(dir.path().join(at)).unwrap();
        fs::write(dir.path().join(at).join("a"), text).unwrap();
    }
    dir
}

/// Each entry below `folder` with its kind, by path.
fn walked(folder: &Folder, most: usize) -> Vec<String> {
    let (mut walk, mut found) = (folder.walk(most).unwrap(), Vec::new());
    while let Some(step) = walk.step() {
        found.push(match step {
            Step::Entry(entry) => format!("{} {:?}", entry.path.display(), entry.stat.kind),
            Step::Unreadable(path, error) => format!("{} {:?}", path.display(), error.kind()),
            Step::TooDeep(path) => format!("{} levels", path.components().count()),
            Step::TooMany => "more".to_string(),
        });
    }
    found.sort();
    found
}

#[test]
fn no_step_goes_through_a_link() {
    let dir = two("theirs-link");
    symlink(dir.path().join("other"), dir.path().join("own/way")).unwrap();
    symlink(dir.path().join("other/a"), dir.path().join("own/file")).unwrap();
    symlink(dir.path().join("other/new"), dir.path().join("own/nowhere")).unwrap();
    let own = Folder::open(&dir.path().join("own")).unwrap();
    assert!(matches!(own.folder("way"), Err(Refused::Another)));
    assert!(matches!(own.folder_made("way", 0o750), Err(Refused::Another)));
    assert!(matches!(own.below(["sub", "a"]), Err(Refused::Another)), "a file is no folder");
    assert!(matches!(own.read("file"), Err(Refused::Another)));
    assert!(matches!(own.read("sub"), Err(Refused::Another)), "a folder is no file");
    assert!(matches!(own.new_file("nowhere", 0o640), Err(Refused::Taken)));
    assert_eq!(own.look("way").unwrap().kind, Kind::Link);
    for name in ["way", "file", "nowhere"] {
        own.remove_file(name).unwrap();
    }
    assert!(matches!(own.look("way"), Err(Refused::Missing)));
    assert_eq!(fs::read_dir(dir.path().join("other")).unwrap().count(), 1, "what a link leads to stays, and nothing was made there");
    for name in ["", ".", "..", "sub/a", "a\0b"] {
        assert!(matches!(own.read(name), Err(Refused::NoName)), "{name:?}");
    }
}

#[test]
fn a_file_is_made_moved_read_and_taken_away() {
    let dir = two("theirs-file");
    let own = Folder::open(&dir.path().join("own")).unwrap();
    let deep = own.below_made(["x", "y"], 0o750).unwrap();
    own.new_file("part", 0o640).unwrap().write_all(b"text").unwrap();
    own.rename("part", &deep, "whole").unwrap();
    let (mut file, stat) = own.below(["x", "y"]).unwrap().read("whole").unwrap();
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!((text.as_str(), stat.size), ("text", 4));
    assert!(matches!(own.remove_folder("x"), Err(Refused::Taken)), "a folder with something in it stays");
    deep.remove_file("whole").unwrap();
    own.below(["x"]).unwrap().remove_folder("y").unwrap();
    own.remove_folder("x").unwrap();
    own.new_link(&dir.path().join("other"), "way").unwrap();
    assert_eq!(fs::read_link(dir.path().join("own/way")).unwrap(), dir.path().join("other"));
}

/// While the program swaps the folder `sub` for a link, a read gives its own file or none.
#[test]
fn a_folder_that_is_swapped_for_a_link_leads_nowhere_else() {
    let dir = two("theirs-swap");
    let at = |name: &str| dir.path().join("own").join(name);
    symlink(dir.path().join("other"), at("link")).unwrap();
    let (own, stop, swaps) = (Folder::open(&dir.path().join("own")).unwrap(), AtomicBool::new(false), AtomicU64::new(0));
    let read = || {
        let mut text = String::new();
        if let Ok((mut file, _)) = own.below(["sub"]).and_then(|sub| sub.read("a")) {
            file.read_to_string(&mut text).unwrap();
        }
        text
    };
    thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                for (from, to) in [("sub", "aside"), ("link", "sub"), ("sub", "link"), ("aside", "sub")] {
                    fs::rename(at(from), at(to)).unwrap();
                }
                swaps.fetch_add(1, Ordering::Relaxed);
            }
        });
        // on a busy computer the other thread may get no turn for a while: the tries go on until there were a hundred swaps and a hundred good reads
        let (began, mut tries, mut good, mut foreign) = (Instant::now(), 0, 0, 0);
        while tries < 20_000 || ((swaps.load(Ordering::Relaxed) < 100 || good < 100) && began.elapsed() < Duration::from_secs(120)) {
            tries += 1;
            match read().as_str() {
                "own" => good += 1,
                "" => {}
                _ => foreign += 1,
            }
            let mut walk = own.walk(100).unwrap();
            while let Some(step) = walk.step() {
                if let Step::Entry(entry) = step {
                    foreign += usize::from(entry.stat.size == 5);
                }
            }
        }
        // The other thread ends before a failure is told, or the scope would wait for it.
        stop.store(true, Ordering::Relaxed);
        let swaps = swaps.load(Ordering::Relaxed);
        assert!(swaps >= 100 && good >= 100 && foreign == 0, "{swaps} swaps, {good} good reads, {foreign} times something of the other");
    });
    assert_eq!(read(), "own", "the folder is back in its place");
}

#[test]
fn a_named_pipe_does_not_hold_whoever_opens_it() {
    let dir = two("theirs-pipe");
    azul_testroom::named_pipe(&dir.path().join("own/a.png"));
    let own = Folder::open(&dir.path().join("own")).unwrap();
    assert!(matches!(own.read("a.png"), Err(Refused::Another)));
}

#[test]
fn what_stands_at_a_name_is_opened_in_one_step_and_no_link_is_followed() {
    let dir = two("theirs-stands");
    let at = |name: &str| dir.path().join("own").join(name);
    symlink(dir.path().join("other"), at("way")).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(at("pipe")).status().unwrap().success());
    let own = Folder::open(&dir.path().join("own")).unwrap();
    let Ok(Stands::Folder(sub)) = own.stands("sub") else { panic!("{:?}", own.stands("sub")) };
    // the name gets another owner, and the folder that is open stays the one it was
    fs::rename(at("sub"), at("aside")).unwrap();
    symlink(dir.path().join("other"), at("sub")).unwrap();
    let Ok(Stands::File(mut file, stat)) = sub.stands("a") else { panic!("{:?}", sub.stands("a")) };
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!((text.as_str(), stat.kind), ("own", Kind::File));
    assert!(matches!(own.stands("way"), Ok(Stands::Link(to)) if to == dir.path().join("other")));
    assert!(matches!(own.stands("pipe"), Ok(Stands::Other)));
    assert!(matches!(own.stands("gone"), Err(Refused::Missing)));
    assert!(matches!(own.stands("sub/a"), Err(Refused::NoName)));
}

#[test]
fn a_walk_names_everything_and_ends_where_it_was_told_to() {
    let dir = two("theirs-walk");
    symlink(dir.path().join("other"), dir.path().join("own/way")).unwrap();
    fs::create_dir(dir.path().join("own/empty")).unwrap();
    let own = Folder::open(&dir.path().join("own")).unwrap();
    assert_eq!(walked(&own, 100), ["empty Dir", "sub Dir", "sub/a File", "way Link"]);
    assert_eq!(walked(&own, 4).len(), 4, "as many as there are");
    for most in 0..4 {
        let found = walked(&own, most);
        assert!(found.len() == most + 1 && found.contains(&"more".to_string()), "{most}: {found:?}");
    }
    let names = own.names(2).unwrap();
    assert_eq!((names.names.len(), names.all), (2, false));
    assert!(own.names(3).unwrap().all && own.names(3).unwrap().all, "two walks have a place each");
}

#[test]
fn a_walk_leaves_out_what_lies_too_deep() {
    let dir = TempDir::new("theirs-deep");
    let mut at = Folder::open(dir.path()).unwrap();
    for _ in 0..DEEPEST + 5 {
        at = at.folder_made("d", 0o750).unwrap();
    }
    let found = walked(&Folder::open(dir.path()).unwrap(), 10_000);
    assert_eq!(found.len(), DEEPEST + 1);
    assert!(found.contains(&format!("{DEEPEST} levels")), "{found:?}");
}

/// A name of bytes that are no text is a name like any other. A Mac makes no such file.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_no_text_is_read_like_any_other() {
    let dir = two("theirs-bytes");
    let name = OsStr::from_bytes(b"caf\xe9");
    let own = Folder::open(&dir.path().join("own")).unwrap();
    own.new_file(name, 0o640).unwrap().write_all(b"x").unwrap();
    assert_eq!(own.read(name).unwrap().1.size, 1);
    assert_eq!(walked(&own, 100).len(), 3);
}

/// The administrator reads everything, so this says nothing for him.
#[test]
fn a_folder_that_cannot_be_read_is_told_and_the_walk_goes_on() {
    use std::os::unix::fs::PermissionsExt;
    let dir = two("theirs-closed");
    let sub = dir.path().join("own/sub");
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o000)).unwrap();
    let closed = fs::read_dir(&sub).is_err();
    let found = walked(&Folder::open(&dir.path().join("own")).unwrap(), 100);
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o750)).unwrap();
    if closed {
        assert_eq!(found, ["sub Dir", "sub PermissionDenied"]);
    }
}
