//! What a device notices when it reads a log that a server shows it. The server here is hacked: it holds all
//! records and shows another log than the one that stands there.
//!
//! Implements planning/architecture.md section 5.13 (append logs) and section 2.17 (after a restore).

mod common;

use azlin_chain::Restores;
use azlin_content::pack::pack_name;
use azlin_regbase::RecordPlace;
use azlin_sync_node::{
    write_pack, BeforeFits, BeforeRecord, LoggedRecord, Lost, NotInThisLog, NotSetBack, ReadLog,
    ReadRecord, SignedRecord, Stands, TidyUp,
};
use common::*;

/// Anna and Carl talk. Each of them has read what stands before his message.
fn conversation(messages: &[&str]) -> Log {
    let mut log = Log::new(log_id(1, 1));
    for (n, sealed) in (0u8..).zip(messages) {
        log.says(1 + n % 2, sealed.as_bytes());
    }
    log
}

/// A device that reads from the first record on, and has heard of no restore.
fn reader() -> ReadLog {
    ReadLog::new(log_id(1, 1), &Restores::new())
}

/// Takes these rows, one after the other.
fn read_on(log: &mut ReadLog, rows: &[LoggedRecord], restores: &Restores) -> Vec<ReadRecord> {
    rows.iter()
        .map(|row| {
            log.take(row.seq, &row.record, restores)
                .expect("it comes next")
        })
        .collect()
}

/// What a device sees that reads these rows.
fn read(rows: &[LoggedRecord]) -> Vec<BeforeFits> {
    let seen = read_on(&mut reader(), rows, &Restores::new());
    seen.iter().map(|record| record.before).collect()
}

/// The rows with the numbers 1, 2, ... as a server shows them that hides what it did.
fn numbered_anew(mut rows: Vec<LoggedRecord>) -> Vec<LoggedRecord> {
    for (row, number) in rows.iter_mut().zip(1..) {
        row.seq = seq(number);
    }
    rows
}

const SAID: [&str; 4] = ["please pay", "do not pay", "why not?", "it is a fraud"];

#[test]
fn a_log_that_is_whole_fits() {
    let rows = conversation(&SAID).rows;
    // The place is computed here, and it is the one of the server.
    let mut log = reader();
    assert_eq!(log.before(), BeforeRecord::First);
    for row in &rows {
        assert_eq!(
            log.take(row.seq, &row.record, &Restores::new()),
            Ok(ReadRecord {
                place: row.place(),
                before: BeforeFits::Same,
                stands: Stands::First,
            })
        );
        assert_eq!(log.end(), Some(row.place()));
    }
}

/// The server gives Bob "please pay" and not "do not pay", and leaves the gap in the numbers.
#[test]
fn a_gap_without_a_restore_is_an_alarm() {
    let rows = conversation(&SAID).rows;
    let none = Restores::new();
    let missing = |number| {
        Err(NotInThisLog::Missing {
            number: seq(number),
        })
    };
    let mut log = reader();
    assert_eq!(log.take(seq(2), &rows[1].record, &none), missing(2));
    read_on(&mut log, &rows[..1], &none);
    assert_eq!(log.take(seq(3), &rows[2].record, &none), missing(3));
    // Nothing was taken. When the server shows the record after all, the reading goes on.
    assert_eq!(log.end(), Some(rows[0].place()));
    read_on(&mut log, &rows[1..3], &none);

    // A number as after a restore. Nobody has signed one, or only one of the files of this space, which leaves the messages
    // as they are.
    let above = 4_294_967_299;
    let not_read = Err(NotInThisLog::RestoreNotRead { number: seq(above) });
    assert_eq!(log.take(seq(above), &rows[3].record, &none), not_read);
    let mut of_the_files = Restores::new();
    of_the_files
        .add(restore_of_a_space(7))
        .expect("the first one");
    assert_eq!(
        log.take(seq(above), &rows[3].record, &of_the_files),
        not_read
    );
    // There was one, and the number is one too high: the first message after the restore is not shown.
    let one = storage_restores(&[7]);
    assert_eq!(
        log.take(seq(above + 1), &rows[3].record, &one),
        missing(above + 1)
    );
    // Two restores in the number, and one is known.
    let twice = 2 * 4_294_967_296 + 3;
    assert_eq!(
        log.take(seq(twice), &rows[3].record, &one),
        Err(NotInThisLog::RestoreNotRead { number: seq(twice) })
    );
    assert_eq!(log.end(), Some(rows[2].place()));
}

