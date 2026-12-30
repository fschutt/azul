//! What a device notices when it reads a log that a server shows it. The server here is hacked: it holds all
//! records and shows another log than the one that stands there.
//!
//! Implements planning/architecture.md section 5.13 (append logs) and section 2.17 (after a restore).

mod common;

use azlin_chain::Restores;
use azlin_content::pack::pack_name;
use azlin_regbase::{RecordNumber, RecordPlace, Written};
use azlin_sync_node::{
    number_after, write_pack, BeforeFits, BeforeRecord, LoggedRecord, Lost, NoRecordPack,
    NotInThisLog, NotSetBack, PackNotTaken, ReadLog, ReadRecord, ReadUpTo, SetBack, SignedRecord,
    Stands, TidyUp,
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
    ReadLog::new(log_id(1, 1))
}

/// A device that goes on from this place, and knows nothing about what lies before it.
fn reader_from(place: RecordPlace) -> ReadLog {
    ReadLog::after(log_id(1, 1), ReadUpTo::at(place))
}

/// The log has to go back before this record can be taken.
#[track_caller]
fn goes_back(log: &mut ReadLog, row: &LoggedRecord, restores: &Restores) -> SetBack {
    let end = log.up_to();
    let refusal = log.take(row.seq, &row.record, restores);
    let Err(NotInThisLog::SetBack(back)) = refusal else {
        panic!("it has to go back first: {refusal:?}");
    };
    assert_eq!(
        log.up_to(),
        end,
        "nothing happens before the device says so"
    );
    back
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
    let above = after_restore(7, 4);
    assert_eq!(
        log.take(above, &rows[3].record, &none),
        Err(NotInThisLog::RestoreNotRead { restore: epoch(7) })
    );
    let mut of_the_files = Restores::new();
    of_the_files
        .add(restore_of_a_space(7))
        .expect("the first one");
    assert_eq!(
        log.take(above, &rows[3].record, &of_the_files),
        Err(NotInThisLog::RestoreOfFiles { restore: epoch(7) })
    );
    // There was one, and the first message after it is not shown.
    let one = storage_restores(&[(7, 0)]);
    let second = after_restore(7, 5);
    assert_eq!(
        log.take(second, &rows[3].record, &one),
        Err(NotInThisLog::Missing { number: second })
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
    let mut early = reader();
    let taken = early.take_pack(&word, &pack, &|_| true, &none);
    let taken = taken.expect("its own pack");
    assert!(taken.iter().map(|taken| &taken.logged).eq(&rows[..3]));
    let seen = read_on(&mut early, &rows[3..], &none);
    let fits = taken.iter().map(|taken| taken.read.before);
    assert!(fits
        .chain(seen.iter().map(|seen| seen.before))
        .all(|fits| fits == BeforeFits::Same));

    let mut late = reader_from(rows[2].place());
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
    let mut from_there = reader_from(rows[0].place());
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
        let mut late = reader_from(log.rows[n - 1].place());
        let seen = read_on(&mut late, &log.rows[n..], &none);
        seen.iter().map(|seen| seen.stands).collect::<Vec<_>>()
    };
    let (first, not_yet) = (Stands::First, Stands::NotCheckedYet);
    assert_eq!(from(2), [first, first, not_yet, first]);
    assert_eq!(from(4), [not_yet, first]);
    // It names the empty log, and that lies before every place at which somebody can begin.
    let mut late = reader_from(log.end().expect("six records"));
    let oldest = &log.rows[0].record;
    let taken = late.take(seq(7), oldest, &none).expect("in order");
    assert_eq!(taken.stands, not_yet);
}

