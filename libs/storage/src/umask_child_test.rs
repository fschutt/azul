//! The folder of a test under umask 002: tests that start in the same tick of the clock each get a folder of their own.

use std::path::Path;

use super::umask_child::Top;

#[test]
fn two_folders_made_with_the_same_stamp_are_two_folders() {
    let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&parent).unwrap();
    let first = Top::made_with(&parent, 0x5eed);
    let second = Top::made_with(&parent, 0x5eed);
    assert_ne!(first.0, second.0, "one name for two tests");
    assert!(first.0.is_dir() && second.0.is_dir(), "both folders are made");
    std::fs::write(first.0.join("ran"), b"").unwrap();
    assert!(!second.0.join("ran").exists(), "a file of the first test shows in the second folder");
}
