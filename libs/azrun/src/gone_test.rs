use std::fs;

use super::*;
use crate::testkit::Scratch;

#[test]
fn what_is_taken_away_is_out_of_the_way_at_once_and_a_link_leads_nowhere() {
    let scratch = Scratch::new("gone");
    let (home, other) = (scratch.path().join("home"), scratch.path().join("other-site"));
    let (first, second) = (home.join("previews/blog.test/v2"), home.join("previews/blog.test/v3"));
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("a.png"), b"x").unwrap();
    fs::create_dir_all(first.join("uploads")).unwrap();
    std::os::unix::fs::symlink(&other, first.join("uploads/2026")).unwrap();
    std::os::unix::fs::symlink(&other, &second).unwrap();
    for path in [&first, &second, &home.join("never-made"), &home.join("never/made")] {
        away(&home, path).unwrap();
        assert!(fs::symlink_metadata(path).is_err());
    }
    assert_eq!(fs::read_dir(folder(&home)).unwrap().count(), 2, "nothing is deleted yet");
    empty(&home);
    assert_eq!(fs::read_dir(folder(&home)).unwrap().count(), 0);
    assert_eq!(fs::read(other.join("a.png")).unwrap(), b"x");
}

/// `fs::remove_dir_all` calls itself for each folder, and a stack that runs over ends the runner with every site.
#[test]
fn a_very_deep_folder_of_an_app_goes_too() {
    let scratch = Scratch::new("gone-deep");
    let home = scratch.path().join("home");
    // A path has an end, so the chain is made from the inside: it moves into a new folder again and again.
    let (chain, next) = (home.join("chain"), home.join("next"));
    fs::create_dir_all(&chain).unwrap();
    for _ in 0..20_000 {
        fs::create_dir(&next).unwrap();
        fs::rename(&chain, next.join("d")).unwrap();
        fs::rename(&next, &chain).unwrap();
    }
    away(&home, &chain).unwrap();
    // On a thread with the stack that the threads of the runner have.
    for _ in 0..10 {
        std::thread::scope(|scope| scope.spawn(|| empty(&home)).join().unwrap());
    }
    assert_eq!(fs::read_dir(folder(&home)).unwrap().count(), 0);
}