/// Somebody who tidies up a log is an editor like any other. A pack with a message that nobody signed, or with another one
/// at a place that was read here before, is not taken, and nothing of it is.
#[test]
fn a_pack_does_not_change_what_was_read() {
    let none = Restores::new();
    let rows = conversation(&SAID).rows;
    let tidy = |rows: &[LoggedRecord]| {
        let pack = write_pack(BeforeRecord::First, rows).expect("some records");
        let word = TidyUp {
            pack: pack_name(&pack),
            from: BeforeRecord::First,
            through: rows.last().expect("some records").place(),
            count: rows.len() as u64,
            instead_of: None,
        };
        (word, pack)
    };
    let (word, pack) = tidy(&rows);
    let not_the_third = |row: &LoggedRecord| row.seq != seq(3);
    let mut log = reader();
    assert_eq!(
        log.take_pack(&word, &pack, &not_the_third, &none),
        Err(PackNotTaken::NotSigned(seq(3)))
    );
    assert_eq!(log.end(), None, "nothing was taken");
    // Two are here already, so there are two new ones.
    read_on(&mut log, &rows[..2], &none);
    let taken = log.take_pack(&word, &pack, &|_| true, &none);
    let taken = taken.expect("its own pack");
    assert!(taken.iter().map(|taken| &taken.logged).eq(&rows[2..]));
    // Once more: there is nothing new in it.
    let again = log.take_pack(&word, &pack, &|_| true, &none);
    assert_eq!(again, Ok(Vec::new()));
    // Somebody who began at the third looks at the third and at the fourth.
    let mut late = reader_from(rows[2].place());
    let taken = late.take_pack(&word, &pack, &|_| true, &none);
    assert_eq!(taken.map(|taken| taken.len()), Ok(1));

    // "do not pay" becomes "pay today", and all running hashes after it are computed again.
    let mut other = Log::new(log_id(1, 1));
    other.take(rows[0].record.clone(), 1);
    let before = rows[1].record.text().before;
    let changed = signed(text(log_id(1, 1), 2, before, message(b"pay today")));
    other.take(changed, 2);
    other.take(rows[2].record.clone(), 3);
    let (word, pack) = tidy(&other.rows);
    let mut log = reader();
    read_on(&mut log, &rows[..2], &none);
    let refusal = NotInThisLog::NotAfter {
        number: seq(2),
        last: seq(2),
    };
    assert_eq!(
        log.take_pack(&word, &pack, &|_| true, &none),
        Err(PackNotTaken::Record(refusal))
    );
    assert_eq!(log.end(), Some(rows[1].place()));
    // The bytes of another pack.
    assert_eq!(
        log.take_pack(&word, b"azlin-records-1\n", &|_| true, &none),
        Err(PackNotTaken::Pack(NoRecordPack::OtherPack))
    );
}

// ---------------------------------------------------------------------------------------------
// After a restore
// ---------------------------------------------------------------------------------------------

/// What the registry and every device count.
#[test]
fn the_number_names_the_restore_and_the_place_goes_on() {
    let next = |last: Option<RecordNumber>, restore| number_after(last, epoch(restore));
    assert_eq!(next(None, 0), Some(seq(1)));
    assert_eq!(next(Some(seq(1)), 0), Some(seq(2)));
    // A log without a record can have had some that the copy does not know.
    assert_eq!(next(None, 7), Some(after_restore(7, 1)));
    // The seconds since 1970 of a day in the year 2026.
    let friday = 1_798_700_000;
    let first = next(Some(seq(100)), friday);
    assert_eq!(first, Some(after_restore(friday, 101)));
    assert_eq!(first.map(RecordNumber::place), Some(101));
    assert_eq!(first.map(RecordNumber::restore), Some(epoch(friday)));
    assert_eq!(next(first, friday), Some(after_restore(friday, 102)));
    // There is no way back to an earlier restore, no place after the last one, and no room for a larger number.
    assert_eq!(next(first, friday - 1), None);
    assert_eq!(next(Some(seq(4_294_967_295)), 0), None);
    assert_eq!(next(None, 4_294_967_295).map(|next| next.place()), Some(1));
    assert_eq!(next(None, 4_294_967_296), None);
}

