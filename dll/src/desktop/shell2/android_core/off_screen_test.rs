//! The loop of an app in the background.

use core::time::Duration;

use azul_core::task::ThreadId;

use super::{OffScreen, CHECK_MS, QUIET_CHECK_MS, QUIET_NEWS_MS};

fn ms(n: u64) -> Option<Duration> {
    Some(Duration::from_millis(n))
}

#[test]
fn an_app_without_a_service_sleeps_until_something_wakes_it() {
    assert_eq!(OffScreen::default().wait(Some(16)), None);
    assert_eq!(OffScreen::default().wait(None), None);
}

#[test]
fn a_keepalive_turns_its_timers_slowly() {
    let app = OffScreen { keepalive: true, ..OffScreen::default() };
    assert_eq!(app.wait(Some(16)), ms(5_000), "a timer of 60 pictures a second does not run at that speed in a pocket");
    assert_eq!(app.wait(Some(20_000)), ms(20_000));
    assert_eq!(app.wait(Some(900_000)), ms(60_000));
    assert_eq!(app.wait(None), ms(60_000));
}

#[test]
fn during_a_check_the_loop_turns_as_the_timers_want() {
    let mut app = OffScreen::default();
    app.start_check(1_000, ThreadId::unique());
    assert_eq!(app.wait(Some(200)), ms(200));
    assert_eq!(app.wait(Some(0)), ms(50), "an overdue timer does not make it spin");
    assert_eq!(app.wait(None), ms(1_000));
}

#[test]
fn a_check_ends_when_nothing_ran_for_a_while_and_is_ended_once() {
    let mut app = OffScreen::default();
    assert!(!app.check_ended(0, None, false), "there is none");
    let waits_for_a_server_all_day = ThreadId::unique();
    app.start_check(1_000, ThreadId::unique());
    let (one_account, the_other) = (ThreadId::unique(), ThreadId::unique());
    assert!(!app.check_ended(3_000, None, false), "the app has not even begun");
    assert!(!app.check_ended(9_000, [waits_for_a_server_all_day, one_account], false), "mail is being fetched");
    assert!(!app.check_ended(11_000, [waits_for_a_server_all_day], false), "the next account has its turn in a moment");
    assert!(!app.check_ended(20_000, [waits_for_a_server_all_day, the_other], false));
    assert!(!app.check_ended(20_000 + QUIET_CHECK_MS - 1, [waits_for_a_server_all_day], false));
    assert!(app.check_ended(20_000 + QUIET_CHECK_MS, [waits_for_a_server_all_day], false));
    assert!(!app.check_ended(20_000 + QUIET_CHECK_MS + 1, None, false), "the phone is told once");
    assert_eq!(app.wait(Some(16)), None);
}

/// A server that never answers must not keep the phone awake, and the next alarm must not lengthen a check that hangs.
#[test]
fn a_check_that_hangs_is_ended_by_the_clock() {
    let mut app = OffScreen::default();
    app.start_check(1_000, ThreadId::unique());
    let hangs = ThreadId::unique();
    app.start_check(30_000, ThreadId::unique());
    assert!(!app.check_ended(1_000 + CHECK_MS - 1, [hangs], false));
    assert!(app.check_ended(1_000 + CHECK_MS, [hangs], false));
}

/// A request of the app (`HttpRequestConfig::http_request`) is no thread of it.
#[test]
fn a_check_waits_for_an_answer_that_is_on_its_way() {
    let mut app = OffScreen::default();
    app.start_check(1_000, ThreadId::unique());
    assert!(!app.check_ended(9_000, None, true));
    assert!(!app.check_ended(9_000 + QUIET_CHECK_MS - 1, None, false));
    assert!(app.check_ended(9_000 + QUIET_CHECK_MS, None, false));
}

/// On a slow network a check is over before the mail is there: at the next one the phone stays awake for the rest.
#[test]
fn work_that_was_left_is_waited_for_at_the_next_check() {
    let mut app = OffScreen::default();
    app.start_check(1_000, ThreadId::unique());
    let slow = ThreadId::unique();
    assert!(app.check_ended(1_000 + CHECK_MS, [slow], false));
    app.start_check(900_000, ThreadId::unique());
    assert!(!app.check_ended(900_000 + QUIET_CHECK_MS, [slow], false));
    assert!(app.check_ended(900_000 + 2 * QUIET_CHECK_MS, None, false));
    app.start_check(1_800_000, ThreadId::unique());
    assert!(app.check_ended(1_800_000 + QUIET_CHECK_MS, [slow], false), "nothing was left the last time");
}

/// The server says "new mail" on the open connection: the phone must not fall asleep between that and the mail.
#[test]
fn news_keep_the_phone_awake_until_they_are_followed_up() {
    let connection = ThreadId::unique();
    let mut app = OffScreen { keepalive: true, ..OffScreen::default() };
    assert!(app.news(1_000, ThreadId::unique()));
    assert!(!app.news(1_100, ThreadId::unique()), "it is awake already");
    assert_eq!(app.wait(Some(200)), ms(200));
    let fetches = ThreadId::unique();
    assert!(!app.check_ended(3_000, [connection, fetches], false));
    assert!(app.check_ended(3_000 + QUIET_NEWS_MS, [connection], false));

    assert!(app.news(10_000, ThreadId::unique()));
    app.start_check(11_000, ThreadId::unique());
    assert!(!app.check_ended(11_000 + QUIET_NEWS_MS, None, false), "the alarm rang meanwhile: the app has the time of a check");
    assert!(app.check_ended(11_000 + QUIET_CHECK_MS, None, false));

    let mut sleeps = OffScreen::default();
    assert!(!sleeps.news(1_000, ThreadId::unique()), "an app that asked for nothing is not held awake");
}

#[test]
fn the_app_on_the_screen_has_no_check() {
    let mut app = OffScreen::default();
    app.start_check(1_000, ThreadId::unique());
    assert!(app.end_check());
    assert!(!app.end_check());
}
