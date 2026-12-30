//! Old records of a log go into a pack: the bytes of the pack, and what the node compares before it lets go of
//! anything. In each hostile case somebody signs the word about the pack with a right that he has, and only the
//! pack is not what he says.
//!
//! Implements planning/architecture.md section 5.13 (compacted by clients into packs).

mod common;

use azlin_content::PackId;
use azlin_regbase::RecordPlace;
use azlin_seams::{ByteCount, Hash48};
use azlin_sync_node::{
    read_pack, record_size, write_pack, AccountLogQuota, AppendLog, BeforeRecord, CompactRefusal,
    Freed, LoggedRecord, NoRecordPack, NotTheRecords, OldPack, ReadPage, SignedRecord, TidyUp,
};
use common::*;

/// A log with `count` messages, and its quota.
fn filled(count: u8) -> (AppendLog, AccountLogQuota) {
    let mut log = AppendLog::new(log_id(1, 1), account(1));
    let mut q = AccountLogQuota::new(account(1));
    for n in 1..=count {
        let record = says(&log, 1, &[n; 20]);
        log.append(record, at(u64::from(n)), &mut q, &FakeAccess::open(1, &[1]))
            .expect("there is room");
    }
    (log, q)
}

fn rows(log: &AppendLog) -> Vec<LoggedRecord> {
    log.records().cloned().collect()
}

/// The word that these records lie in the pack `pack`, which begins after `from`.
fn word(pack: u8, from: BeforeRecord, records: &[LoggedRecord]) -> TidyUp {
    TidyUp {
        pack: PackId::from_bytes([pack; 16]),
        from,
        through: records.last().expect("a record").place(),
        count: records.len() as u64,
        instead_of: None,
    }
}

/// The refusal of this pack, after a look that nothing changed.
fn refused(
    (log, q): (&AppendLog, &AccountLogQuota),
    tidy: &TidyUp,
    records: &[LoggedRecord],
    old: Option<OldPack<'_>>,
) -> CompactRefusal {
    let (mut again, mut of_it) = (log.clone(), q.clone());
    let refusal = again
        .compact(tidy, records, old, &mut of_it)
        .expect_err("this pack is not allowed");
    assert_eq!(again.state_hash(), log.state_hash());
    assert_eq!(of_it.state_hash(), q.state_hash());
    refusal
}

#[test]
fn compaction_frees_quota_and_read_reports_compacted_through() {
    let (mut log, mut q) = filled(6);
    let all = rows(&log);
    let size = |records: &[LoggedRecord]| -> u64 {
        records
            .iter()
            .map(|row| record_size(&row.record).get())
            .sum()
    };
    // The node reads the pack from its bytes, as the device has written them.
    let first = word(1, BeforeRecord::First, &all[..4]);
    let pack = write_pack(first.from, &all[..4]).expect("four records");
    let read = read_pack(first.from, &pack).expect("its own pack");
    assert_eq!(read, all[..4]);
    let end = log.end();
    assert_eq!(
        log.compact(&first, &read, None, &mut q),
        Ok(Freed {
            records: 4,
            bytes: ByteCount::new(size(&all[..4])),
        })
    );
    assert_eq!(q.used().get(), size(&all[4..]), "the quota got them back");
    assert_eq!(log.uncompacted_bytes(), q.used());
    assert_eq!(rows(&log), all[4..]);
    assert_eq!(log.compacted_through(), Some(all[3].place()));
    assert_eq!(log.end(), end, "the log is as long as before");
    // Reading inside of the packed part says so; reading after it gives the records.
    for from in [1, 2, 4] {
        assert_eq!(
            log.read(seq(from), 10, ByteCount::mib(1)),
            ReadPage::Compacted { through: seq(4) },
            "from {from}"
        );
    }
    assert_eq!(
        log.read(seq(5), 10, ByteCount::mib(1)),
        ReadPage::Records {
            records: all[4..].to_vec(),
            next: None
        }
    );
    // The next pack begins where the first one ends. Then the log is empty, and the numbers go on.
    let second = word(2, after(Some(all[3].place())), &all[4..]);
    let freed = log.compact(&second, &all[4..], None, &mut q);
    assert_eq!(freed.map(|freed| freed.records), Ok(2));
    assert!(log.is_empty());
    assert_eq!(q.used(), ByteCount::ZERO);
    let next = says(&log, 1, b"after");
    let next = log.append(next, at(9), &mut q, &FakeAccess::open(1, &[1]));
    assert_eq!(next.map(|next| next.place().number), Ok(seq(7)));
}