/// The server burnt down on Friday, and the copy of the evening before ends with message 3. Bob's laptop has read 5.
#[test]
fn after_a_restore_a_log_goes_on_far_above_its_last_number() {
    let none = Restores::new();
    let mut log = conversation(&["one", "two", "three", "four", "five"]);
    let before_the_fire = log.rows.clone();
    log.comes_back_with(&before_the_fire[..3], 7);
    log.says(1, b"is anybody there?");
    log.says(2, b"yes");
    assert_eq!(log.rows[3].seq, after_restore(7, 4));
    assert_eq!(log.rows[4].seq, after_restore(7, 5));
    let one = storage_restores(&[(7, 0)]);

    // Whoever has read as far as the copy goes, or reads everything only now, goes on.
    let mut up_to_the_copy = reader();
    read_on(&mut up_to_the_copy, &log.rows[..3], &none);
    read_on(&mut up_to_the_copy, &log.rows[3..], &one);
    let seen = read_on(&mut reader(), &log.rows, &one);
    assert!(seen.iter().all(|seen| seen.before == BeforeFits::Same));

    // Bob learns that two messages were lost, and which.
    let mut bob = reader();
    read_on(&mut bob, &before_the_fire, &none);
    let back = goes_back(&mut bob, &log.rows[3], &one);
    let copy_ends = after(Some(before_the_fire[2].place()));
    assert_eq!((back.to(), back.restore()), (copy_ends, epoch(7)));
    let lost = [before_the_fire[3].place(), before_the_fire[4].place()];
    assert_eq!(
        bob.set_back(back),
        Ok(Lost {
            restore: epoch(7),
            places: lost.to_vec(),
        })
    );
    // The numbers rise, so the server begins its answer with the first message after the restore.
    let from = bob.ask_from().expect("not full");
    assert!(from > before_the_fire[2].seq && from <= log.rows[3].seq);
    read_on(&mut bob, &log.rows[3..], &one);
    assert_eq!(bob.end(), log.end());
    // Carl's device sends "four" again, as it was. It was lost, so it stands there for the first time.
    let place = log.take(before_the_fire[3].record.clone(), 99);
    let taken = bob
        .take(place.number, &before_the_fire[3].record, &one)
        .expect("in order");
    assert_eq!((taken.place, taken.stands), (place, Stands::First));
}

/// On Friday the storage comes back from a copy, and Carl writes. On Saturday the same copy is brought back once more, and
/// Anna writes. Her message stands at the same place in the log as his.
#[test]
fn the_same_copy_brought_back_twice_gives_no_number_twice() {
    let mut log = conversation(&["one", "two", "three"]);
    let copy = log.rows.clone();
    log.comes_back_with(&copy, 7);
    log.says(2, b"on Friday evening");
    let friday = log.rows.clone();
    log.comes_back_with(&copy, 9);
    log.says(1, b"on Saturday");
    assert!(log.rows[3].seq > friday[3].seq);
    assert_eq!(log.rows[3].seq.place(), friday[3].seq.place());

    // Bob has read what Carl wrote. The copy of the second restore was made before the first one.
    let both = storage_restores(&[(7, 0), (9, 0)]);
    let mut bob = reader();
    read_on(&mut bob, &friday, &both);
    let back = goes_back(&mut bob, &log.rows[3], &both);
    let lost = bob.set_back(back).expect("it was just made");
    assert_eq!(lost.places, [friday[3].place()]);
    read_on(&mut bob, &log.rows[3..], &both);
    // A copy that was made after the first restore has his message, and then nothing goes.
    log.comes_back_with(&friday, 9);
    log.says(1, b"on Saturday");
    let after_friday = storage_restores(&[(7, 0), (9, 7)]);
    read_on(&mut reader(), &log.rows, &after_friday);
}

/// Bob has read the one message that was written between two restores. After the second one the server leaves out the first
/// message, so that the next place fits to what Bob has read.
#[test]
fn one_message_between_two_restores_is_told_as_lost() {
    let both = storage_restores(&[(7, 0), (9, 0)]);
    let mut log = conversation(&["one", "two", "three"]);
    let copy = log.rows.clone();
    log.comes_back_with(&copy, 7);
    let between = log.says(2, b"on Friday evening");
    let mut bob = reader();
    read_on(&mut bob, &log.rows, &both);
    log.comes_back_with(&copy, 9);
    log.says(1, b"do not pay");
    log.says(1, b"on Saturday");

    let (hidden, shown) = (&log.rows[3], &log.rows[4]);
    let back = goes_back(&mut bob, shown, &both);
    assert_eq!(back.to(), after(Some(copy[2].place())));
    let lost = bob.set_back(back).expect("it was just made");
    assert_eq!(lost.places, [between]);
    let missing = NotInThisLog::Missing { number: shown.seq };
    assert_eq!(bob.take(shown.seq, &shown.record, &both), Err(missing));
    // By its first answer the copy ended with message 4. So it cannot show the one that it left out afterwards either.
    let other = NotInThisLog::OtherHistory { number: hidden.seq };
    assert_eq!(bob.take(hidden.seq, &hidden.record, &both), Err(other));
}

