use super::*;
use crate::help::{owner_of, set_mode, Folder};

fn whole_round(walk: &mut Walk) -> Found<Items> {
    for _ in 0..10_000 {
        if let Step::Round(found) = walk.step(1) {
            return found;
        }
    }
    panic!("no end");
}

fn round(walk: &mut Walk) -> Items {
    let (items, left) = whole_round(walk).both();
    assert!(left.is_empty(), "{left:?}");
    items
}

#[test]
fn programs_beyond_the_share_of_their_account_are_counted_in_each_round() {
    let folder = Folder::new();
    for name in ["tmp/c", "opt/b", "usr/bin/a"] {
        set_mode(&folder.write(name, "x"), 0o4755);
    }
    let mut walk = Walk::new(&folder.0);
    walk.shares = Shares { root: 2, account: 2, accounts: 2 };
    walk.begin();
    let whose = Whose::of(owner_of(&folder.0));
    for _ in 0..2 {
        let (items, left) = whole_round(&mut walk).both();
        assert_eq!(items.0.keys().map(|item| item.name.rsplit_once('/').unwrap().1).collect::<Vec<_>>(), ["b", "c"], "the first ones by name");
        assert_eq!(left, crate::share::Left::from([(whose, 1)]));
    }
}

#[test]
fn a_setuid_file_is_found_and_the_next_round_begins_again() {
    let folder = Folder::new();
    folder.write("usr/bin/ls", "x");
    let deep = folder.write("tmp/a/b/c/su", "x");
    let mut walk = Walk::new(&folder.0);
    assert_eq!(round(&mut walk), Items::default());
    set_mode(&deep, 0o4755);
    let found = round(&mut walk);
    assert_eq!(found.0.keys().map(|item| item.name.clone()).collect::<Vec<_>>(), vec![deep.to_string_lossy()]);
}

#[test]
fn setgid_counts_only_when_the_group_may_run_it() {
    let folder = Folder::new();
    let path = folder.write("opt/x", "x");
    set_mode(&path, 0o2644);
    assert_eq!(round(&mut Walk::new(&folder.0)), Items::default());
    set_mode(&path, 0o2755);
    assert_eq!(round(&mut Walk::new(&folder.0)).0.len(), 1);
}
