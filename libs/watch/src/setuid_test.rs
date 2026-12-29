use super::*;
use crate::help::{set_mode, Folder};

fn round(walk: &mut Walk) -> Items {
    for _ in 0..10_000 {
        if let Step::Round(items) = walk.step(1) {
            return items;
        }
    }
    panic!("no end");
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
