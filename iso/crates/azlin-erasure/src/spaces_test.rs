//! Which locks keep a space.

use super::*;
use crate::testing::{at_day, space};

const fn lock(kind: LockKind, day: u64) -> LockSeen {
    LockSeen {
        kind,
        until: at_day(day),
    }
}

#[test]
fn only_a_compliance_lock_that_runs_keeps_a_space() {
    let now = at_day(100);
    let one = |lock| latest(None, &[lock], now);
    assert_eq!(one(lock(LockKind::Compliance, 101)), Some(at_day(101)));
    // It ends at the first second of its end.
    assert_eq!(one(lock(LockKind::Compliance, 100)), None);
    assert_eq!(one(lock(LockKind::Compliance, 99)), None);
    assert_eq!(one(lock(LockKind::Governance, 4_000)), None);
    assert_eq!(latest(None, &[], now), None);
}

#[test]
fn the_last_lock_of_all_pages_counts() {
    let now = at_day(100);
    let locks = [
        lock(LockKind::Compliance, 110),
        lock(LockKind::Compliance, 130),
        lock(LockKind::Governance, 900),
        lock(LockKind::Compliance, 120),
    ];
    assert_eq!(latest(None, &locks, now), Some(at_day(130)));
    assert_eq!(latest(Some(at_day(140)), &locks, now), Some(at_day(140)));
    assert_eq!(latest(Some(at_day(105)), &locks, now), Some(at_day(130)));
    // What an earlier page said may have run out since.
    assert_eq!(latest(Some(at_day(99)), &[], now), None);
}

#[test]
fn a_hold_is_looked_at_every_day_and_a_lock_at_its_end() {
    let held = Kept::by_hold(space(1), at_day(3));
    assert_eq!((held.why, held.look_again), (KeptWhy::Hold, at_day(4)));
    let locked = Kept::by_lock(space(1), at_day(400));
    let until = at_day(400);
    assert_eq!(
        (locked.why, locked.look_again),
        (KeptWhy::LockedUntil(until), until)
    );
}

#[test]
fn a_mark_has_a_size() {
    assert_eq!(Mark::new(Vec::new()), Err(MarkTooLong(0)));
    assert_eq!(Mark::new(vec![1; 513]), Err(MarkTooLong(513)));
    assert_eq!(Mark::new(vec![1; 512]).unwrap().as_bytes(), [1; 512]);
}
