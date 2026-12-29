//! The writer of a record dates it. A date far ahead kept the record below everything that was written later, for ever.

use super::chatroom_key_job_test::NOW;
use super::chatroom_message_v3_test::{pair, posted};
use super::*;
use crate::limits::AHEAD_MS;

/// Ten years.
const FAR: u64 = 10 * 365 * 24 * 3_600_000;

#[test]
fn a_message_from_the_future_is_dated_when_it_arrives() {
    let mut p = pair();
    // Ada's clock is ten years ahead; Ben answers with a right one
    let first = posted(&mut p.ada_room, &p.ada, "from the future", NOW + FAR);
    let (changes, new) = p.ben_room.take_record_at(&p.ben, first, NOW);
    assert!(new);
    assert_eq!(changes.entries[0].entry.ts, NOW);
    assert_eq!(p.ben_room.messages[0].text, "from the future");

    let mut later = pair();
    let honest = posted(&mut later.ada_room, &later.ada, "a little ahead", NOW + AHEAD_MS);
    let (changes, _) = later.ben_room.take_record_at(&later.ben, honest, NOW);
    assert_eq!(changes.entries[0].entry.ts, NOW + AHEAD_MS, "two honest clocks: the date of the writer");
}

#[test]
fn several_from_the_future_keep_the_order_they_came_in() {
    let mut p = pair();
    p.ben_room.device_now = Some(NOW);
    let dates: Vec<u64> = [u64::MAX, NOW + FAR, NOW - 5, NOW + 2 * FAR].into_iter().map(|written| p.ben_room.date_of(written)).collect();
    assert_eq!(dates, [NOW, NOW + 1, NOW - 5, NOW + 2]);
    // a service that says it is 1970 dates nothing back
    p.ben_room.set_clock(0, NOW);
    assert_eq!(p.ben_room.date_of(NOW), NOW);
}