/// The first copy ends with message 3. Later somebody finds a better one, which was made before the first restore and ends
/// with 5. So the messages 4 and 5 come back, and what was written after the first restore goes.
#[test]
fn a_better_copy_brings_back_messages_that_were_lost() {
    let first = storage_restores(&[(7, 0)]);
    let both = storage_restores(&[(7, 0), (9, 0)]);
    let mut log = conversation(&["one", "two", "three", "four", "five"]);
    let better = log.rows.clone();
    log.comes_back_with(&better[..3], 7);
    log.says(2, b"on Friday evening");
    let friday = log.rows.clone();
    let mut bob = reader();
    read_on(&mut bob, &friday, &first);
    let up_to_friday = bob.up_to();

    log.comes_back_with(&better, 9);
    log.says(1, b"on Saturday");
    let back = goes_back(&mut bob, &log.rows[5], &both);
    assert_eq!(back.to(), after(Some(better[2].place())));
    let lost = bob.set_back(back).expect("it was just made");
    assert_eq!(lost.places, [friday[3].place()]);
    assert_eq!(bob.ask_from(), Some(seq(4)));
    // The message of Friday does not come back, and nobody can put the one of Saturday before the copy ends.
    let other = |number| Err(NotInThisLog::OtherHistory { number });
    let gone = &friday[3];
    assert_eq!(bob.take(gone.seq, &gone.record, &both), other(gone.seq));
    let early = after_restore(9, 4);
    assert_eq!(bob.take(early, &log.rows[5].record, &both), other(early));
    read_on(&mut bob, &log.rows[3..], &both);
    assert_eq!(bob.end(), log.end());

    // Nobody has written since, and the signed table says that the log ends with message 5.
    let mut bob = ReadLog::after(log_id(1, 1), up_to_friday);
    let end = after(Some(better[4].place()));
    // This device keeps only the last place, and that one is gone.
    let anew = Err(NotSetBack::Record(NotInThisLog::ReadAnew));
    assert_eq!(bob.ends_at(end, &both), anew);
    bob = reader();
    read_on(&mut bob, &friday, &first);
    let back = bob.ends_at(end, &both).expect("the second restore");
    assert_eq!(bob.set_back(back).map(|lost| lost.places.len()), Ok(1));
    read_on(&mut bob, &better[3..], &both);
}

/// The conversation began after the copy was made. The server does not know that it was ever there.
#[test]
fn a_log_that_the_copy_does_not_know_begins_again() {
    let one = storage_restores(&[(7, 0)]);
    let mut log = conversation(&["one", "two"]);
    let before = log.rows.clone();
    log.comes_back_with(&[], 7);
    log.says(1, b"from the beginning");
    assert_eq!(log.rows[0].seq, after_restore(7, 1));
    read_on(&mut reader(), &log.rows, &one);
    let mut bob = reader();
    read_on(&mut bob, &before, &Restores::new());
    let back = goes_back(&mut bob, &log.rows[0], &one);
    assert_eq!(back.to(), BeforeRecord::First);
    let lost = bob.set_back(back).expect("it was just made");
    assert_eq!(lost.places, [before[0].place(), before[1].place()]);
    read_on(&mut bob, &log.rows, &one);

    // This device began to read behind the end of the copy. It knows too little to say what is lost.
    let mut late = reader_from(before[0].place());
    let next = &log.rows[0];
    assert_eq!(
        late.take(next.seq, &next.record, &one),
        Err(NotInThisLog::ReadAnew)
    );
}

