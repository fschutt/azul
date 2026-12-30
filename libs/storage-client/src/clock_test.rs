use std::time::{Duration, SystemTime, UNIX_EPOCH};

use azlin_chain::{NotFresh, HEAD_AGE_MOST, TIME_LASTS};
use azlin_regbase::MetaGroupId;
use azlin_seams::{Span, Stamp};

use super::{Clock, ComputerClock, Now, Reading, SLEPT};
use crate::group::tests::{team_head, Group, ACCOUNT, GROUP, NOW};

const HOUR: Duration = Duration::from_secs(3_600);
const DAY: Duration = Duration::from_secs(86_400);

/// What the group signed: Thursday.
const THURSDAY: Stamp = NOW;

/// A computer whose clock on the wall shows this at the start.
struct Computer {
    wall: SystemTime,
}

/// So long the program ran before the test looks at the clocks.
const RAN: Duration = Duration::from_secs(1_000);

impl Computer {
    fn that_shows(time: Stamp) -> Computer {
        Computer {
            wall: UNIX_EPOCH + Duration::from_secs(time.as_secs()),
        }
    }

    fn after(&self, passed: Duration) -> Reading {
        self.slept(passed, Duration::ZERO)
    }

    /// The clock that only runs forward stands still while the computer sleeps.
    fn slept(&self, awake: Duration, asleep: Duration) -> Reading {
        Reading {
            forward: RAN + awake,
            wall: self.wall + awake + asleep,
        }
    }
}

/// The time that this clock tells.
fn told(clock: &Clock, now: Reading) -> Option<Stamp> {
    clock.at(now).map(|time| time.time())
}

fn later(by: Duration) -> Option<Stamp> {
    THURSDAY.checked_add(Span::secs(by.as_secs()))
}

/// What a device knows of the time, a moment after this group has told it.
pub(crate) fn told_now(group: &Group, time: Stamp) -> Now {
    let at = Computer::that_shows(time).after(Duration::ZERO).running();
    Now::of(group.says_time(time, at), at).unwrap()
}

/// The group tells this time to a computer that asked at `asked`.
fn tell(clock: &Clock, group: &Group, time: Stamp, asked: Reading) {
    clock.set(group.says_time(time, asked.running()), asked);
}

/// A computer that was told the time at its start.
fn told_at_the_start() -> (Computer, Clock) {
    let (computer, clock) = (Computer::that_shows(THURSDAY), Clock::new());
    let group = Group::new(GROUP, 3);
    tell(&clock, &group, THURSDAY, computer.after(Duration::ZERO));
    (computer, clock)
}

/// The clocks on the wall are two days behind, two days ahead, and at the beginning of time. The signed time is the same for all three, and
/// a head of ten minutes ago is as new as it is.
#[test]
fn a_wrong_clock_of_the_computer_decides_nothing() {
    let group = Group::new(GROUP, 3);
    let key = group.key();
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
    for (shows, stands) in rows {
        let computer = Computer::that_shows(shows);
        let clock = Clock::new();
        assert_eq!(clock.at(computer.after(HOUR)), None, "nobody has asked yet");
        assert_eq!(clock.of_the_computer(), None);
        tell(&clock, &group, THURSDAY, computer.after(Duration::ZERO));
        let now = clock.at(computer.after(HOUR)).unwrap();
        assert_eq!(Some(now.time()), later(HOUR), "{stands:?}");
        assert_eq!(clock.of_the_computer(), Some(stands));

        let is_fresh = |before: Span| {
            let head = group.sign(team_head(now.time().checked_sub(before).unwrap()));
            let head = key.checks(|by| head.check(ACCOUNT, by)).unwrap();
            now.fresh(head).map(|_| ())
        };
        assert_eq!(is_fresh(HEAD_AGE_MOST), Ok(()));
        let old = NotFresh::TooOld { by: two_days };
        assert_eq!(is_fresh(two_days), Err(old));
    }
}

/// The lid was closed for a day. On some systems the clock that only runs forward stood still, and a head from before would look new.
#[test]
fn after_a_sleep_the_time_is_not_known() {
    let (computer, clock) = told_at_the_start();
    let minute = Duration::from_secs(60);
    assert_eq!(told(&clock, computer.slept(minute, DAY)), None);
    // On the others it ran on.
    assert_eq!(told(&clock, computer.after(minute + DAY)), None);
    // A little is the ordinary correction of a clock over the network.
    let corrected = computer.slept(minute, SLEPT);
    assert_eq!(told(&clock, corrected), later(minute));
    // The clock on the wall was set back.
    let mut back = computer.after(HOUR);
    back.wall -= DAY;
    assert_eq!(clock.at(back), None);
}

#[test]
fn a_time_lasts_twelve_hours() {
    let (computer, clock) = told_at_the_start();
    let lasts = Duration::from_secs(TIME_LASTS.as_secs());
    assert_eq!(told(&clock, computer.after(lasts)), later(lasts));
    let over = computer.after(lasts + Duration::from_secs(1));
    assert_eq!(clock.at(over), None);
}

/// The check of the next answer gets the latest time of the group that gives it. The clock of another group is one of its own, and what it
/// says is no step back.
#[test]
fn each_group_has_a_clock_of_its_own() {
    let computer = Computer::that_shows(THURSDAY);
    let (clock, asked) = (Clock::new(), computer.after(HOUR));
    let thursday = Group::new(GROUP, 3).says_time(THURSDAY, asked.running());
    clock.set(thursday, asked);
    let other = MetaGroupId::new(1);
    assert_eq!(clock.latest(other), None);
    let earlier = THURSDAY.checked_sub(Span::hours(5)).unwrap();
    let theirs = Group::new(other, 3).says_time(earlier, asked.running());
    clock.set(theirs, asked);
    assert_eq!(clock.latest(other), Some(theirs));
    assert_eq!(clock.latest(GROUP), Some(thursday));
    assert_eq!(told(&clock, asked), Some(earlier));
}

/// The device speaks for another account from now on, whose group can be another one. It asks for the time again, and still no earlier
/// time of the first group counts.
#[test]
fn another_account_asks_for_the_time_again() {
    let (computer, clock) = told_at_the_start();
    clock.ask_again();
    assert_eq!(told(&clock, computer.after(HOUR)), None);
    let asked = computer.after(Duration::ZERO).running();
    let latest = clock.latest(GROUP).unwrap();
    assert_eq!(latest.at(asked), Ok(THURSDAY));
}
