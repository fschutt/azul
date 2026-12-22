//! When a folder is looked at.

use super::*;
use crate::testing::TempDir;

#[test]
fn a_look_waits_for_a_batch_and_is_not_forgotten() {
    let mut l = Lookout::new();
    assert!(l.due(false), "never looked");
    assert!(!l.begin(true));
    assert!(l.begin(false));
    assert!(l.is_looking() && !l.begin(false), "one at a time");
    l.done(None);
    assert!(!l.due(false), "the last look was just now");
    l.last = Instant::now().checked_sub(LOOK_GAP);
    assert!(l.due(false), "asked for while it ran");
    assert!(l.begin(false));
    l.done(None);
    l.last = Instant::now().checked_sub(LOOK_GAP);
    assert!(!l.due(false), "nobody asked");
    assert!(l.due(true));
}

#[test]
fn a_file_another_program_writes_is_heard() {
    let dir = TempDir::create();
    let mut l = Lookout::new();
    assert!(l.needs_watcher() && l.begin(false));
    l.done(watch(&dir.0.join("tasks")));
    assert!(!l.needs_watcher());
    // What the watcher heard of the folder being made.
    std::thread::sleep(Duration::from_millis(500));
    if l.due(false) || l.wanted {
        assert!(l.begin(false));
        l.done(None);
    }
    std::fs::write(dir.0.join("tasks/a.json"), b"{}").unwrap();
    let heard = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        l.due(false)
    });
    assert!(heard);
}

#[test]
fn a_failed_write_is_tried_again_later() {
    let mut l = Lookout::new();
    assert!(!l.retry_due(true), "not at once");
    l.retry_at = Some(Instant::now());
    assert!(l.retry_due(true));
    assert!(!l.retry_due(true));
    assert!(!l.retry_due(false) && l.retry_at.is_none());
}
