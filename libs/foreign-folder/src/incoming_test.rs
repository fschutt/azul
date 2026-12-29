use std::fs;

use super::*;
use crate::{
    carried::Layout,
    hostile::{write, Bed},
};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// Whether a file of the drive, that nobody has looked into, comes to this path.
fn comes(path: &Path) -> Result<(), Stays> {
    can_come_to(path, New::File(Content::Unread))
}

fn files() -> Vec<String> {
    let object = format!("objects/{}/{}", &COMMIT[..2], &COMMIT[2..]);
    ["HEAD", "config", "hooks/post-update", "objects/info/alternates", "packed-refs", "refs/heads/main", object.as_str()].map(String::from).to_vec()
}

/// Somebody gets the files of a repository one after the other, in any order. In no order does git find settings of the drive in the end.
#[test]
fn single_files_never_make_a_repository_with_foreign_settings() {
    let (bed, files) = (Bed::new(), files());
    // the second one has our first line, which everybody can write
    let configs = ["of the drive".to_string(), format!("{}\tfsmonitor = touch started\n", Layout::default().text())];
    let heads = ["ref: refs/heads/main\n", "of the drive"];
    let of_a_folder = |folder| configs.iter().flat_map(move |config| heads.map(|head| (folder, config, head)));
    for (number, (folder, config, head)) in ["design", "proj/.git"].into_iter().flat_map(of_a_folder).enumerate() {
        for first in 0..files.len() {
            for step in [1, 2, 3] {
                let top = bed.path().join(format!("{number}-{first}-{step}")).join(folder);
                if step == 2 {
                    // the person made the folders before
                    fs::create_dir_all(top.join("objects/01")).unwrap();
                    fs::create_dir_all(top.join("refs/heads")).unwrap();
                }
                // 7 files: each step goes through all of them
                for turn in 0..files.len() {
                    let file = top.join(&files[(first + turn * step) % files.len()]);
                    if comes(&file).is_ok() {
                        fs::create_dir_all(file.parent().unwrap()).unwrap();
                        let text = if file.ends_with("config") { config.as_str() } else if file.ends_with("HEAD") { head } else { "of the drive" };
                        fs::write(&file, text).unwrap();
                    }
                }
                let has = |part: &str| top.join(part).exists();
                let is_repository = has("HEAD") && has("objects") && has("refs");
                let is_hostile = has("config") || has("hooks") || has("objects/info/alternates");
                assert!(!(is_repository && is_hostile), "{folder}, {head:?}, from {first} in steps of {step}");
            }
        }
    }
}

/// A file is on its way for an hour, and a sync brings the rest of a repository in this hour.
#[test]
fn the_last_question_is_about_the_open_folder_as_it_is_now() {
    let bed = Bed::new();
    let design = Dir::open_following(&bed.folder("design")).unwrap();
    let asks = |name: &str| can_come_into(&design, name, New::File(Content::Unread));
    assert_eq!((asks("config"), asks("HEAD")), (Ok(()), Ok(())));
    for way in ["HEAD", "objects/01/x", "refs/heads/main"] {
        write(&bed.path(), &format!("design/{way}"), "ref: refs/heads/main\n");
    }
    assert_eq!((asks("config"), asks("packed-refs")), (Err(Stays::Settings), Ok(())));
}

/// What lies around the folder that has the path now says nothing about the one that is open.
#[cfg(unix)]
#[test]
fn into_a_folder_that_was_moved_no_file_comes() {
    let bed = Bed::new();
    let folder = bed.folder("photos");
    let open = Dir::open_following(&folder).unwrap();
    let asks = || can_come_into(&open, "config", New::File(Content::Unread));
    assert_eq!(asks(), Ok(()));
    fs::rename(&folder, bed.folder("design.git").join("hooks")).unwrap();
    assert!(matches!(asks(), Err(Stays::Unreadable(_))), "{:?}", asks());
    fs::create_dir(&folder).unwrap();
    assert!(matches!(asks(), Err(Stays::Unreadable(_))), "{:?}", asks());
}

#[test]
fn a_head_counts_when_git_finds_something_beside_it() {
    let ways = ["HEAD", "a/HEAD", "a/objects/pack/x", "b/Head", "b/hook\u{17f}/update", "c/HEAD", "c/x/config", "d/HEAD/x", "d/config", "objects.txt"];
    assert_eq!(heads(ways), ["a/HEAD", "b/Head"].into());
    assert_eq!(heads(["HEAD", "packed-refs", "info/exclude"]), ["HEAD"].into());
    assert_eq!(heads([".git/HEAD", ".git/config", ".git/logs/HEAD", ".git/logs/refs/heads/main"]), [".git/HEAD"].into());
}

/// A copy that was stopped has written it, right before `HEAD`.
#[test]
fn beside_our_own_config_the_head_comes_and_beside_a_link_to_one_it_does_not() {
    let bed = Bed::new();
    write(&bed.path(), "design/config", &Layout::default().text());
    assert_eq!(comes(&bed.path().join("design/HEAD")), Ok(()));
    #[cfg(unix)]
    {
        fs::create_dir(bed.path().join("linked")).unwrap();
        std::os::unix::fs::symlink("../design/config", bed.path().join("linked/config")).unwrap();
        assert_eq!(comes(&bed.path().join("linked/HEAD")), Err(Stays::LiesHere("config".into())));
    }
}

