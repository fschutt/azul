//! The marks in the head of the test's space.

use super::*;

#[test]
fn a_mark_is_added_once_and_a_head_reads_back() {
    let two = Marks(vec![4]).with(9);
    assert_eq!(two, Marks(vec![4, 9]));
    assert_eq!(two.with(4), two, "a second try is no second move");
    assert_eq!(Marks::read(two.value().as_bytes()), Some(two.clone()));
    assert_eq!((two.head().number, two.head()), (2, two.with(9).head()));
    assert_ne!(
        two.head(),
        Marks(vec![4, 8]).head(),
        "same length, other marks"
    );
    for bad in [&b""[..], b"1,,2", b"1;2", b"\xff"] {
        assert_eq!(Marks::read(bad), None, "{bad:?}");
    }
}

/// A process that was started again knows its newest state, also one that was never confirmed.
#[test]
fn what_a_device_wrote_down_is_there_after_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("newest");
    assert_eq!(Newest::open(file.clone()).unwrap().marks(), None);
    let marks = Marks(vec![1, 2]);
    Newest::open(file.clone()).unwrap().is_now(&marks).unwrap();
    assert_eq!(Newest::open(file.clone()).unwrap().marks(), Some(marks));
    std::fs::write(&file, "torn,").unwrap();
    assert!(
        Newest::open(file).is_err(),
        "it must not begin from nothing"
    );
}
