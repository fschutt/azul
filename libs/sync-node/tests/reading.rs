//! What a device notices when it reads a log that a server shows it. The server here is hacked: it holds all
//! records and shows another log than the one that stands there.
//!
//! Implements planning/architecture.md section 5.13 (append logs).

mod common;

use azlin_regbase::RecordPlace;
use azlin_sync_node::{
    read_pack, write_pack, AccountLogQuota, AppendLog, BeforeFits, BeforeRecord, LoggedRecord,
    NotInThisLog, ReadLog, ReadRecord,
};
use common::*;

/// Anna and Carl talk. Each of them has read what stands before his message.
fn conversation(messages: &[&str]) -> Vec<LoggedRecord> {
    let mut log = AppendLog::new(log_id(1, 1), account(1));
    let mut q = AccountLogQuota::new(account(1));
    let who = FakeAccess::open(1, &[1, 2]);
    for (n, sealed) in (0u8..).zip(messages) {
        let record = says(&log, 1 + n % 2, sealed.as_bytes());
        log.append(record, at(u64::from(n)), &mut q, &who)
            .expect("both may write");
    }
    log.records().cloned().collect()
}

/// What a device sees that reads these rows.
fn read(rows: &[LoggedRecord]) -> Vec<BeforeFits> {
    let mut log = ReadLog::new(log_id(1, 1));
    rows.iter()
        .map(|row| log.take(row.seq, &row.record).expect("in order").before)
        .collect()
}

const SAID: [&str; 4] = ["please pay", "do not pay", "why not?", "it is a fraud"];

#[test]
fn a_log_that_is_whole_fits() {
    let rows = conversation(&SAID);
    assert_eq!(read(&rows), [BeforeFits::Same; 4]);
    // The place is computed here, and it is the one of the server.
    let mut log = ReadLog::new(log_id(1, 1));
    assert_eq!(log.before(), BeforeRecord::First);
    for row in &rows {
        assert_eq!(
            log.take(row.seq, &row.record),
            Ok(ReadRecord {
                place: row.place(),
                before: BeforeFits::Same
            })
        );
        assert_eq!(log.end(), Some(row.place()));
    }
}

/// The server gives Bob "please pay" and not "do not pay". The next record says that something is missing, whether
/// the server leaves a gap in the numbers or closes it.
#[test]
fn a_record_that_was_left_out_is_noticed() {
    let mut rows = conversation(&SAID);
    rows.remove(1);
    assert_eq!(
        read(&rows),
        [
            BeforeFits::Same,
            BeforeFits::NotShownHere,
            BeforeFits::OtherRecords
        ]
    );
    for (row, number) in rows.iter_mut().zip(1..) {
        row.seq = seq(number);
    }
    let seen = read(&rows);
    assert_eq!(seen[0], BeforeFits::Same);
    assert!(
        seen[1..].iter().all(|fits| *fits != BeforeFits::Same),
        "{seen:?}"
    );
}

/// "do not pay" becomes "pay today", signed by Carl for another occasion or by somebody who has his key.
#[test]
fn a_record_that_was_swapped_is_noticed() {
    let mut rows = conversation(&SAID);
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
    let rows = conversation(&SAID);
    let before = rows[0].record.text().before;
    let mut put_in = rows[0].clone();
    put_in.record = signed(text(log_id(1, 1), 1, before, message(b"or else")));
    for more in [put_in, rows[0].clone()] {
        let mut shown = vec![rows[0].clone(), more];
        shown.extend(rows[1..].iter().cloned());
        for (row, number) in shown.iter_mut().zip(1..) {
            row.seq = seq(number);
        }
        let seen = read(&shown);
        assert_eq!(seen[0], BeforeFits::Same);
        // It says itself that its author had seen an empty log.
        assert_eq!(seen[1], BeforeFits::HeSawNothing);
        assert_eq!(seen[3..], [BeforeFits::OtherRecords; 2]);
    }
    // The same number again is no log at all.
    let mut log = ReadLog::new(log_id(1, 1));
    for row in &rows {
        log.take(row.seq, &row.record).expect("in order");
    }
    let end = log.end();
    assert_eq!(
        log.take(seq(4), &rows[3].record),
        Err(NotInThisLog::NotAfter {
            number: seq(4),
            last: seq(4)
        })
    );
    // A record of another conversation, in which the same people talk.
    let foreign = signed(text(log_id(1, 2), 1, BeforeRecord::First, message(b"yes")));
    assert_eq!(log.take(seq(5), &foreign), Err(NotInThisLog::OtherLog));
    assert_eq!(log.end(), end, "nothing was taken");
}

/// An editor signs a place that he made up. If the reading stopped there, he alone could take a conversation away
/// from everybody.
#[test]
fn an_invented_place_stops_nobody() {
    let rows = conversation(&SAID);
    let mut log = ReadLog::new(log_id(1, 1));
    for row in &rows {
        log.take(row.seq, &row.record).expect("in order");
    }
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
        let taken = log.take(seq(number), &record).expect("it is taken");
        assert_eq!(taken.before, fits);
    }
    let good = signed(text(log_id(1, 1), 1, log.before(), message(b"go on")));
    let taken = log.take(seq(7), &good).expect("it is taken");
    assert_eq!(taken.before, BeforeFits::Same);
}

/// The first three records lie in a pack. A device that opens the pack and one that begins behind it both go on
/// with the fourth.
#[test]
fn a_device_goes_on_behind_a_pack() {
    let mut said = SAID.to_vec();
    said.push("then I wait");
    let rows = conversation(&said);
    let pack = write_pack(BeforeRecord::First, &rows[..3]).expect("three records");
    let packed = read_pack(BeforeRecord::First, &pack).expect("its own pack");
    let mut all = packed;
    all.extend(rows[3..].iter().cloned());
    assert_eq!(read(&all), [BeforeFits::Same; 5]);

    let mut late = ReadLog::after(log_id(1, 1), after(Some(rows[2].place())));
    for row in &rows[3..] {
        let taken = late.take(row.seq, &row.record).expect("in order");
        assert_eq!((taken.place, taken.before), (row.place(), BeforeFits::Same));
    }
    // Somebody who was off names a place in the pack. This device has not read it, and says so.
    let record = signed(text(
        log_id(1, 1),
        2,
        after(Some(rows[0].place())),
        message(b"late"),
    ));
    let taken = late.take(seq(6), &record).expect("in order");
    assert_eq!(taken.before, BeforeFits::NotReadYet);
}
