//! Old records of a log go into a pack: the bytes of the pack, and when it is opened. In each hostile case somebody
//! signs the word about the pack with a right that he has, and only the pack is not what he says.
//!
//! What the registry compares with its own rows before it lets go of them (signatures, numbers and times) stands in
//! the tests of `azlin-registry`.
//!
//! Implements planning/architecture.md section 5.13 (compacted by clients into packs).

mod common;

use azlin_content::pack::pack_name;
use azlin_content::PackName;
use azlin_regbase::RecordPlace;
use azlin_sync_node::{
    begins_like_a_record_pack, write_pack, BeforeRecord, LoggedRecord, NoRecordPack, SignedRecord,
    TidyUp,
};
use common::*;

const MARK: &[u8] = b"azlin-records-1\n";

/// A log with `count` messages.
fn filled(count: u8) -> Log {
    let mut log = Log::new(log_id(1, 1));
    for n in 1..=count {
        log.says(1, &[n; 20]);
    }
    log
}

/// The honest word about a pack with these records, which begins after `from`.
fn word(pack: &[u8], from: BeforeRecord, records: &[LoggedRecord]) -> TidyUp {
    TidyUp {
        pack: pack_name(pack),
        from,
        through: records.last().expect("a record").place(),
        count: records.len() as u64,
        instead_of: None,
    }
}

/// A pack that nobody's program writes: these records, whatever their numbers are.
fn by_hand(records: &[LoggedRecord]) -> Vec<u8> {
    let mut pack = MARK.to_vec();
    for row in records {
        let before = row.seq.get().checked_sub(1).and_then(|n| {
            Some(RecordPlace {
                number: azlin_regbase::RecordNumber::new(n)?,
                running: hash_of_fill(1),
            })
        });
        let one = write_pack(after(before), std::slice::from_ref(row)).expect("one record");
        pack.extend_from_slice(&one[MARK.len()..]);
    }
    pack
}

#[test]
fn a_pack_gives_back_the_records_that_were_put_into_it() {
    let all = filled(6).rows;
    let first = write_pack(BeforeRecord::First, &all[..4]).expect("four records");
    assert!(begins_like_a_record_pack(&first));
    for other in [&first[1..], &first[..15], b"AZP2 and so on\n\n"] {
        assert!(!begins_like_a_record_pack(other));
    }
    let word_of_it = word(&first, BeforeRecord::First, &all[..4]);
    assert_eq!(
        word_of_it.open(log_id(1, 1), &first).as_deref(),
        Ok(&all[..4])
    );
    // The next pack begins where the first one ends. Its running hashes go on from there.
    let begin = after(Some(all[3].place()));
    let next = write_pack(begin, &all[4..]).expect("two records");
    let word_of_it = word(&next, begin, &all[4..]);
    assert_eq!(
        word_of_it.open(log_id(1, 1), &next).as_deref(),
        Ok(&all[4..])
    );
}