/// Bob's laptop has heard of the restore of Saturday and not of the one of Friday, from whose history the copy of Saturday
/// was. It asks for the one that is missing.
#[test]
fn a_restore_on_the_way_has_to_be_read_first() {
    let mut log = conversation(&["one", "two", "three"]);
    let before = log.rows.clone();
    log.comes_back_with(&before[..2], 7);
    log.says(1, b"on Friday evening");
    let friday = log.rows.clone();
    log.comes_back_with(&friday, 9);
    log.says(1, b"on Saturday");
    let next = &log.rows[3];
    let mut bob = reader();
    read_on(&mut bob, &before, &Restores::new());
    let not_read = |restore| {
        Err(NotInThisLog::RestoreNotRead {
            restore: epoch(restore),
        })
    };
    let mut take = |restores: &Restores| bob.take(next.seq, &next.record, restores);
    assert_eq!(take(&Restores::new()), not_read(9));
    let saturday_alone = storage_restores(&[(9, 7)]);
    assert_eq!(take(&saturday_alone), not_read(7));
    // The record of Saturday came without the row of this space.
    let mut without_the_row = Restores::new();
    without_the_row
        .add(verified(9, 1_009, &[2]))
        .expect("the first one");
    assert_eq!(take(&without_the_row), not_read(9));
}

/// A server that wants to get rid of the last messages needs a restore that a person has signed, and it needs a new one each
/// time.
#[test]
fn a_log_is_set_back_only_by_a_restore() {
    let none = Restores::new();
    let one = storage_restores(&[(7, 0)]);
    let mut log = conversation(&["one", "two", "three", "four"]);
    let rows = log.rows.clone();
    let mut bob = reader();
    read_on(&mut bob, &rows, &none);
    let to = |n: usize| after(Some(rows[n - 1].place()));
    assert_eq!(bob.ends_at(to(2), &none), Err(NotSetBack::NoRestore));
    let mut of_the_files = Restores::new();
    of_the_files
        .add(restore_of_a_space(7))
        .expect("the first one");
    let files_only = bob.ends_at(to(2), &of_the_files);
    assert_eq!(files_only, Err(NotSetBack::NoRestore));
    // A place that he has never seen, and one from after the restore.
    let invented = RecordPlace {
        running: hash_of_fill(0xEE),
        ..rows[1].place()
    };
    let at = |place| after(Some(place));
    assert_eq!(bob.ends_at(at(invented), &one), Err(NotSetBack::NotRead));
    let later = RecordPlace {
        number: after_restore(7, 3),
        ..invented
    };
    assert_eq!(bob.ends_at(at(later), &one), Err(NotSetBack::ReadOn));

    let back = bob.ends_at(to(3), &one).expect("there was a restore");
    assert_eq!(bob.end(), Some(rows[3].place()), "nothing went");
    let lost = bob.set_back(back).expect("it was just made");
    assert_eq!(lost.places, [rows[3].place()]);
    // The lost message under its old number: then the log was not set back.
    let old = NotInThisLog::OtherHistory { number: seq(4) };
    assert_eq!(bob.take(seq(4), &rows[3].record, &one), Err(old));
    // The same restore a second time, now for the messages after it.
    log.comes_back_with(&rows[..3], 7);
    log.says(1, b"after the fire");
    read_on(&mut bob, &log.rows[3..], &one);
    assert_eq!(bob.set_back(back), Err(NotSetBack::NoRestore));
    assert_eq!(bob.ends_at(to(3), &one), Err(NotSetBack::NoRestore));
    assert_eq!(
        bob.take(log.rows[3].seq, &log.rows[3].record, &one),
        Err(NotInThisLog::NotAfter {
            number: log.rows[3].seq,
            last: log.rows[3].seq,
        })
    );
}