#[test]
fn data_comes_to_a_repository_of_the_person_and_other_files_come_everywhere() {
    let bed = Bed::new();
    bed.git(&bed.path(), &["init", "-q", "--bare", "plans.git"]);
    let plans = bed.path().join("plans.git");
    assert_eq!(comes(&plans.join("refs/heads/next")), Ok(()));
    for settings in ["config", "hooks/update", "info/attributes"] {
        assert_eq!(comes(&plans.join(settings)), Err(Stays::Settings), "{settings}");
    }
    write(&bed.path(), "notes/HEAD", "ref: refs/heads/main\n");
    assert_eq!(comes(&bed.path().join("notes/config")), Err(Stays::Settings), "it needs two empty folders to be a repository");
    for file in ["notes/a.txt", "new/folder/hooks/a", "config"] {
        assert_eq!(comes(&bed.path().join(file)), Ok(()), "{file}");
    }
}

/// A folder with pictures has a file or a folder `head`, and one with the name `info`. All of it comes. What git can read as a `HEAD` does not come beside it.
#[test]
fn a_file_with_the_name_head_that_git_cannot_read_keeps_nothing_away() {
    let bed = Bed::new();
    let commit = format!("{COMMIT}\n");
    for (number, head) in ["a picture of a head", "", &commit[..39]].into_iter().enumerate() {
        let folder = bed.folder(&format!("{number}/models"));
        write(&folder, "HEAD", head);
        assert_eq!(comes(&folder.join("info/readme.txt")), if number == 2 { Err(Stays::Settings) } else { Ok(()) }, "{head:?}");
        write(&folder, "info/readme.txt", "x");
        for (new, answer) in [("another picture", Ok(())), ("ref: refs/heads/main\n", Err(Stays::LiesHere("info".into()))), (commit.as_str(), Err(Stays::LiesHere("info".into())))] {
            assert_eq!(can_come_to(&folder.join("HEAD"), New::File(Content::Whole(new.as_bytes()))), answer, "{new:?}");
        }
        assert_eq!(can_come_to(&folder.join("HEAD"), New::File(Content::Start(&commit.as_bytes()[..16]))), Err(Stays::LiesHere("info".into())));
    }
    bed.folder("parts/HEAD");
    assert_eq!(comes(&bed.path().join("parts/info/readme.txt")), Ok(()), "a folder is no HEAD");
    bed.folder("other/info");
    assert_eq!(can_come_to(&bed.path().join("other/HEAD"), New::Folder), Ok(()));
}