/// "All messages up to number 6 are in this pack", and the pack has none, or not all of them, or others.
#[test]
fn a_pack_that_does_not_have_the_records_is_not_opened() {
    let all = filled(6).rows;
    let honest = write_pack(BeforeRecord::First, &all).expect("six records");
    let without = |n: usize| {
        let mut records = all.clone();
        records.remove(n);
        records
    };
    let changed = |n: usize| {
        let mut records = all.clone();
        let before = records[n].record.text().before;
        records[n].record = signed(text(log_id(1, 1), 1, before, message(b"I agree")));
        records
    };
    let mut swapped = all.clone();
    swapped.swap(2, 3);
    let mut twice = all.clone();
    twice[3] = twice[2].clone();
    let not_in_order = |n| NoRecordPack::NotInOrder { seq: seq(n) };
    for (what, records, why) in [
        ("without the first", without(0), not_in_order(2)),
        ("without one in the middle", without(3), not_in_order(5)),
        ("without the last", without(5), NoRecordPack::NotTheRecords),
        ("another message", changed(2), NoRecordPack::NotTheRecords),
        (
            "another last message",
            changed(5),
            NoRecordPack::NotTheRecords,
        ),
        ("two changed their places", swapped, not_in_order(4)),
        ("one stands there twice", twice, not_in_order(3)),
    ] {
        let pack = by_hand(&records);
        // He signs the name of the pack that he has made, and says that it has all six.
        let word = word(&pack, BeforeRecord::First, &all);
        assert_eq!(word.open(log_id(1, 1), &pack), Err(why), "{what}");
    }
    // One record less, and he says so. The running hash at the end is the one of a log that nobody has.
    let five = {
        let mut records = without(3);
        for (row, number) in records.iter_mut().zip(1..) {
            row.seq = seq(number);
        }
        records
    };
    let pack = by_hand(&five);
    let five = TidyUp {
        count: 5,
        through: RecordPlace {
            number: seq(5),
            ..all[5].place()
        },
        ..word(&pack, BeforeRecord::First, &all)
    };
    assert_eq!(
        five.open(log_id(1, 1), &pack),
        Err(NoRecordPack::NotTheRecords)
    );
    // The right number of records with the right hash at the end, and the wrong count.
    let word = word(&honest, BeforeRecord::First, &all);
    for count in [5, 7] {
        let wrong = TidyUp { count, ..word };
        assert_eq!(
            wrong.open(log_id(1, 1), &honest),
            Err(NoRecordPack::NotTheRecords)
        );
    }
}

/// A server hands over another pack than the one that the word names. It has the same records, and in one of them somebody
/// changed the signature: the running hash does not show it, and the name of the pack does.
#[test]
fn another_pack_than_the_one_that_was_named_is_not_opened() {
    let all = filled(6).rows;
    let named = write_pack(BeforeRecord::First, &all).expect("six records");
    let word = word(&named, BeforeRecord::First, &all);
    let mut other = all;
    let bytes = other[2].record.text_bytes().to_vec();
    other[2].record = SignedRecord::read(&bytes, vec![0; 32], Vec::new()).expect("a record");
    let shown = write_pack(BeforeRecord::First, &other).expect("six records");
    assert_eq!(
        word.open(log_id(1, 1), &shown),
        Err(NoRecordPack::OtherPack)
    );
    // Half of the name is not enough, whichever half it is.
    let right = *pack_name(&named).as_bytes();
    for at in [0, 16, 31] {
        let mut half = right;
        half[at] ^= 1;
        let other = TidyUp {
            pack: PackName::from_bytes(half),
            ..word
        };
        assert_eq!(
            other.open(log_id(1, 1), &named),
            Err(NoRecordPack::OtherPack)
        );
    }
}

/// Between two records of a pack the storage came back from a copy. The number says so, and the place goes on.
#[test]
fn a_pack_goes_on_over_a_restore() {
    let mut log = filled(5);
    let copy = log.rows[..3].to_vec();
    log.comes_back_with(&copy, 7);
    log.says(1, b"after the fire");
    assert_eq!(log.rows[3].seq.get(), 7 * 4_294_967_296 + 4);
    let pack = write_pack(BeforeRecord::First, &log.rows).expect("no record is missing");
    let word_of_it = word(&pack, BeforeRecord::First, &log.rows);
    assert_eq!(word_of_it.open(log.id, &pack).as_deref(), Ok(&log.rows[..]));
    // Another place, and one after an earlier restore than the record before it.
    for wrong in [
        after_restore(7, 3),
        after_restore(7, 5),
        after_restore(8, 5),
    ] {
        let mut rows = log.rows.clone();
        rows[3].seq = wrong;
        assert_eq!(
            write_pack(BeforeRecord::First, &rows),
            Err(NoRecordPack::NotInOrder { seq: wrong })
        );
    }
    log.says(1, b"and one more");
    log.rows[4].seq = after_restore(6, 5);
    assert_eq!(
        write_pack(BeforeRecord::First, &log.rows),
        Err(NoRecordPack::NotInOrder {
            seq: after_restore(6, 5)
        })
    );
}

