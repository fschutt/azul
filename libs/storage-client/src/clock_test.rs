use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use azlin_chain::{HeadAge, HEAD_AGE_MOST};
use azlin_regbase::MetaGroupId;
use azlin_seams::{Span, Stamp};

use super::{Clock, ComputerClock, Reading, LASTS, SLEPT};

const GROUP: MetaGroupId = MetaGroupId::new(0);
const HOUR: Duration = Duration::from_secs(3_600);
const DAY: Duration = Duration::from_secs(86_400);

/// What the group signed: Thursday.
const THURSDAY: Stamp = Stamp::from_secs(1_830_000_000);

/// A computer whose clock on the wall shows this at the start.
struct Computer {
    start: Instant,
    wall: SystemTime,
}

impl Computer {
    fn that_shows(time: Stamp) -> Computer {
        Computer {
            start: Instant::now(),
            wall: UNIX_EPOCH + Duration::from_secs(time.as_secs()),
        }
    }

    fn after(&self, passed: Duration) -> Reading {
        self.slept(passed, Duration::ZERO)
    }

    /// The clock that only runs forward stands still while the computer sleeps.
    fn slept(&self, awake: Duration, asleep: Duration) -> Reading {
        Reading {
            forward: self.start + awake,
            wall: self.wall + awake + asleep,
        }
    }
}

fn later(by: Duration) -> Option<Stamp> {
    THURSDAY.checked_add(Span::secs(by.as_secs()))
}

/// The clocks on the wall are two days behind, two days ahead, and at the beginning of time. The signed time is the same for all three, and
/// a head of ten minutes ago is as new as it is.
#[test]
fn a_wrong_clock_of_the_computer_decides_nothing() {
    let two_days = Span::days(2);
    let rows = [
        (THURSDAY, ComputerClock::Right),
        (
            THURSDAY.checked_sub(two_days).unwrap(),
            ComputerClock::Behind(two_days),
        ),
        (
            THURSDAY.checked_add(two_days).unwrap(),
            ComputerClock::Ahead(two_days),
        ),
        (
            Stamp::from_secs(0),
            ComputerClock::Behind(Span::secs(THURSDAY.as_secs())),
        ),
    ];
    for (shows, told) in rows {
        let computer = Computer::that_shows(shows);
        let clock = Clock::new();
        assert_eq!(clock.at(computer.after(HOUR)), None, "nobody has asked yet");
        assert_eq!(clock.of_the_computer(), None);
        clock.set(GROUP, THURSDAY, computer.after(Duration::ZERO));
        let now = clock.at(computer.after(HOUR));
        assert_eq!(now, later(HOUR), "{told:?}");
        assert_eq!(clock.of_the_computer(), Some(told));

        let signed = |before: Span| now.unwrap().checked_sub(before).unwrap();
        let fresh = signed(HEAD_AGE_MOST);
        assert_eq!(HeadAge::of(fresh, now.unwrap()), HeadAge::Fresh);
        let tuesday = signed(two_days);
        let old = HeadAge::TooOld { by: two_days };
        assert_eq!(HeadAge::of(tuesday, now.unwrap()), old);
    }
}

/// The lid was closed for a day. On some systems the clock that only runs forward stood still, and a head from before would look new.
#[test]
fn after_a_sleep_the_time_is_not_known() {
    let computer = Computer::that_shows(THURSDAY);
    let clock = Clock::new();
    clock.set(GROUP, THURSDAY, computer.after(Duration::ZERO));
    let minute = Duration::from_secs(60);
    assert_eq!(clock.at(computer.slept(minute, DAY)), None);
    // On the others it ran on.
    assert_eq!(clock.at(computer.after(minute + DAY)), None);
    // A little is the ordinary correction of a clock over the network.
    let corrected = computer.slept(minute, SLEPT);
    assert_eq!(clock.at(corrected), later(minute));
    // The clock on the wall was set back.
    let mut back = computer.after(HOUR);
    back.wall -= DAY;
    assert_eq!(clock.at(back), None);
}

#[test]
fn a_time_lasts_twelve_hours() {
    let computer = Computer::that_shows(THURSDAY);
    let clock = Clock::new();
    clock.set(GROUP, THURSDAY, computer.after(Duration::ZERO));
    assert_eq!(clock.at(computer.after(LASTS)), later(LASTS));
    let over = computer.after(LASTS + Duration::from_millis(1));
    assert_eq!(clock.at(over), None);
}

/// The clock of the group goes back, or an answer was held up. The device keeps the later time.
#[test]
fn an_earlier_time_does_not_count_after_a_later_one() {
    let computer = Computer::that_shows(THURSDAY);
    let clock = Clock::new();
    clock.set(GROUP, THURSDAY, computer.after(HOUR));
    let earlier = THURSDAY.checked_sub(Span::hours(5)).unwrap();
    clock.set(GROUP, earlier, computer.after(HOUR));
    assert_eq!(clock.at(computer.after(HOUR)), Some(THURSDAY));
    assert_eq!(clock.latest(GROUP), Some(THURSDAY));

    // Another group has a clock of its own, and what it says is no step back.
    let other = MetaGroupId::new(1);
    assert_eq!(clock.latest(other), None);
    clock.set(other, earlier, computer.after(HOUR));
    assert_eq!(clock.latest(other), Some(earlier));
    assert_eq!(clock.latest(GROUP), Some(THURSDAY));
}
