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
fn a_folder_over_its_quota_gets_the_marker_and_loses_it_when_it_is_under_again() {
    let scratch = Scratch::new("quota3");
    fill(scratch.path(), "big", 2 * 1024 * 1024);
    let over = check(scratch.path(), 1, 1000);
    assert!(over.over);
    assert!(scratch.path().join(FULL_MARKER).is_file());
    fs::remove_file(scratch.path().join("big")).unwrap();
    let under = check(scratch.path(), 1, 1000);
    assert!(!under.over);
    assert!(!scratch.path().join(FULL_MARKER).exists());
}

#[test]
fn a_missing_folder_counts_as_empty() {
    assert_eq!(usage(Path::new("/definitely/not/here"), 10).bytes, 0);
}