/// An editor may write in two conversations. He makes a pack with messages of the one and signs it in the other, with a
/// place at its end that he computed himself. A reader who believes him sees "I agree" below another question.
#[test]
fn a_pack_with_records_of_another_log_is_refused() {
    let all = filled(2).rows;
    let foreign = signed(text(
        log_id(1, 2),
        1,
        after(Some(all[1].place())),
        message(b"I agree"),
    ));
    let row = LoggedRecord {
        seq: seq(3),
        at: at(3),
        running: foreign.running(&all[1].running),
        record: foreign,
    };
    let mixed = [&all[..], &[row]].concat();
    let pack = write_pack(BeforeRecord::First, &mixed).expect("three records");
    let word_of_it = word(&pack, BeforeRecord::First, &mixed);
    assert_eq!(
        word_of_it.open(log_id(1, 1), &pack),
        Err(NoRecordPack::OtherLog { index: 2 })
    );
    // The same name in another space is another log.
    let pack = write_pack(BeforeRecord::First, &all).expect("two records");
    let word_of_it = word(&pack, BeforeRecord::First, &all);
    assert_eq!(
        word_of_it.open(log_id(2, 1), &pack),
        Err(NoRecordPack::OtherLog { index: 0 })
    );
}

// ---------------------------------------------------------------------------------------------
// The bytes of a pack
// ---------------------------------------------------------------------------------------------

#[test]
fn a_pack_with_one_record_has_these_bytes() {
    let rows = filled(1).rows;
    let row = &rows[0];
    let pack = write_pack(BeforeRecord::First, &rows).expect("one record");
    let text = row.record.text_bytes();
    let text_length = u16::try_from(text.len())
        .expect("a short text")
        .to_be_bytes();
    // {1: 1, 2: 1, 3: {1: text, 2: signatures, 3: []}}
    let of_row = [
        &[0xa3, 1, 1, 2, 1, 3, 0xa3, 1, 0x59][..],
        &text_length,
        text,
        &[2, 0x58, 32],
        row.record.signatures(),
        &[3, 0x80],
    ]
    .concat();
    let length = u32::try_from(of_row.len()).expect("short").to_be_bytes();
    assert_eq!(pack, [MARK, &length, &of_row].concat());
}

#[test]
fn bytes_that_are_no_pack_are_refused() {
    let all = filled(3).rows;
    let first = BeforeRecord::First;
    let pack = write_pack(first, &all).expect("three records");
    // The word names whatever bytes there are, so only the bytes themselves are looked at.
    let open = |bytes: &[u8]| word(bytes, first, &all).open(log_id(1, 1), bytes).map(drop);
    assert_eq!(open(&pack), Ok(()));
    for end in 0..pack.len() {
        assert!(open(&pack[..end]).is_err(), "cut at {end}");
    }
    assert_eq!(open(b""), Err(NoRecordPack::Mark));
    assert_eq!(open(b"azlin-records-1\n"), Err(NoRecordPack::Empty));
    assert_eq!(open(b"azlin-records-2\n"), Err(NoRecordPack::Mark));
    let mut more = pack.clone();
    more.push(0);
    assert_eq!(open(&more), Err(NoRecordPack::Unreadable { index: 3 }));
    // A length that no pack can have.
    let mut long = pack.clone();
    long[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(open(&long), Err(NoRecordPack::Unreadable { index: 0 }));
    // The pack begins before the place that it is said to go on from.
    let behind = word(&pack, after(Some(all[0].place())), &all);
    let not_in_order = NoRecordPack::NotInOrder { seq: seq(1) };
    assert_eq!(behind.open(log_id(1, 1), &pack), Err(not_in_order));
    // Nobody writes such a pack either.
    let twice = [all[0].clone(), all[0].clone()];
    assert_eq!(write_pack(first, &twice), Err(not_in_order));
    assert_eq!(write_pack(first, &[]), Err(NoRecordPack::Empty));
}
