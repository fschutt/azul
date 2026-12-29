//! The keeper of the local nodes: what it does at one look, for each state of a node.

use super::*;

fn node_dir(next: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    if let Some(text) = next {
        std::fs::write(dir.path().join(NEXT_RELEASE), text).unwrap();
    }
    dir
}

/// A node that ends for an update is started as the release it wrote, and only once its process has
/// ended: two processes on one data folder would write over each other.
#[test]
fn a_node_that_ended_for_an_update_is_started_as_that_release() {
    let dir = node_dir(Some("2026.12.30\n"));
    assert_eq!(look(dir.path(), NodeProcess::Runs), Look::StillEnding);
    assert_eq!(
        look(dir.path(), NodeProcess::Ended),
        Look::Start("2026.12.30".into())
    );
}

/// Killed by a test (`dev node kill`, a chaos scenario): no file, so the test finds the node down.
#[test]
fn a_node_that_was_killed_stays_down() {
    let dir = node_dir(None);
    for process in [NodeProcess::Runs, NodeProcess::Ended, NodeProcess::Stopped] {
        assert_eq!(look(dir.path(), process), Look::NoUpdate, "{process:?}");
    }
}

/// `dev down` in the middle of an update: the pid file is gone, and the node stays down.
#[test]
fn a_node_that_was_stopped_during_its_update_stays_down() {
    let dir = node_dir(Some("2026.12.30"));
    assert_eq!(look(dir.path(), NodeProcess::Stopped), Look::Stopped);
    take(dir.path()).unwrap();
    assert_eq!(look(dir.path(), NodeProcess::Ended), Look::NoUpdate);
    assert!(take(dir.path()).is_err(), "there is no file any more");
}

#[test]
fn a_file_that_names_no_release_starts_nothing() {
    let long = "9".repeat(4096);
    for text in ["", "\n", "two words", "../x", long.as_str()] {
        let dir = node_dir(Some(text));
        assert!(
            matches!(look(dir.path(), NodeProcess::Ended), Look::Unreadable(_)),
            "{text:?}"
        );
    }
}

/// A node that hangs while it ends is said in the log, at a pace a person can read.
#[test]
fn a_node_that_does_not_end_is_said_once_in_its_time() {
    let mut ending = Ending::default();
    let begin = Instant::now();
    assert!(ending.within("n1", begin));
    assert!(ending.within("n1", begin + ENDS_WITHIN / 2));
    assert!(!ending.within("n1", begin + ENDS_WITHIN));
    assert!(ending.within("n1", begin + ENDS_WITHIN + EVERY));
    ending.forget("n1");
    assert!(ending.within("n1", begin + ENDS_WITHIN * 3), "a new update");
}
