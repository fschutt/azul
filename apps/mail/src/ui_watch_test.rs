//! What the window wants watched and when the watch starts and stops.

use super::*;

fn inbox<'a>() -> Shown<'a> {
    Shown {
        account: "ada@example.org",
        pushes: true,
        has_secret: true,
        folder: "inbox",
        synced: true,
    }
}

fn target(folder: &str) -> Target {
    (String::from("ada@example.org"), folder.to_string())
}

#[test]
fn a_desktop_watches_the_shown_folder_of_a_signed_in_imap_account() {
    assert_eq!(wanted(false, true, Some(&inbox())), Some(target("inbox")));
}

#[test]
fn a_phone_a_test_run_and_an_account_that_cannot_watch_have_no_watch() {
    assert_eq!(wanted(true, true, Some(&inbox())), None, "a phone that puts the app to sleep: no connection lives there");
    assert_eq!(wanted(false, false, Some(&inbox())), None, "a test or a picture run");
    assert_eq!(wanted(false, true, None), None, "no account shown");
    for shown in [
        Shown { pushes: false, ..inbox() },
        Shown { has_secret: false, ..inbox() },
        Shown { synced: false, ..inbox() },
    ] {
        assert_eq!(wanted(false, true, Some(&shown)), None);
    }
}

/// "Always" in the settings: the app runs on, and new mail arrives in the Inbox whatever was open last.
#[test]
fn a_phone_that_runs_on_watches_the_inbox() {
    assert_eq!(wanted(false, true, Some(&inbox())), Some(target("inbox")));
    assert_eq!(watched_folder(true, Some("work")), Some("inbox"));
    assert_eq!(watched_folder(true, None), Some("inbox"));
    assert_eq!(watched_folder(false, Some("work")), Some("work"));
    assert_eq!(watched_folder(false, None), None);
}

#[test]
fn the_watch_follows_the_shown_folder_one_at_a_time() {
    let now = Instant::now();
    let mut watching = Watching::default();
    assert_eq!(watching.step(now, Some(target("inbox"))), vec![Step::Start(target("inbox"))]);
    watching.started(ThreadId::unique(), target("inbox"));
    assert!(watching.step(now, Some(target("inbox"))).is_empty(), "nothing to do while it is the right one");
    assert_eq!(
        watching.step(now, Some(target("work"))),
        vec![Step::Stop, Step::Start(target("work"))],
        "another folder: the old watch stops, the new one starts"
    );
    assert_eq!(watching.step(now, None), vec![Step::Stop], "nothing shown to watch: it stops");
}

#[test]
fn a_server_without_idle_is_not_tried_again_and_a_broken_connection_after_a_minute() {
    let now = Instant::now();
    let mut watching = Watching::default();
    let one = ThreadId::unique();
    watching.started(one, target("inbox"));
    watching.ended(now, one, "ada@example.org", true);
    assert!(watching.step(now + RETRY * 5, Some(target("inbox"))).is_empty(), "no IDLE: polling only");
    let mut watching = Watching::default();
    watching.started(one, target("inbox"));
    watching.ended(now, one, "ada@example.org", false);
    assert!(watching.step(now + RETRY - Wait::from_secs(1), Some(target("inbox"))).is_empty());
    assert_eq!(watching.step(now + RETRY, Some(target("inbox"))), vec![Step::Start(target("inbox"))]);
}

#[test]
fn the_late_word_of_a_watch_that_was_replaced_is_no_news() {
    let now = Instant::now();
    let mut watching = Watching::default();
    let old = ThreadId::unique();
    let new = ThreadId::unique();
    watching.started(old, target("inbox"));
    assert_eq!(watching.stopped(), Some(old));
    watching.started(new, target("work"));
    assert!(!watching.is_current(old));
    watching.ended(now, old, "ada@example.org", true);
    assert!(watching.is_current(new), "the old watch's end does not end the new one");
    assert!(watching.step(now, Some(target("work"))).is_empty());
}