/// The server closes the gap in the numbers. The next record says that something is missing.
#[test]
fn a_record_that_was_left_out_is_noticed() {
    let mut rows = conversation(&SAID).rows;
    rows.remove(1);
    let seen = read(&numbered_anew(rows));
    assert_eq!(seen[0], BeforeFits::Same);
    assert!(
        seen[1..].iter().all(|fits| *fits != BeforeFits::Same),
        "{seen:?}"
    );
}

/// "do not pay" becomes "pay today", signed by Carl for another occasion or by somebody who has his key.
#[test]
fn a_record_that_was_swapped_is_noticed() {
    let mut rows = conversation(&SAID).rows;
    let before = rows[1].record.text().before;
    rows[1].record = signed(text(log_id(1, 1), 2, before, message(b"pay today")));
    assert_eq!(
        read(&rows),
        [
            BeforeFits::Same,
            BeforeFits::Same,
            BeforeFits::OtherRecords,
            BeforeFits::OtherRecords
        ]
    );
}

/// A record more between two others, and one that stands there twice.
#[test]
fn a_record_that_was_put_in_is_noticed() {
    let rows = conversation(&SAID).rows;
    let before = rows[0].record.text().before;
    let mut put_in = rows[0].clone();
    put_in.record = signed(text(log_id(1, 1), 1, before, message(b"or else")));
    for more in [put_in, rows[0].clone()] {
        let mut shown = vec![rows[0].clone(), more];
        shown.extend(rows[1..].iter().cloned());
        let seen = read(&numbered_anew(shown));
        assert_eq!(seen[0], BeforeFits::Same);
        // It says itself that its author had seen an empty log.
        assert_eq!(seen[1], BeforeFits::HeSawNothing);
        assert_eq!(seen[3..], [BeforeFits::OtherRecords; 2]);
    }
    // The same number again is no log at all.
    let none = Restores::new();
    let mut log = reader();
    read_on(&mut log, &rows, &none);
    let end = log.end();
    assert_eq!(
        log.take(seq(4), &rows[3].record, &none),
        Err(NotInThisLog::NotAfter {
            number: seq(4),
            last: seq(4)
        })
    );
    // A record of another conversation, in which the same people talk.
    let foreign = signed(text(log_id(1, 2), 1, BeforeRecord::First, message(b"yes")));
    assert_eq!(
        log.take(seq(5), &foreign, &none),
        Err(NotInThisLog::OtherLog)
    );
    assert_eq!(log.end(), end, "nothing was taken");
}

/// An editor signs a place that he made up. If the reading stopped there, he alone could take a conversation away
/// from everybody.
#[test]
fn an_invented_place_stops_nobody() {
    let none = Restores::new();
    let mut log = reader();
    read_on(&mut log, &conversation(&SAID).rows, &none);
    let end = log.end().expect("four records");
    let invented = [
        (
            RecordPlace {
                running: hash_of_fill(0xEE),
                ..end
            },
            BeforeFits::OtherRecords,
        ),
        (
            RecordPlace {
                number: seq(900),
                ..end
            },
            BeforeFits::NotShownHere,
        ),
    ];
    for ((place, fits), number) in invented.into_iter().zip(5..) {
        let record = signed(text(log_id(1, 1), 2, after(Some(place)), message(b"x")));
        let taken = log.take(seq(number), &record, &none).expect("it is taken");
        assert_eq!(taken.before, fits);
    }
    let good = signed(text(log_id(1, 1), 1, log.before(), message(b"go on")));
    let taken = log.take(seq(7), &good, &none).expect("it is taken");
    assert_eq!(taken.before, BeforeFits::Same);
}

