//! The session's changes reach the app as `SessionChange` events at the root, one per pass, and
//! the last one stays readable.

use std::time::{Duration, Instant, SystemTime};

use azul_core::events::{EventProvider, EventType, SessionChange};

use super::*;
use crate::managers::suspend::{Cover, Moment, SuspendCause};

fn start() -> Moment {
    Moment {
        wall: SystemTime::now(),
        steady: Instant::now(),
    }
}

fn later(m: Moment, s: u64) -> Moment {
    let d = Duration::from_secs(s);
    Moment {
        wall: m.wall + d,
        steady: m.steady + d,
    }
}

/// Every change a window hears, in order, each with what `last_suspended_ms` answers for it.
fn heard(m: &mut DeviceEventManager, log: &SessionLog) -> Vec<(SessionChange, u64)> {
    let mut all = Vec::new();
    while m.read_next_session_change(log) {
        let told = m.take_pending_session().expect("the change this pass tells of");
        assert_eq!(m.last_session(), Some(told), "the getter answers the change of the event");
        all.push((told, m.last_suspended_ms()));
    }
    all
}

#[test]
fn a_change_is_one_event_at_the_root_and_stays_readable() {
    let mut m = DeviceEventManager::new();
    m.note_session(SessionChange::WillSleep);
    let ts = azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0));
    let kinds: Vec<EventType> = m.get_pending_events(ts).iter().map(|e| e.event_type).collect();
    assert_eq!(kinds, vec![EventType::SessionChange]);
    assert_eq!(m.take_pending_session(), Some(SessionChange::WillSleep));
    assert_eq!(m.take_pending_session(), None);
    assert_eq!(m.last_session(), Some(SessionChange::WillSleep), "still readable");
}

/// The log is the app's: two windows each hear a change once, in arrival order, and a window made
/// later hears only what came after.
#[test]
fn every_window_hears_each_session_change_once() {
    let log = SessionLog::new();
    let mut first = DeviceEventManager::new();
    let mut second = DeviceEventManager::new();
    first.use_session_log(&log);
    second.use_session_log(&log);
    let t = start();
    log.push_at(SessionChange::Locked, t);
    log.push_at(SessionChange::Unlocked, later(t, 6));
    for m in [&mut first, &mut second] {
        assert!(m.session_change_is_waiting(&log));
        assert_eq!(
            heard(m, &log),
            vec![
                (SessionChange::Locked, 0),
                (SessionChange::Suspended, 0),
                (SessionChange::Unlocked, 0),
                (SessionChange::Resumed, 6000),
            ]
        );
        assert!(!m.session_change_is_waiting(&log), "heard once");
    }
    let mut late = DeviceEventManager::new();
    late.use_session_log(&log);
    assert!(heard(&mut late, &log).is_empty(), "nothing from before");
}

/// Another app's windows never hear this app's session changes.
#[test]
fn a_log_is_one_apps_own() {
    let ours = SessionLog::new();
    let theirs = SessionLog::new();
    let mut window = DeviceEventManager::new();
    window.use_session_log(&theirs);
    ours.push(SessionChange::WillSleep);
    assert!(!window.read_next_session_change(&theirs));
    assert_eq!(ours.clone().position(), 2, "a clone is the same log");
}

#[test]
fn a_phone_in_the_background_is_suspended_and_says_so_once() {
    let log = SessionLog::new();
    let mut m = DeviceEventManager::new();
    m.use_session_log(&log);
    let t = start();
    log.suspend_at(SuspendCause::Background, true, t);
    log.suspend_at(SuspendCause::ScreensOff, true, later(t, 1));
    log.suspend_at(SuspendCause::ScreensOff, false, later(t, 9));
    log.suspend_at(SuspendCause::Background, false, later(t, 10));
    assert_eq!(
        heard(&mut m, &log),
        vec![(SessionChange::Suspended, 0), (SessionChange::Resumed, 10_000)]
    );
}

#[test]
fn a_silent_sleep_is_a_resume_with_its_length() {
    let log = SessionLog::new();
    let mut m = DeviceEventManager::new();
    m.use_session_log(&log);
    let t = start();
    log.look_at(t);
    log.look_at(Moment {
        wall: t.wall + Duration::from_secs(42),
        steady: t.steady,
    });
    assert_eq!(heard(&mut m, &log), vec![(SessionChange::Resumed, 42_000)]);
}

/// A lock screen that never says `Unlocked`: the first key press does. The press that locks
/// (a shortcut) does not.
#[test]
fn a_press_ends_a_lock_the_platform_left_open() {
    let log = SessionLog::new();
    let mut m = DeviceEventManager::new();
    m.use_session_log(&log);
    let t = start();
    log.push_at(SessionChange::Locked, t);
    log.user_is_here_at(t);
    assert_eq!(heard(&mut m, &log).len(), 2, "the lock holds");
    log.user_is_here_at(later(t, 30));
    assert_eq!(heard(&mut m, &log), vec![(SessionChange::Resumed, 30_000)]);
    log.push_at(SessionChange::Unlocked, later(t, 31));
    assert_eq!(heard(&mut m, &log), vec![(SessionChange::Unlocked, 30_000)], "no second resume");
}

