use std::fs;

use super::*;
use crate::testkit::Scratch;

fn fill(dir: &Path, name: &str, bytes: usize) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(name), vec![b'x'; bytes]).unwrap();
}

#[test]
fn the_bytes_of_every_file_below_the_folder_are_added() {
    let scratch = Scratch::new("quota");
    fill(scratch.path(), "a", 100);
    fill(&scratch.path().join("sub/deeper"), "b", 250);
    let found = usage(scratch.path(), 1000);
    assert_eq!(found, Usage { bytes: 350, files: 2, complete: true });
}

#[test]
fn a_walk_that_hits_the_cap_says_it_is_not_complete() {
    let scratch = Scratch::new("quota2");
    for number in 0..20 {
        fill(scratch.path(), &format!("f{number}"), 10);
    }
    let found = usage(scratch.path(), 5);
    assert!(!found.complete && found.files <= 5, "{found:?}");
}

#[test]
fn a_folder_over_its_quota_gets_a_note_and_loses_it_when_it_is_under_again() {
    let scratch = Scratch::new("quota3");
    fill(scratch.path(), "big", 2 * 1024 * 1024);
    let home = Scratch::new("quota3");
    let notes = Notes::of(home.path(), "blog.test", "uploads");
    let over = check(scratch.path(), &notes, 1, 1000);
    assert!(over.over && over.told.is_ok() && notes.is_full());
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1, "nothing is written into the folder of the app");
    fs::remove_file(scratch.path().join("big")).unwrap();
    let under = check(scratch.path(), &notes, 1, 1000);
    assert!(!under.over && under.told.is_ok() && !notes.is_full());
}

#[test]
fn a_missing_folder_counts_as_empty() {
    assert_eq!(usage(Path::new("/definitely/not/here"), 10).bytes, 0);
}

/// The runner once wrote the note that a folder is full into the folder. A site that put a link there had the runner make a file where the link leads.
#[test]
fn a_full_site_makes_no_file_in_the_folder_of_another_site() {
    let scratch = Scratch::new("quota4");
    let (own, foreign) = (scratch.path().join("own"), scratch.path().join("other-site"));
    fill(&own, "big", 2 * 1024 * 1024);
    fs::create_dir_all(&foreign).unwrap();
    std::os::unix::fs::symlink(foreign.join("made"), own.join(".azrun-full")).unwrap();
    assert!(check(&own, &Notes::of(scratch.path(), "blog.test", "uploads"), 1, 1000).over);
    assert_eq!(fs::read_dir(&foreign).unwrap().count(), 0);
}
