//! When a wrap can be called damaged, and which one takes its place.

use azlin_keys::UnixTime;

use super::*;

const PHONE: DeviceId = DeviceId::from_bytes([1; 16]);
const LAPTOP: DeviceId = DeviceId::from_bytes([2; 16]);
const A_DAY: u64 = 86_400;

/// Noon of a day.
fn noon(day: u64) -> LeaderTime {
    UnixTime::from_secs(day * A_DAY + A_DAY / 2)
}

fn noted(called: Called, by: DeviceId, now: LeaderTime) -> Called {
    match called.damaged(by, now) {
        Word::Noted(called) => called,
        other => panic!("not written down: {other:?}"),
    }
}

/// The next honest device brings a good one.
fn renewed(called: Called, by: DeviceId) -> Called {
    match called.room_for(by, Whose::OfAPerson) {
        Room::Open(called) => called,
        Room::Taken => panic!("no room beside {called:?}"),
    }
}

/// A thief has the phone. It can say that the wraps are damaged, and it cannot put its own in their place. A wrap of which nobody said so stays too.
#[test]
fn the_device_that_said_it_brings_no_new_one() {
    let everybody = [
        Whose::OfAPerson,
        Whose::OfAGroup(Brings::MayChangeTheKey),
        Whose::OfAGroup(Brings::HasTheKey),
    ];
    let called = noted(Called::Never, PHONE, noon(5));
    assert!(called.is_missing());
    for whose in everybody {
        assert_eq!(called.room_for(PHONE, whose), Room::Taken, "{whose:?}");
        assert_eq!(Called::Never.room_for(LAPTOP, whose), Room::Taken);
        let good = renewed(called, LAPTOP);
        assert!(!good.is_missing());
        assert_eq!(good.room_for(LAPTOP, whose), Room::Taken, "{whose:?}");
        assert_eq!(good.room_for(PHONE, whose), Room::Taken, "{whose:?}");
    }
}

/// Mallory's laptop has sealed the damaged one. It brings no other one on this day and on the next, and a clock that goes back does not let it in. On the
/// third day it may, and the device that called the wrap damaged still may not.
#[test]
fn whoever_sealed_it_waits_until_the_third_day() {
    let called = noted(Called::Never, PHONE, noon(5));
    let next = |by, before| Next {
        by,
        whose: Whose::OfAPerson,
        before,
    };
    let mallory = next(LAPTOP, Before::TheySealedIt);
    let last_second = UnixTime::from_secs(7 * A_DAY - 1);
    for now in [noon(4), noon(5), noon(6), last_second] {
        assert_eq!(called.takes(&mallory, now), Room::Taken, "{now:?}");
        let other = called.takes(&next(LAPTOP, Before::SomebodyElse), now);
        assert!(matches!(other, Room::Open(_)), "{now:?}");
    }
    let third_day = UnixTime::from_secs(7 * A_DAY);
    let taken = called.takes(&mallory, third_day);
    assert_eq!(taken, Room::Open(renewed(called, LAPTOP)));
    for before in [Before::TheySealedIt, Before::SomebodyElse] {
        let said_it = called.takes(&next(PHONE, before), third_day);
        assert_eq!(said_it, Room::Taken, "{before:?}");
    }
    assert_eq!(Called::Never.takes(&mallory, third_day), Room::Taken);
}

/// Whoever only reads the key replaces no wrap that a whole group opens, from no device.
#[test]
fn a_group_gets_a_new_one_only_from_somebody_who_may_change_the_key() {
    let called = noted(Called::Never, PHONE, noon(5));
    let reads = Whose::OfAGroup(Brings::HasTheKey);
    assert_eq!(called.room_for(LAPTOP, reads), Room::Taken);
    let manages = Whose::OfAGroup(Brings::MayChangeTheKey);
    assert!(matches!(called.room_for(LAPTOP, manages), Room::Open(_)));
}

/// Three times a day, and the good wraps between them do not begin a new count. The next day does.
#[test]
fn a_place_is_called_damaged_three_times_a_day() {
    let mut called = Called::Never;
    for _ in 0..DAMAGED_IN_A_DAY {
        called = noted(called, PHONE, noon(5));
        assert_eq!(called.damaged(LAPTOP, noon(5)), Word::StandsAlready);
        called = renewed(called, LAPTOP);
    }
    assert_eq!(called.damaged(PHONE, noon(5)), Word::TooOften);
    assert_eq!(called.damaged(LAPTOP, noon(5)), Word::TooOften);
    called = noted(called, PHONE, noon(6));
    assert_eq!(
        renewed(called, LAPTOP).damaged(PHONE, noon(6)),
        Word::Noted(noted(called_once(6), PHONE, noon(6)))
    );
}

/// What stands beside a wrap after one word on this day and a good wrap.
fn called_once(day: u64) -> Called {
    renewed(noted(Called::Never, PHONE, noon(day)), LAPTOP)
}

/// The bytes of a row. A count that nobody can have reached is damage and no count.
#[test]
fn every_state_reads_back_and_no_other_one_does() {
    let written = |called: Called| {
        let mut w = Writer::new();
        called.put(&mut w);
        w.into_bytes()
    };
    let read = |bytes: &[u8]| {
        let mut r = Reader::new(bytes);
        let called = Called::get(&mut r)?;
        r.finish().map(|()| called)
    };
    let damaged = noted(Called::Never, PHONE, noon(5));
    for called in [Called::Never, damaged, called_once(5)] {
        assert_eq!(read(&written(called)), Ok(called));
    }
    let mut bytes = written(damaged);
    for times in [0, DAMAGED_IN_A_DAY + 1] {
        *bytes.last_mut().expect("a count") = times;
        assert_eq!(read(&bytes), Err(CanonError::BadValue("OnDay")));
    }
    for tag in [0, 4] {
        assert_eq!(read(&[tag]), Err(CanonError::BadTag("Called")));
    }
}