/// "All messages up to number 6 are in this pack", and the pack has none, or not all of them, or others.
#[test]
fn a_pack_that_does_not_have_the_records_deletes_nothing() {
    let (log, q) = filled(6);
    let all = rows(&log);
    let word = word(1, BeforeRecord::First, &all);
    let not_the_records = CompactRefusal::NotTheRecords(NotTheRecords);
    let without = |n: usize| {
        let mut records = all.clone();
        records.remove(n);
        records
    };
    let changed = |n: usize| {
        let mut records = all.clone();
        let before = records[n].record.text().before;
        records[n].record = signed(text(log.id(), 1, before, message(b"I agree")));
        records
    };
    let swapped = {
        let mut records = all.clone();
        records.swap(2, 3);
        records
    };
    let twice = {
        let mut records = all.clone();
        records[3] = records[2].clone();
        records
    };
    let one_more = [&all[..], &all[5..]].concat();
    for (what, records) in [
        ("no record", Vec::new()),
        ("without the first", without(0)),
        ("without one in the middle", without(3)),
        ("without the last", without(5)),
        ("another message", changed(2)),
        ("another last message", changed(5)),
        ("two changed their places", swapped),
        ("one stands there twice", twice),
        ("one more", one_more),
    ] {
        assert_eq!(
            refused((&log, &q), &word, &records, None),
            not_the_records,
            "{what}"
        );
    }
    // He says how many he left out, or he names the hash that his pack has.
    let five = without(3);
    let honest_count = TidyUp { count: 5, ..word };
    assert_eq!(
        refused((&log, &q), &honest_count, &five, None),
        not_the_records
    );
    let running = five
        .iter()
        .fold(Hash48::ZERO, |hash, row| row.record.running(&hash));
    let his_hash = TidyUp {
        through: RecordPlace {
            running,
            ..word.through
        },
        ..honest_count
    };
    assert_eq!(
        refused((&log, &q), &his_hash, &five, None),
        CompactRefusal::OtherEnd
    );
}

/// The running hash leaves out the signature, the number and the time. A pack with another signature would take
/// away the proof who wrote a message, and one with another time would show it on another day.
#[test]
fn a_pack_with_another_signature_number_or_time_deletes_nothing() {
    let (log, q) = filled(6);
    let all = rows(&log);
    let word = word(1, BeforeRecord::First, &all);
    let mut signature = all.clone();
    let bytes = all[2].record.text_bytes();
    signature[2].record = SignedRecord::read(bytes, vec![0; 32], Vec::new()).expect("a record");
    let mut time = all.clone();
    time[2].at = at(1_000);
    let mut number = all.clone();
    number[2].seq = seq(900);
    for (what, records) in [("signature", signature), ("time", time), ("number", number)] {
        assert_eq!(
            refused((&log, &q), &word, &records, None),
            CompactRefusal::OtherRecord { seq: seq(3) },
            "{what}"
        );
    }
}

/// Records before the pack that lie in no pack: whoever reads the packs one after the other would miss them. And
/// a second pack with records that lie in a pack already would show them twice, perhaps with other signatures.
#[test]
fn the_packs_lie_one_after_the_other() {
    let (mut log, mut q) = filled(6);
    let all = rows(&log);
    let later = word(1, after(Some(all[1].place())), &all[2..4]);
    assert_eq!(
        refused((&log, &q), &later, &all[2..4], None),
        CompactRefusal::OtherBegin,
        "records 1 and 2 lie in no pack"
    );
    let first = word(1, BeforeRecord::First, &all[..3]);
    log.compact(&first, &all[..3], None, &mut q)
        .expect("these are its records");
    let gap = word(2, after(Some(all[3].place())), &all[4..]);
    assert_eq!(
        refused((&log, &q), &gap, &all[4..], None),
        CompactRefusal::OtherBegin,
        "record 4 lies in no pack"
    );
    for from in [0usize, 2] {
        let begin = after(from.checked_sub(1).map(|n| all[n].place()));
        let again = word(2, begin, &all[from..]);
        assert_eq!(
            refused((&log, &q), &again, &all[from..], None),
            CompactRefusal::OtherBegin,
            "record {} lies in the first pack",
            from + 1
        );
    }
    // A stretch that lies in the first pack as a whole. The log no longer has these rows, so it says no.
    let old = word(2, BeforeRecord::First, &all[..2]);
    assert_eq!(
        refused((&log, &q), &old, &all[..2], None),
        CompactRefusal::OtherEnd
    );
    let next = word(2, after(Some(all[2].place())), &all[3..]);
    assert!(log.compact(&next, &all[3..], None, &mut q).is_ok());
}