/// Bob's laptop was set back to message 3, and he closes it. The next morning the server shows it the lost message 4.
#[test]
fn a_lost_record_does_not_come_back_after_a_restart() {
    let one = storage_restores(&[(7, 0)]);
    let mut log = conversation(&["one", "two", "three", "four"]);
    let before = log.rows.clone();
    log.comes_back_with(&before[..3], 7);
    log.says(1, b"after the fire");
    let next = &log.rows[3];
    let mut bob = reader();
    read_on(&mut bob, &before, &one);
    let back = goes_back(&mut bob, next, &one);
    bob.set_back(back).expect("it was just made");

    let kept = ReadUpTo::from_value(&bob.up_to().to_value()).expect("as it was written");
    assert_eq!(kept, bob.up_to());
    let mut next_morning = ReadLog::after(log_id(1, 1), kept);
    assert_eq!(
        next_morning.take(seq(4), &before[3].record, &one),
        Err(NotInThisLog::OtherHistory { number: seq(4) })
    );
    read_on(&mut next_morning, &log.rows[3..], &one);

    // The same for a device that has the messages on its disk and reads them again.
    let mut from_the_disk = reader();
    read_on(&mut from_the_disk, &before[..2], &one);
    assert_eq!(from_the_disk.resume(kept), Err(NotSetBack::NotRead));
    read_on(&mut from_the_disk, &before[2..3], &one);
    assert_eq!(from_the_disk.resume(kept), Ok(()));
    assert_eq!(
        from_the_disk.take(seq(4), &before[3].record, &one),
        Err(NotInThisLog::OtherHistory { number: seq(4) })
    );
    read_on(&mut from_the_disk, &log.rows[3..], &one);
    assert_eq!(from_the_disk.resume(kept), Err(NotSetBack::NotRead));
}

/// Anna makes a space after the fire of Friday. Its messages name the restore of Friday, although the space did not exist
/// then and has no row in its record. On Saturday the storage is set back once more, and nothing of the space is lost.
#[test]
fn a_space_made_after_a_restore_goes_on_after_the_next_one() {
    let mut friday = Restores::new();
    friday
        .add(verified(7, 1_007, &[2]))
        .expect("the first one, with the row of another space");
    let mut log = Log::new(log_id(1, 1));
    log.comes_back_with(&[], 7);
    log.says(1, b"hello");
    log.says(2, b"hello Anna");
    assert_eq!(log.rows[0].seq, after_restore(7, 1));
    let mut bob = reader();
    read_on(&mut bob, &log.rows, &friday);

    // The row of the space in the record of Saturday names the restore of Friday.
    let copy = log.rows.clone();
    log.comes_back_with(&copy, 9);
    log.says(1, b"still here");
    let mut both = storage_restores(&[(9, 7)]);
    both.add(verified(7, 1_007, &[2]))
        .expect("they fit together");
    read_on(&mut bob, &log.rows[2..], &both);
    assert_eq!(bob.end(), log.end());
    read_on(&mut reader(), &log.rows, &both);
}

/// A server leaves out what was written between two restores, and Bob's laptop took that. Then the true log is an alarm
/// for it on every server, also after a restart. It reads the log of another server from the begin, and sees who lied.
#[test]
fn after_a_lie_of_one_server_the_log_can_be_read_from_another_one() {
    let both = storage_restores(&[(7, 0), (9, 7)]);
    let mut log = conversation(&["one", "two"]);
    let before = log.rows.clone();
    log.comes_back_with(&before, 7);
    log.says(1, b"between the two");
    let between = log.rows.clone();
    log.comes_back_with(&between, 9);
    log.says(2, b"after the second one");

    // The hacked server says that the copy of the second restore ended with message 2.
    let mut hacked = log.clone();
    hacked.comes_back_with(&before, 9);
    hacked.says(2, b"after the second one");
    let mut bob = reader();
    read_on(&mut bob, &hacked.rows, &both);
    let next = &log.rows[2];
    let alarm = Err(NotInThisLog::OtherHistory { number: next.seq });
    assert_eq!(bob.take(next.seq, &next.record, &both), alarm);
    let mut next_morning = ReadLog::after(log_id(1, 1), bob.up_to());
    assert_eq!(next_morning.take(next.seq, &next.record, &both), alarm);

    let mut anew = reader();
    read_on(&mut anew, &log.rows, &both);
    assert_eq!(anew.end(), log.end());
    assert_eq!(anew.fits(bob.before()), BeforeFits::NotShownHere);
    assert_eq!(bob.fits(anew.before()), BeforeFits::NotShownHere);
}

