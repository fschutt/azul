use std::fs;

use azlin_testroom::Room;

use super::*;
use crate::root::stat_path;

struct Key(String);

impl MayMake for Key {
    fn key(&self) -> &str {
        &self.0
    }

    fn makes_folders(&self) -> bool {
        true
    }
}

fn exact(a: &str, b: &str) -> bool {
    a == b
}

/// The names of a folder that is here and of one that is asked for: one folder on a Mac.
const ONE_ON_A_MAC: [(&str, &str); 6] = [
    ("design", "Design"),
    ("design", "de\u{17f}ign"),
    ("Strasse", "Stra\u{df}e"),
    ("final", "\u{fb01}nal"),
    ("i\u{307}stanbul", "\u{130}stanbul"),
    ("caf\u{e9}", "cafe\u{301}"),
];

const OTHERS: [(&str, &str); 3] = [("istanbul", "\u{130}stanbul"), ("team", "team."), ("team", "team ")];

/// A new folder with `above/here` in it, and whether the disk opens this one for `above/asked`.
fn folder(above: &str, here: &str, asked: &str) -> (Room, bool) {
    let room = Room::new("beneath-ways");
    fs::create_dir_all(room.path().join(above).join(here)).unwrap();
    let id = |name: &str| stat_path(&room.path().join(above).join(name)).map_or(FileId::UNKNOWN, |stat| stat.id());
    let is_one = id(here).same(&id(asked)).is_same();
    (room, is_one)
}

/// The disk of this computer decides which of the pairs are one folder. Whatever it says, nothing of the second name comes into the folder of the first.
#[test]
fn a_folder_that_the_disk_opens_for_another_name_is_told_with_both_names() {
    // a Mac can have a disk that keeps upper and lower case apart
    let is_usual_mac = cfg!(target_os = "macos") && folder("", "design", "Design").1;
    for above in ["", "a/b/"] {
        for (here, asked) in ONE_ON_A_MAC.into_iter().chain(OTHERS) {
            let (room, is_one) = folder(above, here, asked);
            assert!(is_one || !is_usual_mac || OTHERS.contains(&(here, asked)), "{here:?} and {asked:?} are one folder on a Mac");
            let root = Root::open(room.path()).unwrap();
            let key = Key(format!("{above}{asked}/hooks/pre-receive"));
            // on Windows a name that ends with a dot or a blank is no name at all
            let reached = match Ways::new(&root, exact).to_file(&key) {
                Err(BeneathError::BadName(_)) => continue,
                other => other.unwrap(),
            };
            match reached {
                Reached::Other(other) => {
                    assert!(is_one, "{here:?} and {asked:?} are two folders on this disk");
                    assert_eq!(other, OtherName { asked: format!("{above}{asked}"), here: Some(format!("{above}{here}")) });
                }
                Reached::There(there) => {
                    assert!(!is_one, "{here:?} and {asked:?} are one folder on this disk");
                    assert_eq!(there.missing(), format!("{asked}/hooks/pre-receive"));
                }
            }
        }
    }
}

/// A Mac can write `é` in two ways, and the caller takes both for one name.
#[test]
fn two_spellings_that_are_one_name_for_the_caller_are_one_folder() {
    let room = Room::new("beneath-ways-forms");
    fs::create_dir(room.path().join("cafe\u{301}")).unwrap();
    let root = Root::open(room.path()).unwrap();
    let ways = Ways::new(&root, |a, b| a == b || a.replace("e\u{301}", "\u{e9}") == b.replace("e\u{301}", "\u{e9}"));
    let key = Key("caf\u{e9}/a.txt".into());
    assert!(matches!(ways.to_file(&key).unwrap(), Reached::There(_)));
}

#[test]
fn only_what_is_missing_is_made() {
    let room = Room::new("beneath-ways-made");
    fs::create_dir_all(room.path().join("a/b")).unwrap();
    let root = Root::open(room.path()).unwrap();
    let ways = Ways::new(&root, exact);
    let key = Key("a/b/c/d/e.txt".into());
    let Reached::There(there) = ways.to_file(&key).unwrap() else { panic!("every folder has its name") };
    assert_eq!((there.way().len(), there.missing()), (3, "c/d/e.txt"));
    assert!(!room.path().join("a/b/c").exists(), "the look makes nothing");
    let (dir, name) = ways.make_parent(there).unwrap();
    assert_eq!((dir.rel(), name), ("a/b/c/d", "e.txt"));

    let key = Key("a/b/x".into());
    let Reached::There(there) = ways.to_folder(&key).unwrap() else { panic!("every folder has its name") };
    assert_eq!(ways.make_folder(there).unwrap().rel(), "a/b/x");
    assert!(room.path().join("a/b/x").is_dir());
}

/// The answer of the first look is not kept for another folder that has the name later.
#[test]
fn a_folder_that_was_changed_for_another_one_is_looked_at_again() {
    let room = Room::new("beneath-ways-again");
    fs::create_dir(room.path().join("design")).unwrap();
    let root = Root::open(room.path()).unwrap();
    let ways = Ways::new(&root, exact);
    let key = Key("design/a.txt".into());
    assert!(matches!(ways.to_file(&key).unwrap(), Reached::There(_)));
    fs::rename(room.path().join("design"), room.path().join("old")).unwrap();
    fs::create_dir(room.path().join("Design")).unwrap();
    match ways.to_file(&key).unwrap() {
        Reached::Other(other) => assert_eq!(other.here.as_deref(), Some("Design")),
        Reached::There(there) => assert_eq!(there.missing(), "design/a.txt", "a disk that keeps both names apart"),
    }
}
