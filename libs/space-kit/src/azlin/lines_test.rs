use azlin_seams::Hash48;

use super::*;
use crate::azlin::rig_test::{Room, LOG};

/// Nobody has set back the storage in these tests.
fn no_restore() -> Restores {
    Restores::new()
}

const ANNA: u8 = 1;
const BOB: u8 = 2;

fn number(number: u64) -> RecordNumber {
    RecordNumber::new(number).expect("a number")
}

#[test]
fn a_line_keeps_its_verdict_when_its_signatures_are_dropped() {
    let room = Room::with(&[ANNA, BOB]);
    let anna = room.log_of(ANNA);
    anna.post("one").expect("the text is taken");
    let first = anna.look().expect("the storage answers").lines;
    let rows = room.rows();
    assert!(rows.iter().all(|row| !row.record.signatures().is_empty()), "the storage keeps them");
    let mut lines = Lines::new(room.space(), LOG, ReadUpTo::BEGIN);
    for row in rows {
        lines.take(row.into(), &no_restore()).expect("it follows");
    }
    let knows = room.knows(ANNA);
    assert_eq!(lines.say(knows.as_ref()), first);
    assert!(lines.rows().iter().all(|row| row.record.signatures().is_empty()), "4 KiB for each message are free again");
    // The member list goes on, so everything is judged anew.
    room.new_key();
    let again = lines.say(room.knows(ANNA).as_ref());
    assert_eq!(again, first);
}

#[test]
fn a_record_of_another_log_is_not_taken() {
    let room = Room::with(&[ANNA]);
    let anna = room.log_of(ANNA);
    anna.post("one").expect("the text is taken");
    anna.look().expect("the storage answers");
    let row = room.rows().remove(0);
    let mut other = Lines::new(room.space(), LogName::from_bytes([8; 16]), ReadUpTo::BEGIN);
    assert_eq!(other.take(row.clone().into(), &no_restore()), Err(NotInThisLog::OtherLog));
    let mut lines = Lines::new(room.space(), LOG, ReadUpTo::BEGIN);
    assert_eq!(lines.take(row.clone().into(), &no_restore()), Ok(()));
    let twice = lines.take(row.into(), &no_restore());
    assert_eq!(twice, Err(NotInThisLog::NotAfter { number: number(1), last: number(1) }));
    assert_eq!(lines.rows().len(), 1);
}

#[test]
fn two_readings_are_the_same_up_to_the_first_other_record() {
    let room = Room::with(&[ANNA]);
    let read = |many: usize| {
        let mut lines = Lines::new(room.space(), LOG, ReadUpTo::BEGIN);
        for row in room.rows().into_iter().take(many) {
            lines.take(row.into(), &no_restore()).expect("it follows");
        }
        lines
    };
    let anna = room.log_of(ANNA);
    for text in ["one", "two", "three"] {
        anna.post(text).expect("the text is taken");
        anna.look().expect("the storage answers");
    }
    let (all, two) = (read(3), read(2));
    assert_eq!((all.same_as(&two), two.same_as(&all), all.same_as(&all)), (2, 2, 3));
    room.set_back_to(1);
    anna_writes_another(&room);
    assert_eq!(all.same_as(&read(2)), 1);
    let begin = ReadUpTo::at(RecordPlace { number: number(9), running: Hash48::from_bytes([1; 48]) });
    assert_eq!(all.same_as(&Lines::new(room.space(), LOG, begin)), 0);
}

#[test]
fn what_a_server_has_shown_is_forgotten_when_another_one_is_asked() {
    let room = Room::with(&[ANNA]);
    let anna = room.log_of(ANNA);
    for text in ["one", "two", "three"] {
        anna.post(text).expect("the text is taken");
        anna.look().expect("the storage answers");
    }
    let mut lines = Lines::new(room.space(), LOG, ReadUpTo::BEGIN);
    let mut rows = room.rows().into_iter();
    lines.take(rows.next().expect("the first").into(), &no_restore()).expect("it follows");
    let had = lines.had();
    let end = lines.end();
    rows.for_each(|row| lines.take(row.into(), &no_restore()).expect("it follows"));
    lines.go_back_to(had, &no_restore());
    assert_eq!((lines.rows().len(), lines.end(), lines.had()), (1, end, had));
    let second = room.rows().remove(1);
    assert_eq!(lines.take(second.into(), &no_restore()), Ok(()), "the next record is the second one again");
}

fn anna_writes_another(room: &std::sync::Arc<Room>) {
    let anna = room.log_of(ANNA);
    anna.post("another").expect("the text is taken");
    anna.look().expect("the storage answers");
}