/// Bob's old phone says "read up to message 5". His new phone reads the log only after the restore, and has never seen the
/// lost messages. Nobody has shown him another log.
#[test]
fn a_mark_from_before_the_restore_is_no_accusation_on_a_new_phone() {
    let one = storage_restores(&[(7, 0)]);
    let mut log = conversation(&["one", "two", "three", "four", "five"]);
    let before = log.rows.clone();
    log.comes_back_with(&before[..3], 7);
    log.says(1, b"is anybody there?");
    let mut phone = reader();
    read_on(&mut phone, &log.rows, &one);
    let mark = |row: &LoggedRecord| after(Some(row.place()));
    // At the place of message 4 there is another one now, and at the place of 5 there is none yet.
    assert_eq!(phone.fits(mark(&before[3])), BeforeFits::LostWithRestore);
    assert_eq!(phone.fits(mark(&before[4])), BeforeFits::LostWithRestore);
    assert_eq!(phone.fits(mark(&before[2])), BeforeFits::Same);
    // The first message after the restore names such a place itself.
    let mut another = log.clone();
    another.comes_back_with(&before[..3], 7);
    let first = signed(text(log.id, 2, mark(&before[4]), message(b"hello?")));
    let place = another.take(first.clone(), 8);
    let mut second_phone = reader();
    read_on(&mut second_phone, &before[..3], &one);
    let taken = second_phone
        .take(place.number, &first, &one)
        .expect("in order");
    assert_eq!(taken.before, BeforeFits::LostWithRestore);
    // A phone that begins at the end of the log knows it by the number too.
    let late = reader_from(log.rows[3].place());
    assert_eq!(late.fits(mark(&before[4])), BeforeFits::LostWithRestore);
    assert_eq!(late.fits(mark(&before[1])), BeforeFits::NotReadYet);
    // Carl writes before he has heard of the restore.
    let record = signed(text(log.id, 2, mark(&before[4]), message(b"six")));
    let place = log.take(record.clone(), 9);
    let taken = phone.take(place.number, &record, &one).expect("in order");
    assert_eq!(taken.before, BeforeFits::LostWithRestore);
    // A mark that no restore explains is still one that was not shown here.
    let ahead = RecordPlace {
        number: after_restore(7, 9),
        ..place
    };
    assert_eq!(phone.fits(after(Some(ahead))), BeforeFits::NotShownHere);
}

/// The first messages lie in a pack that was made after the restore. Bob's laptop has read some that are lost.
#[test]
fn a_pack_sets_a_log_back_as_a_record_does() {
    let one = storage_restores(&[(7, 0)]);
    let mut log = conversation(&["one", "two", "three", "four"]);
    let before = log.rows.clone();
    log.comes_back_with(&before[..2], 7);
    log.says(1, b"is anybody there?");
    let pack = write_pack(BeforeRecord::First, &log.rows).expect("three records");
    let word = TidyUp {
        pack: pack_name(&pack),
        from: BeforeRecord::First,
        through: log.rows[2].place(),
        count: 3,
        instead_of: None,
    };
    let mut bob = reader();
    read_on(&mut bob, &before, &Restores::new());
    let not_read = NotInThisLog::RestoreNotRead { restore: epoch(7) };
    assert_eq!(
        bob.take_pack(&word, &pack, &|_| true, &Restores::new()),
        Err(PackNotTaken::Record(not_read))
    );
    let refusal = bob.take_pack(&word, &pack, &|_| true, &one);
    let Err(PackNotTaken::Record(NotInThisLog::SetBack(back))) = refusal else {
        panic!("it has to go back first: {refusal:?}");
    };
    let lost = bob.set_back(back).expect("it was just made");
    assert_eq!(lost.places, [before[2].place(), before[3].place()]);
    let taken = bob.take_pack(&word, &pack, &|_| true, &one);
    assert_eq!(taken.map(|taken| taken.len()), Ok(1));
    assert_eq!(bob.end(), log.end());
}