/// The first three records lie in a pack. A device that opens the pack and one that begins behind it both go on
/// with the fourth.
#[test]
fn a_device_goes_on_behind_a_pack() {
    let none = Restores::new();
    let mut said = SAID.to_vec();
    said.push("then I wait");
    let rows = conversation(&said).rows;
    let pack = write_pack(BeforeRecord::First, &rows[..3]).expect("three records");
    let word = TidyUp {
        pack: pack_name(&pack),
        from: BeforeRecord::First,
        through: rows[2].place(),
        count: 3,
        instead_of: None,
    };
    let mut all = word.open(&pack).expect("its own pack");
    all.extend(rows[3..].iter().cloned());
    assert_eq!(read(&all), [BeforeFits::Same; 5]);

    let begin = after(Some(rows[2].place()));
    let mut late = ReadLog::after(log_id(1, 1), begin, epoch(0));
    for row in &rows[3..] {
        let taken = late.take(row.seq, &row.record, &none).expect("in order");
        assert_eq!((taken.place, taken.before), (row.place(), BeforeFits::Same));
    }
    // Somebody who was off names a place in the pack. This device has not read it, and says so.
    let record = signed(text(
        log_id(1, 1),
        2,
        after(Some(rows[0].place())),
        message(b"late"),
    ));
    let taken = late.take(seq(6), &record, &none).expect("in order");
    assert_eq!(taken.before, BeforeFits::NotReadYet);
}

// ---------------------------------------------------------------------------------------------
// An old message again
// ---------------------------------------------------------------------------------------------

/// "Yes, please pay" was about the bill of last week. The server shows it a second time below the bill of today.
#[test]
fn the_same_text_twice_counts_once_for_every_reader() {
    let none = Restores::new();
    let mut log = conversation(&["the bill of last week", "yes, please pay", "done"]);
    let yes = log.rows[1].record.clone();
    log.says(2, b"the bill of today");
    log.take(yes.clone(), 90);
    let rows = log.rows.clone();
    let again = Stands::Again { first: seq(2) };

    let seen = read_on(&mut reader(), &rows, &none);
    let first = seen[..4].iter().all(|seen| seen.stands == Stands::First);
    assert!(first, "{seen:?}");
    assert_eq!(seen[4].stands, again);
    // Signed anew it is still the old message.
    let signed_anew = SignedRecord::read(yes.text_bytes(), vec![1; 32], Vec::new());
    let mut other = reader();
    read_on(&mut other, &rows[..4], &none);
    let taken = other.take(seq(5), &signed_anew.expect("a record"), &none);
    assert_eq!(taken.map(|taken| taken.stands), Ok(again));

    // Carl had read record 1 when he wrote it. A device that began there would have seen it the first time.
    let mut from_there = ReadLog::after(log_id(1, 1), after(Some(rows[0].place())), epoch(0));
    let seen = read_on(&mut from_there, &rows[1..], &none);
    assert_eq!(seen[3].stands, again);
}