#[test]
fn a_window_that_did_not_read_for_long_hears_the_newest_changes() {
    let log = SessionLog::new();
    let mut m = DeviceEventManager::new();
    m.use_session_log(&log);
    for _ in 0..100 {
        log.play_suspension(7);
    }
    let all = heard(&mut m, &log);
    assert_eq!(all.len(), SESSION_LOG_LEN);
    assert_eq!(all.last(), Some(&(SessionChange::Resumed, 7)));
}

/// What an app signs out by hears of no absence while its own picker is open, and of the whole one when that took too long.
#[test]
fn the_apps_own_picker_is_told_only_when_it_took_too_long() {
    let log = SessionLog::new();
    let mut m = DeviceEventManager::new();
    m.use_session_log(&log);
    let t = start();
    log.left_the_screen_at(Cover::OwnPicker, t);
    log.look_at(later(t, 60));
    log.suspend_at(SuspendCause::Background, false, later(t, 90));
    assert!(
        heard(&mut m, &log).is_empty(),
        "the person was looking for a file"
    );

    let t = later(t, 100);
    log.left_the_screen_at(Cover::OwnPicker, t);
    log.look_at(later(t, 121));
    assert_eq!(heard(&mut m, &log), vec![(SessionChange::Suspended, 0)]);
    log.suspend_at(SuspendCause::Background, false, later(t, 130));
    assert_eq!(heard(&mut m, &log), vec![(SessionChange::Resumed, 130_000)]);

    let t = later(t, 200);
    log.left_the_screen_at(Cover::AnythingElse, t);
    log.suspend_at(SuspendCause::Background, false, later(t, 6));
    assert_eq!(
        heard(&mut m, &log),
        vec![
            (SessionChange::Suspended, 130_000),
            (SessionChange::Resumed, 6000)
        ]
    );
}

/// An app that signs out after more than five seconds, and the file picker of a phone.
#[test]
fn looking_for_a_file_keeps_a_person_signed_in_until_it_takes_too_long_or_the_screen_goes_off() {
    // how long the app was away by what it is told, when the picker was open for `open` seconds
    let away_ms = |open: u64, screen_off_after: Option<u64>| {
        let log = SessionLog::new();
        let mut m = DeviceEventManager::new();
        m.use_session_log(&log);
        let t = start();
        log.left_the_screen_at(Cover::OwnPicker, t);
        if let Some(after) = screen_off_after {
            log.screen_went_off_at(later(t, after));
        }
        log.suspend_at(SuspendCause::Background, false, later(t, open));
        heard(&mut m, &log).last().map_or(0, |(_, ms)| *ms)
    };
    assert_eq!(away_ms(30, None), 0, "stays");
    assert_eq!(away_ms(121, None), 121_000, "signed out");
    assert_eq!(
        away_ms(30, Some(26)),
        4_000,
        "stays: the screen was off for less than five seconds"
    );
    assert_eq!(away_ms(30, Some(24)), 6_000, "signed out");
}

/// With the app itself in front, or another one, the screen changes nothing: the way of the app off the screen tells.
#[test]
fn a_dark_screen_without_a_picker_is_told_by_the_background_alone() {
    let log = SessionLog::new();
    let mut m = DeviceEventManager::new();
    m.use_session_log(&log);
    let t = start();
    log.screen_went_off_at(t);
    assert!(heard(&mut m, &log).is_empty());
    log.left_the_screen_at(Cover::AnythingElse, later(t, 1));
    log.screen_went_off_at(later(t, 2));
    log.suspend_at(SuspendCause::Background, false, later(t, 9));
    assert_eq!(
        heard(&mut m, &log),
        vec![
            (SessionChange::Suspended, 0),
            (SessionChange::Resumed, 8000)
        ]
    );
}

/// The power button while the picker opens: Android tells of the screen before the app hears that it left it.
#[test]
fn a_screen_that_is_dark_before_the_picker_covers_the_app_holds_nothing_back() {
    let log = SessionLog::new();
    let mut m = DeviceEventManager::new();
    m.use_session_log(&log);
    let t = start();
    log.screen_went_off_at(t);
    log.left_the_screen_at(Cover::OwnPicker, t);
    log.suspend_at(SuspendCause::Background, false, later(t, 6));
    assert_eq!(
        heard(&mut m, &log),
        vec![
            (SessionChange::Suspended, 0),
            (SessionChange::Resumed, 6000)
        ]
    );

    // the next picker, with the screen on
    log.left_the_screen_at(Cover::OwnPicker, later(t, 10));
    log.suspend_at(SuspendCause::Background, false, later(t, 40));
    assert!(heard(&mut m, &log).is_empty());
}