/// The last pack is small, and a larger one takes its place. Its first records are compared with the old pack.
#[test]
fn a_larger_pack_takes_the_place_of_the_last_one() {
    let (mut log, mut q) = filled(6);
    let all = rows(&log);
    let first = word(1, BeforeRecord::First, &all[..2]);
    log.compact(&first, &all[..2], None, &mut q).expect("first");
    let second = word(2, after(Some(all[1].place())), &all[2..4]);
    log.compact(&second, &all[2..4], None, &mut q)
        .expect("second");

    let larger = TidyUp {
        instead_of: Some(second.pack),
        ..word(3, second.from, &all[2..])
    };
    let old = OldPack {
        tidy: &second,
        records: &all[2..4],
    };
    // Somebody changes a signature in the part whose rows are gone. The hash does not show it.
    let mut changed = all[2..].to_vec();
    let bytes = all[2].record.text_bytes();
    changed[0].record = SignedRecord::read(bytes, vec![0; 32], Vec::new()).expect("a record");
    assert_eq!(
        refused((&log, &q), &larger, &changed, Some(old)),
        CompactRefusal::OtherRecord { seq: seq(3) }
    );
    // The first pack is not the last one, and its records would be gone with it.
    let of_first = TidyUp {
        instead_of: Some(first.pack),
        ..larger
    };
    let older = OldPack {
        tidy: &first,
        records: &all[..2],
    };
    assert_eq!(
        refused((&log, &q), &of_first, &all[2..], Some(older)),
        CompactRefusal::OtherPack
    );
    // The word and the pack that was opened do not belong together, or none was opened.
    for (tidy, old) in [
        (&larger, None),
        (&of_first, Some(old)),
        (&word(3, second.from, &all[2..]), Some(old)),
    ] {
        assert_eq!(
            refused((&log, &q), tidy, &all[2..], old),
            CompactRefusal::OtherPack
        );
    }
    // The old pack was opened and is damaged.
    let damaged = OldPack {
        records: &all[2..3],
        ..old
    };
    assert_eq!(
        refused((&log, &q), &larger, &all[2..], Some(damaged)),
        CompactRefusal::NotTheRecords(NotTheRecords)
    );
    // It begins later than the old one: the records before it would be in no pack.
    let shorter = TidyUp {
        instead_of: Some(second.pack),
        ..word(3, after(Some(all[2].place())), &all[3..])
    };
    assert_eq!(
        refused((&log, &q), &shorter, &all[3..], Some(old)),
        CompactRefusal::OtherBegin
    );

    let freed = log.compact(&larger, &all[2..], Some(old), &mut q);
    assert_eq!(freed.map(|freed| freed.records), Ok(2));
    assert_eq!(log.compacted_through(), Some(all[5].place()));
    assert_eq!(q.used(), ByteCount::ZERO);
}

/// The node opened the wrong quota: a fault of the node, and nothing goes.
#[test]
fn a_quota_that_does_not_belong_to_the_log_changes_nothing() {
    let (log, _) = filled(3);
    let all = rows(&log);
    let word = word(1, BeforeRecord::First, &all);
    let stranger = AccountLogQuota::new(account(2));
    assert_eq!(
        refused((&log, &stranger), &word, &all, None),
        CompactRefusal::WrongQuota
    );
    let light = AccountLogQuota::resume(account(1), ByteCount::mib(1), ByteCount::new(10));
    assert_eq!(
        refused((&log, &light), &word, &all, None),
        CompactRefusal::QuotaUnderflow
    );
}

// ---------------------------------------------------------------------------------------------
// The bytes of a pack
// ---------------------------------------------------------------------------------------------

#[test]
fn a_pack_with_one_record_has_these_bytes() {
    let (log, _) = filled(1);
    let row = &rows(&log)[0];
    let pack = write_pack(BeforeRecord::First, &rows(&log)).expect("one record");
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
    assert_eq!(pack, [&b"azlin-records-1\n"[..], &length, &of_row].concat());
}

#[test]
fn bytes_that_are_no_pack_are_refused() {
    let (log, _) = filled(3);
    let all = rows(&log);
    let first = BeforeRecord::First;
    let pack = write_pack(first, &all).expect("three records");
    assert_eq!(read_pack(first, &pack).as_deref(), Ok(&all[..]));
    // Cut at any place it is no pack, or one with fewer records, which the word about it does not fit.
    let word = word(1, first, &all);
    for end in 0..pack.len() {
        if let Ok(read) = read_pack(first, &pack[..end]) {
            let texts = read.iter().map(|row| row.record.text_bytes());
            assert_eq!(word.check(texts), Err(NotTheRecords), "cut at {end}");
        }
    }
    assert_eq!(read_pack(first, b""), Err(NoRecordPack::Mark));
    assert_eq!(
        read_pack(first, b"azlin-records-1\n"),
        Err(NoRecordPack::Empty)
    );
    assert_eq!(
        read_pack(first, b"azlin-records-2\n"),
        Err(NoRecordPack::Mark)
    );
    let mut more = pack.clone();
    more.push(0);
    assert_eq!(
        read_pack(first, &more),
        Err(NoRecordPack::Unreadable { index: 3 })
    );
    // A length that no pack can have.
    let mut long = pack.clone();
    long[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(
        read_pack(first, &long),
        Err(NoRecordPack::Unreadable { index: 0 })
    );
    // The numbers do not rise, or the pack begins before the place that it is said to go on from.
    let twice = [all[0].clone(), all[0].clone()];
    let not_in_order = Err(NoRecordPack::NotInOrder { seq: seq(1) });
    assert_eq!(write_pack(first, &twice), not_in_order);
    let begin = after(Some(all[0].place()));
    assert_eq!(
        read_pack(begin, &pack),
        Err(NoRecordPack::NotInOrder { seq: seq(1) })
    );
    let one = write_pack(first, &all[..1]).expect("one record");
    let twice = [&one[..], &one[16..]].concat();
    assert_eq!(
        read_pack(first, &twice),
        Err(NoRecordPack::NotInOrder { seq: seq(1) })
    );
    assert_eq!(write_pack(first, &[]), Err(NoRecordPack::Empty));
}