/// A device that began to read later cannot know whether an old message stands there again. It says so, and it does not say
/// so of a message whose author had read what the device has read.
#[test]
fn a_device_that_began_later_says_not_checked_yet() {
    let none = Restores::new();
    let mut log = conversation(&["the bill of last week", "yes, please pay", "done"]);
    let yes = log.rows[1].record.clone();
    log.says(2, b"the bill of today");
    log.take(yes, 90);
    log.says(1, b"I pay");
    let from = |n: usize| {
        let begin = after(Some(log.rows[n - 1].place()));
        let mut late = ReadLog::after(log_id(1, 1), begin, epoch(0));
        let seen = read_on(&mut late, &log.rows[n..], &none);
        seen.iter().map(|seen| seen.stands).collect::<Vec<_>>()
    };
    let (first, not_yet) = (Stands::First, Stands::NotCheckedYet);
    assert_eq!(from(2), [first, first, not_yet, first]);
    assert_eq!(from(4), [not_yet, first]);
    // It names the empty log, and that lies before every place at which somebody can begin.
    let mut late = ReadLog::after(log_id(1, 1), after(log.end()), epoch(0));
    let oldest = &log.rows[0].record;
    let taken = late.take(seq(7), oldest, &none).expect("in order");
    assert_eq!(taken.stands, not_yet);
}

// ---------------------------------------------------------------------------------------------
// After a restore
// ---------------------------------------------------------------------------------------------

/// The server burnt down on Friday, and the copy of the evening before ends with message 3. Bob's laptop has read 5.
#[test]
fn after_a_restore_a_log_goes_on_far_above_its_last_number() {
    let none = Restores::new();
    let mut log = conversation(&["one", "two", "three", "four", "five"]);
    let before_the_fire = log.rows.clone();
    log.comes_back_with(3);
    log.says(1, b"is anybody there?");
    log.says(2, b"yes");
    let numbers: Vec<u64> = log.rows.iter().map(|row| row.seq.get()).collect();
    assert_eq!(numbers, [1, 2, 3, 4_294_967_299, 4_294_967_300]);
    let one = storage_restores(&[7]);

    // Whoever has read as far as the copy goes, or reads everything only now, goes on.
    let mut up_to_the_copy = reader();
    read_on(&mut up_to_the_copy, &log.rows[..3], &none);
    read_on(&mut up_to_the_copy, &log.rows[3..], &one);
    assert_eq!(up_to_the_copy.restore(), epoch(7));
    let mut later = ReadLog::new(log_id(1, 1), &one);
    let seen = read_on(&mut later, &log.rows, &one);
    assert!(seen.iter().all(|seen| seen.before == BeforeFits::Same));

    // Bob learns that two messages were lost, and which.
    let mut bob = reader();
    read_on(&mut bob, &before_the_fire, &none);
    let copy_ends = after(Some(before_the_fire[2].place()));
    let next = &log.rows[3];
    assert_eq!(
        bob.take(next.seq, &next.record, &one),
        Err(NotInThisLog::SetBack { to: copy_ends })
    );
    assert_eq!(bob.end(), Some(before_the_fire[4].place()), "not yet");
    let lost = [before_the_fire[3].place(), before_the_fire[4].place()];
    assert_eq!(
        bob.set_back(copy_ends, &one),
        Ok(Lost {
            restore: epoch(7),
            places: lost.to_vec(),
        })
    );
    read_on(&mut bob, &log.rows[3..], &one);
    assert_eq!(bob.end(), log.end());
    // His phone had put a mark at message 5. It is not said that somebody showed him another log.
    let mark = bob.fits(after(Some(lost[1])));
    assert_eq!(mark, BeforeFits::LostWithRestore);
    // Carl's device sends "four" again, as it was. It was lost, so it stands there for the first time.
    let place = log.take(before_the_fire[3].record.clone(), 99);
    let taken = bob
        .take(place.number, &before_the_fire[3].record, &one)
        .expect("in order");
    assert_eq!((taken.place, taken.stands), (place, Stands::First));
}