#[test]
fn the_index_belongs_to_a_checkout_only() {
    let ways: BTreeSet<String> = ["proj/.git/index", "proj/.git/config", "plans/HEAD", "plans/objects", "plans/refs", "plans/index", "proj/index"].map(String::from).into();
    let all = Repositories::with_checkouts(&ways);
    let is_brought = |key: &str| all.what_of(key, Content::Unread).map(|(_, what)| matches!(what, Carried::Brought(_)));
    assert_eq!(is_brought("proj/.git/index"), Some(true));
    assert_eq!(is_brought("plans/index"), Some(false));
    assert_eq!(is_brought("proj/index"), None);
    assert_eq!((folder_of_link("proj/.git"), folder_of_link("plans.git")), (Some("proj"), None));
    assert_eq!(all.takes("proj/.git/index", Content::Start(b"#!/bin/sh\ntouch x")), Err(Stays::Content));
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// A Mac takes `ſ` for `s` and `ﬁ` for `fi`, so git finds `hooks` there when `hookſ` comes. No disk is asked for a name that is not there: a file or a folder
/// made to try it out woke the watcher of a synced folder, which started the next pass, which tried it out again (S0818).
#[test]
fn a_name_that_a_disk_takes_for_one_of_git_is_refused_and_nothing_is_tried_out() {
    let bed = Bed::new();
    for (number, (known, other)) in [("config", "con\u{fb01}g"), ("hooks", "hook\u{17f}"), ("commondir", "commondir "), ("modules", "Modules")].iter().enumerate() {
        let design = bed.folder(&format!("{number}/design"));
        write(&design, "HEAD", "ref: refs/heads/main\n");
        // a time that every disk can hold, and that a change of the folder would replace
        let before = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let is_set = fs::File::open(&design).and_then(|folder| folder.set_modified(before)).is_ok();
        for what in [New::File(Content::Unread), New::Folder, New::Link, New::Moved] {
            assert!(can_come_to(&design.join(other), what).is_err(), "{other:?} is {known:?} for a disk, {what:?}");
        }
        assert_eq!(names_in(&design), ["HEAD"]);
        // Windows opens no folder for this
        assert!(!is_set || fs::metadata(&design).unwrap().modified().unwrap() == before, "{other:?} was tried out in the folder");
    }
}

#[test]
fn a_name_is_usual_when_no_disk_takes_it_for_one_of_git() {
    // the long s, a ligature, the sign for kelvin, wide letters, a letter that nobody sees, the dotted capital I
    let unusual = ["con\u{fb01}g", "hook\u{17f}", "hoo\u{212a}s", "\u{ff48}\u{ff4f}\u{ff4f}\u{ff4b}\u{ff53}", ".g\u{200c}it", ".g\u{130}t", "hook\u{17f}.\u{200d}"];
    for name in ["HEAD", "Head", "config", "hooks.", "hooks ", ".git"].into_iter().chain(unusual) {
        assert!(!is_usual(name), "{name:?}");
    }
    let unlike = ["\u{8a2d}\u{8a08}\u{56f3}", "\u{43f}\u{43b}\u{430}\u{43d}", "\u{1f4f7}", "\u{e9}", "\u{212a}"];
    for name in ["head.png", "con", "configs", "\u{dc}bersicht.txt", "Stra\u{df}e", "\u{e9}cole", "a.txt"].into_iter().chain(unlike) {
        assert!(is_usual(name), "{name:?}");
    }
}

/// `refſ` completes a repository on a Mac, with a `HEAD` and `objects` that came as ordinary files.
#[test]
fn a_folder_that_this_disk_takes_for_refs_completes_a_repository() {
    let bed = Bed::new();
    let design = bed.folder("design");
    write(&design, "HEAD", "ref: refs/heads/main\n");
    fs::create_dir(design.join("objects")).unwrap();
    assert_eq!(comes(&design.join("notes.txt")), Ok(()), "a folder with files");
    fs::create_dir(design.join("ref\u{17f}")).unwrap();
    // from now on every file that git does not write into a repository stays on the drive
    let is_one = design.join("refs").exists();
    assert_eq!(comes(&design.join("notes.txt")), if is_one { Err(Stays::Settings) } else { Ok(()) });
}

/// A file `.git` names a folder that git takes for the repository, wherever that is. A link of this name does the same.
#[test]
fn a_file_with_the_name_git_comes_nowhere() {
    let bed = Bed::new();
    bed.folder("proj");
    for name in ["proj/.git", "proj/.GIT", "new/proj/.git"] {
        let path = bed.path().join(name);
        assert_eq!(comes(&path), Err(Stays::Settings), "{name}");
        assert_eq!(can_come_to(&path, New::Link), Err(Stays::Link), "{name}");
        assert_eq!(can_come_to(&path, New::Moved), Err(Stays::Moved), "{name}");
        assert_eq!(can_come_to(&path, New::Folder), Ok(()), "{name}");
    }
}

/// Folders get new names on the drive, and are renamed here. Nobody looked into them.
#[test]
fn a_renamed_folder_completes_no_repository_and_comes_into_none() {
    let bed = Bed::new();
    for file in ["t/HEAD", "t/objects/x", "t/refs_/y", "own/HEAD", "own/objects/x", "own/refs/y", "notes/post-update"] {
        write(&bed.path(), file, "ref: refs/heads/main\n");
    }
    let moved = |to: &str| can_come_to(&bed.path().join(to), New::Moved);
    assert_eq!(moved("t/refs"), Err(Stays::Moved));
    assert_eq!(moved("own/hooks"), Err(Stays::Moved));
    assert_eq!(moved("own/refs/z"), Err(Stays::Moved));
    assert_eq!(moved("t/hooks"), Err(Stays::Settings));
    assert_eq!(moved("t/notes"), Ok(()));
    assert_eq!(moved("mine"), Ok(()));
}

/// A person gives the branch `Fix/menu` the name `fix/menu`, and a Mac has one folder for both. On Linux `Hooks` would be `hooks` after it, and git would start
/// what lies there.
#[test]
fn a_folder_of_branches_can_get_other_letters_and_no_folder_becomes_one_of_the_settings() {
    let bed = Bed::new();
    for file in ["t/HEAD", "t/objects/x", "own/HEAD", "own/objects/x", "own/refs/heads/Fix/menu", "own/Hooks/post-update"] {
        write(&bed.path(), file, "ref: refs/heads/main\n");
    }
    let respelled = |to: &str| can_come_to(&bed.path().join(to), New::Respelled);
    assert_eq!(respelled("own/refs/heads/fix"), Ok(()));
    assert_eq!(respelled("OWN"), Ok(()), "with the repository in it");
    assert_eq!(respelled("t/notes"), Ok(()));
    for name in ["own/hooks", "own/objects/info", "own/refs", "t/refs"] {
        assert_eq!(respelled(name), Err(Stays::Moved), "{name}");
    }
    assert_eq!(respelled("t/hooks"), Err(Stays::Settings));
}

#[test]
fn the_copy_beside_a_repository_is_asked_whether_it_is_in_one() {
    let bed = Bed::new();
    for file in ["whole/HEAD", "whole/objects/x", "whole/refs/y", "half/HEAD", "half/config"] {
        write(&bed.path(), file, "x");
    }
    let is_in = |path: &str| is_in_repository(&bed.path().join(path)).unwrap();
    assert!(is_in("whole/config") && is_in("whole/new/a.txt"));
    assert!(!is_in("half/hooks/update") && !is_in("notes/config"));
}
