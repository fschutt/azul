//! What rings, and with which sound. No window.

use super::*;

#[test]
fn a_silent_alarm_does_not_mute_the_next_one() {
    assert_eq!(audible(&[]), None);
    assert_eq!(audible(&[Sound::Silent]), Some(Sound::Silent));
    assert_eq!(audible(&[Sound::Silent, Sound::Chime]), Some(Sound::Chime));
    assert_eq!(audible(&[Sound::Beep, Sound::Chime]), Some(Sound::Beep));
}

#[test]
fn a_timer_that_ended_long_ago_does_not_ring() {
    let mut timer = CountdownTimer::new("t", "", 60_000);
    timer.start(0);
    assert!(timer.tick(60_000));
    assert!(!timer_is_stale(&timer, 60_000));
    assert!(!timer_is_stale(&timer, 60_000 + LATE_RING_MINUTES * 60_000));
    assert!(timer_is_stale(&timer, 60_001 + LATE_RING_MINUTES * 60_000));
}

fn at(ms: i64) -> DateTime<Utc> {
    crate::alarm::instant(ms)
}

/// An app with one alarm that rings once, today.
fn app() -> ClockApp {
    let mut s = ClockApp::new(RefAny::new(0_u8), &AppArgs::default());
    s.alarms.push(Alarm::new("a", 7, 0, Local::now().date_naive()));
    s
}

fn alarm_ring(id: &str, ms: i64) -> Ringing {
    Ringing::Alarm { id: id.to_string(), ring: Ring { at: at(ms), kind: RingKind::Occurrence } }
}

/// A second alarm nine minutes into the first one's ring was stopped with it a minute later.
#[test]
fn a_second_ring_has_its_whole_time() {
    let mut s = app();
    add_ring(&mut s, alarm_ring("a", 0), 0);
    add_ring(&mut s, alarm_ring("b", 540_000), 540_000);
    assert_eq!((s.ringing.len(), s.ring_started), (2, 540_000));
}

#[test]
fn a_dismissed_notification_of_a_closed_clock_does_not_ring_again() {
    let mut s = app();
    let rang = Payload::Alarm { id: "a".to_string(), at_ms: 1_000 };
    answer_closed(&mut s, "dismiss", &rang, at(5_000));
    assert_eq!((s.alarms[0].last_rang, s.alarms[0].enabled), (Some(1_000), false));
    assert!(!s.queue.is_idle(), "its file is queued");
}

#[test]
fn a_snoozed_notification_of_a_closed_clock_rings_after_the_snooze() {
    let mut s = app();
    s.alarms[0].snooze_minutes = 5;
    let rang = Payload::Alarm { id: "a".to_string(), at_ms: 1_000 };
    answer_closed(&mut s, "snooze", &rang, at(5_000));
    assert_eq!((s.alarms[0].snoozed_until, s.alarms[0].enabled), (Some(305_000), true));
}

/// The notification stays in the system's list: a tap on it a day later must not switch off the alarm that was
/// set again since.
#[test]
fn an_old_notification_leaves_an_alarm_that_was_set_again_alone() {
    let mut s = app();
    s.alarms[0].last_rang = Some(9_000);
    answer_closed(&mut s, "dismiss", &Payload::Alarm { id: "a".to_string(), at_ms: 1_000 }, at(10_000));
    assert!(s.alarms[0].enabled);
    s.alarms[0].snoozed_until = Some(20_000);
    answer_closed(&mut s, "dismiss", &Payload::Snooze { id: "a".to_string(), at_ms: 1_000 }, at(10_000));
    assert_eq!((s.alarms[0].snoozed_until, s.alarms[0].enabled), (Some(20_000), true));
    answer_closed(&mut s, "dismiss", &Payload::Snooze { id: "a".to_string(), at_ms: 20_000 }, at(21_000));
    assert_eq!((s.alarms[0].snoozed_until, s.alarms[0].enabled), (None, false));
}