/// Two fires, and nobody wrote anything between them. And one after which the log is empty.
#[test]
fn a_number_says_how_many_restores_lie_before_it() {
    let two = storage_restores(&[7, 9]);
    let mut log = conversation(&["one", "two"]);
    log.comes_back_with(2);
    log.comes_back_with(1);
    log.says(1, b"again");
    assert_eq!(log.rows[1].seq.get(), 8_589_934_593);
    let mut later = ReadLog::new(log_id(1, 1), &two);
    read_on(&mut later, &log.rows, &two);
    let mut bob = reader();
    let before = conversation(&["one", "two"]).rows;
    read_on(&mut bob, &before, &Restores::new());
    let copy_ends = after(Some(before[0].place()));
    assert_eq!(
        bob.take(log.rows[1].seq, &log.rows[1].record, &two),
        Err(NotInThisLog::SetBack { to: copy_ends })
    );

    // The conversation began after the copy was made. The server does not know that it was ever there.
    let mut log = conversation(&["one", "two"]);
    log.comes_back_with(0);
    log.says(1, b"from the beginning");
    assert_eq!(log.rows[0].seq.get(), 4_294_967_296);
    let one = storage_restores(&[7]);
    let mut later = ReadLog::new(log_id(1, 1), &one);
    read_on(&mut later, &log.rows, &one);
    let mut bob = reader();
    read_on(&mut bob, &before, &Restores::new());
    let first = BeforeRecord::First;
    let next = &log.rows[0];
    assert_eq!(
        bob.take(next.seq, &next.record, &one),
        Err(NotInThisLog::SetBack { to: first })
    );
    let lost = bob.set_back(first, &one).expect("there was a restore");
    assert_eq!(lost.places, [before[0].place(), before[1].place()]);
    read_on(&mut bob, &log.rows, &one);

    // This device began to read behind the end of the copy. It knows too little to say what is lost.
    let begin = after(Some(before[0].place()));
    let mut late = ReadLog::after(log_id(1, 1), begin, epoch(0));
    assert_eq!(
        late.take(next.seq, &next.record, &one),
        Err(NotInThisLog::ReadAnew)
    );
}

/// A server that wants to get rid of the last messages needs a restore that a person has signed, and it needs a new one each
/// time.
#[test]
fn a_log_is_set_back_only_by_a_restore() {
    let none = Restores::new();
    let mut log = conversation(&["one", "two", "three", "four"]);
    let rows = log.rows.clone();
    let mut bob = reader();
    read_on(&mut bob, &rows, &none);
    let to = |n: usize| after(Some(rows[n - 1].place()));
    assert_eq!(bob.set_back(to(2), &none), Err(NotSetBack::NoRestore));
    let mut of_the_files = Restores::new();
    of_the_files
        .add(restore_of_a_space(7))
        .expect("the first one");
    let files_only = bob.set_back(to(2), &of_the_files);
    assert_eq!(files_only, Err(NotSetBack::NoRestore));
    // A place that he has never seen.
    let one = storage_restores(&[7]);
    let invented = RecordPlace {
        running: hash_of_fill(0xEE),
        ..rows[1].place()
    };
    assert_eq!(
        bob.set_back(after(Some(invented)), &one),
        Err(NotSetBack::NotRead)
    );
    assert_eq!(bob.end(), Some(rows[3].place()), "nothing went");

    let lost = bob.set_back(to(3), &one).expect("there was a restore");
    assert_eq!(lost.places, [rows[3].place()]);
    // The lost message under its old number: then the log was not set back.
    assert_eq!(
        bob.take(seq(4), &rows[3].record, &one),
        Err(NotInThisLog::NotAboveTheCopy { number: seq(4) })
    );
    // The same restore a second time, now for the messages after it.
    log.comes_back_with(3);
    log.says(1, b"after the fire");
    read_on(&mut bob, &log.rows[3..], &one);
    assert_eq!(bob.set_back(to(3), &one), Err(NotSetBack::NoRestore));
    let shown_again = bob.take(seq(4_294_967_298), &rows[3].record, &one);
    assert_eq!(
        shown_again,
        Err(NotInThisLog::NotAfter {
            number: seq(4_294_967_298),
            last: seq(4_294_967_299)
        })
    );
}
